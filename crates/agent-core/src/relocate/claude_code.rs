//! Claude Code's own store of a moved directory, carried along with it.
//!
//! Claude Code files what it keeps of a directory — its sessions, with their
//! subagents and tool results, and its memory — under
//! `<config>/projects/<name>`, the name being the directory's path with
//! every character but an ASCII letter or digit turned into `-`. A session is
//! resumed only from the directory of the place it is opened in, so after a
//! move the agent panel's session (and `claude --resume`) would find nothing
//! at the new place. Moving these directories along, with the working
//! directory their entries record, lets them be resumed there.
//!
//! The name loses the path's punctuation, so a directory of the store is
//! taken for one inside the moved directory only when its sessions say they
//! worked there; one without a session only when it is the moved
//! directory's own name. Names longer than Claude Code's limit carry a hash
//! of the path, which is not reproduced here: such a directory stays.

use std::io;
use std::path::{Path, PathBuf};

/// The longest name Claude Code gives a directory of its store unhashed.
const MAX_NAME: usize = 200;

/// Claude Code's directory of per-directory stores: `projects` in
/// `CLAUDE_CONFIG_DIR`, else in `~/.claude`.
#[must_use]
pub fn projects_dir() -> Option<PathBuf> {
    let config = std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .filter(|home| !home.is_empty())
                .map(|home| PathBuf::from(home).join(".claude"))
        })?;
    Some(config.join("projects"))
}

/// Move what Claude Code keeps of `from` and of the directories inside it to
/// where they are under `to`, merged into what it keeps there already.
/// Returns how many of its directories moved. Nothing to do without a store.
///
/// # Errors
///
/// When a directory of the store cannot be moved; one whose sessions cannot
/// be rewritten is logged and left moved.
pub fn carry_sessions(from: &Path, to: &Path) -> io::Result<usize> {
    match projects_dir() {
        Some(projects) => carry_in(&projects, from, to),
        None => Ok(0),
    }
}

fn carry_in(projects: &Path, from: &Path, to: &Path) -> io::Result<usize> {
    let prefix = store_name(from);
    if prefix.len() > MAX_NAME {
        return Ok(0);
    }
    let entries = match std::fs::read_dir(projects) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut moves = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let related = name == prefix
            || name
                .strip_prefix(&prefix)
                .is_some_and(|rest| rest.starts_with('-'));
        if !related || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let dir = entry.path();
        let cwd = match recorded_cwd(&dir) {
            Some(cwd) => cwd,
            None if name == prefix => from.to_path_buf(),
            None => continue,
        };
        // Another directory of the same name, `/a/b-c` beside `/a/b`, say.
        let Some(new_cwd) = termide_fsutil::rebase(&cwd, from, to) else {
            continue;
        };
        let new_name = store_name(&new_cwd);
        if new_name.len() > MAX_NAME {
            log::warn!(
                "Claude Code's sessions of {} stay: the name for {} is hashed",
                cwd.display(),
                new_cwd.display()
            );
            continue;
        }
        if new_name != name {
            moves.push((dir, projects.join(new_name)));
        }
    }
    for (src, dst) in &moves {
        let placed = termide_fsutil::transfer_tree(src, dst, false, &|_| false)?;
        for file in placed
            .iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        {
            if let Err(e) = rewrite_cwd(file, from, to) {
                log::warn!("Could not rewrite {}: {e}", file.display());
            }
        }
    }
    Ok(moves.len())
}

/// The name Claude Code files the directory `path` under.
fn store_name(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The working directory the sessions in `dir` record, from the first entry
/// of its logs that names one.
fn recorded_cwd(dir: &Path) -> Option<PathBuf> {
    use std::io::BufRead;
    let logs = std::fs::read_dir(dir).ok()?.flatten().filter(|entry| {
        entry.path().extension().is_some_and(|ext| ext == "jsonl")
            && entry.file_type().is_ok_and(|t| t.is_file())
    });
    for log in logs {
        let Ok(file) = std::fs::File::open(log.path()) else {
            continue;
        };
        for line in io::BufReader::new(file).lines().map_while(Result::ok) {
            if !line.contains("\"cwd\"") {
                continue;
            }
            let cwd = serde_json::from_str::<serde_json::Value>(&line)
                .ok()
                .and_then(|entry| entry.get("cwd")?.as_str().map(PathBuf::from));
            if cwd.is_some() {
                return cwd;
            }
        }
    }
    None
}

/// Point the `cwd` of the entries of the log at `path` lying in `from` at
/// the same place in `to`. The text is replaced where it stands, the rest of
/// each entry untouched; a log naming none is not written.
fn rewrite_cwd(path: &Path, from: &Path, to: &Path) -> io::Result<()> {
    let quoted = |path: &Path| serde_json::to_string(&path.to_string_lossy()).unwrap_or_default();
    let old = quoted(from);
    let new = quoted(to);
    // `"cwd":"/a/proj`, open: what follows decides whether it is inside.
    let (old, new) = (
        format!("\"cwd\":{}", &old[..old.len() - 1]),
        format!("\"cwd\":{}", &new[..new.len() - 1]),
    );
    let text = std::fs::read_to_string(path)?;
    if !text.contains(&old) {
        return Ok(());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(&old) {
        let after = &rest[at + old.len()..];
        out.push_str(&rest[..at]);
        if after.starts_with('"') || after.starts_with('/') || after.starts_with("\\\\") {
            out.push_str(&new);
        } else {
            out.push_str(&old);
        }
        rest = after;
    }
    out.push_str(rest);
    termide_fsutil::write_atomic(path, out.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(dir: &Path, name: &str, cwd: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        let lines = [
            serde_json::json!({"type": "summary", "summary": "x"}),
            serde_json::json!({"type": "user", "cwd": cwd, "sessionId": "s", "message": {"content": "hi"}}),
            serde_json::json!({"type": "assistant", "cwd": cwd, "message": {"content": format!("{cwd}/file")}}),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn cwds(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter_map(|line| {
                let entry: serde_json::Value = serde_json::from_str(line).unwrap();
                entry["cwd"].as_str().map(str::to_string)
            })
            .collect()
    }

    #[test]
    fn the_store_name_keeps_only_letters_and_digits() {
        assert_eq!(
            store_name(Path::new("/Users/me/git.host/my_proj")),
            "-Users-me-git-host-my-proj"
        );
    }

    /// The moved directory's sessions, its memory and those of a directory
    /// inside it move under their new names, their working directories
    /// rewritten and nothing else; a directory whose name only looks like
    /// one inside it stays.
    #[test]
    fn a_move_carries_the_store_of_the_directory_and_those_inside() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path();
        let own = log(&projects.join("-a-proj"), "s1.jsonl", "/a/proj");
        std::fs::create_dir_all(projects.join("-a-proj/s1/subagents")).unwrap();
        std::fs::write(projects.join("-a-proj/s1/subagents/x.txt"), "t").unwrap();
        std::fs::create_dir_all(projects.join("-a-proj/memory")).unwrap();
        std::fs::write(projects.join("-a-proj/memory/MEMORY.md"), "m").unwrap();
        log(&projects.join("-a-proj-sub"), "s2.jsonl", "/a/proj/sub");
        let beside = log(&projects.join("-a-proj-x"), "s3.jsonl", "/a/proj-x");

        let moved = carry_in(projects, Path::new("/a/proj"), Path::new("/b/new.dir")).unwrap();

        assert_eq!(moved, 2);
        assert!(!own.exists());
        let new_own = projects.join("-b-new-dir/s1.jsonl");
        assert_eq!(cwds(&new_own), ["/b/new.dir", "/b/new.dir"]);
        // Only the working directory is rewritten, not what the talk says.
        assert!(std::fs::read_to_string(&new_own)
            .unwrap()
            .contains("/a/proj/file"));
        assert!(projects.join("-b-new-dir/s1/subagents/x.txt").exists());
        assert!(projects.join("-b-new-dir/memory/MEMORY.md").exists());
        assert_eq!(
            cwds(&projects.join("-b-new-dir-sub/s2.jsonl")),
            ["/b/new.dir/sub", "/b/new.dir/sub"]
        );
        assert_eq!(cwds(&beside), ["/a/proj-x", "/a/proj-x"]);
    }

    /// What the new place has already stays beside what moves in.
    #[test]
    fn a_move_merges_into_the_store_of_the_new_place() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path();
        log(&projects.join("-a-proj"), "s1.jsonl", "/a/proj");
        let there = log(&projects.join("-b-proj"), "s0.jsonl", "/b/proj");

        carry_in(projects, Path::new("/a/proj"), Path::new("/b/proj")).unwrap();

        assert!(there.exists());
        assert_eq!(
            cwds(&projects.join("-b-proj/s1.jsonl")),
            ["/b/proj", "/b/proj"]
        );
    }

    #[test]
    fn no_store_is_nothing_to_do() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("projects");
        assert_eq!(
            carry_in(&missing, Path::new("/a"), Path::new("/b")).unwrap(),
            0
        );
    }
}
