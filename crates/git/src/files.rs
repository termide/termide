//! Git file status types and functions.
//!
//! Provides types and functions for working with staged and unstaged files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::command::{git_command_stdout_bytes, nul_fields, path_from_git_bytes};
use crate::commits::DiffStats;

/// Staged file information
#[derive(Debug, Clone)]
pub struct StagedFile {
    /// Path relative to repo root
    pub path: PathBuf,
    /// Status code (M=modified, A=added, D=deleted, R=renamed)
    pub status: char,
}

/// Unstaged file information
#[derive(Debug, Clone)]
pub struct UnstagedFile {
    /// Path relative to repo root
    pub path: PathBuf,
    /// Status code (M=modified, D=deleted)
    pub status: char,
    /// Is this an untracked file
    pub untracked: bool,
}

/// Parse `git diff --name-status -z`: a status field, then one path, or
/// two (source, destination) for a rename or copy, which is listed under
/// its destination.
fn parse_name_status_z(stdout: &[u8]) -> Vec<(char, PathBuf)> {
    parse_name_status_with_sources_z(stdout)
        .into_iter()
        .map(|(code, path, _)| (code, path))
        .collect()
}

/// [`parse_name_status_z`] keeping the source of a rename or copy.
fn parse_name_status_with_sources_z(stdout: &[u8]) -> Vec<(char, PathBuf, Option<PathBuf>)> {
    let mut fields = nul_fields(stdout);
    let mut result = Vec::new();
    while let Some(status) = fields.next() {
        let Some(&code) = status.first() else {
            continue;
        };
        let mut path = fields.next();
        let mut source = None;
        if matches!(code, b'R' | b'C') {
            source = path;
            path = fields.next();
        }
        if let Some(path) = path {
            result.push((
                char::from(code),
                path_from_git_bytes(path),
                source.map(path_from_git_bytes),
            ));
        }
    }
    result
}

/// Get staged files (files in index ready for commit)
pub fn get_staged_files(repo: &Path) -> Vec<StagedFile> {
    git_command_stdout_bytes(repo, &["diff", "--cached", "--name-status", "-z"])
        .map(|stdout| parse_name_status_z(&stdout))
        .unwrap_or_default()
        .into_iter()
        .map(|(status, path)| StagedFile { path, status })
        .collect()
}

/// The staged renames as `(source, destination)`, relative to the
/// repository's top level; detected as [`get_staged_files`] detects them.
pub(crate) fn staged_renames(repo: &Path) -> Vec<(PathBuf, PathBuf)> {
    git_command_stdout_bytes(repo, &["diff", "--cached", "--name-status", "-z"])
        .map(|stdout| parse_name_status_with_sources_z(&stdout))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(code, path, source)| (code == 'R').then_some((source?, path)))
        .collect()
}

/// Get unstaged files (modified files not in index) and untracked files
pub fn get_unstaged_files(repo: &Path) -> Vec<UnstagedFile> {
    let mut result: Vec<UnstagedFile> =
        git_command_stdout_bytes(repo, &["diff", "--name-status", "-z"])
            .map(|stdout| parse_name_status_z(&stdout))
            .unwrap_or_default()
            .into_iter()
            .map(|(status, path)| UnstagedFile {
                path,
                status,
                untracked: false,
            })
            .collect();

    if let Some(stdout) =
        git_command_stdout_bytes(repo, &["ls-files", "--others", "--exclude-standard", "-z"])
    {
        result.extend(nul_fields(&stdout).map(|path| UnstagedFile {
            path: path_from_git_bytes(path),
            status: '?',
            untracked: true,
        }));
    }

    result
}

/// Lines added and deleted per changed file, by its path relative to the
/// repository's top level: of the index against `HEAD` when `staged`, else
/// of the working tree against the index. Binary and untracked files have
/// none.
pub fn get_line_stats(repo: &Path, staged: bool) -> HashMap<PathBuf, DiffStats> {
    let mut args = vec!["diff", "--numstat", "-z"];
    if staged {
        args.push("--cached");
    }
    git_command_stdout_bytes(repo, &args)
        .map(|stdout| parse_numstat_z(&stdout))
        .unwrap_or_default()
}

/// Parse `git diff --numstat -z`: `added\tdeleted\tpath`, or for a rename an
/// empty path followed by two more fields, the source and the destination it
/// is listed under. A binary file counts `-`.
fn parse_numstat_z(stdout: &[u8]) -> HashMap<PathBuf, DiffStats> {
    let mut fields = nul_fields(stdout);
    let mut stats = HashMap::new();
    while let Some(field) = fields.next() {
        let mut parts = field.splitn(3, |&b| b == b'\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let path = if path.is_empty() {
            let _source = fields.next();
            fields.next()
        } else {
            Some(path)
        };
        let count = |bytes: &[u8]| std::str::from_utf8(bytes).ok()?.parse::<usize>().ok();
        if let (Some(path), Some(additions), Some(deletions)) = (path, count(added), count(deleted))
        {
            stats.insert(
                path_from_git_bytes(path),
                DiffStats {
                    additions,
                    deletions,
                },
            );
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_status_lists_renames_under_their_destination() {
        let out = b"M\0src/a.rs\0R087\0old name.rs\0new\tname.rs\0C100\0x\0y\0D\0gone\0";
        assert_eq!(
            parse_name_status_z(out),
            [
                ('M', PathBuf::from("src/a.rs")),
                ('R', PathBuf::from("new\tname.rs")),
                ('C', PathBuf::from("y")),
                ('D', PathBuf::from("gone")),
            ]
        );
    }

    #[test]
    fn numstat_lists_renames_under_their_destination_and_skips_binaries() {
        let out = b"12\t3\tsrc/a.rs\0-\t-\tlogo.png\x001\t0\t\0old.rs\0new\tname.rs\0";
        let stats = parse_numstat_z(out);
        let of = |path: &str| {
            stats
                .get(Path::new(path))
                .map(|s| (s.additions, s.deletions))
        };
        assert_eq!(of("src/a.rs"), Some((12, 3)));
        assert_eq!(of("new\tname.rs"), Some((1, 0)));
        assert_eq!(stats.len(), 2);
    }

    #[test]
    fn name_status_keeps_the_source_of_a_rename() {
        let out = b"R087\0old name.rs\0new name.rs\0M\0a\0";
        assert_eq!(
            parse_name_status_with_sources_z(out),
            [
                (
                    'R',
                    PathBuf::from("new name.rs"),
                    Some(PathBuf::from("old name.rs"))
                ),
                ('M', PathBuf::from("a"), None),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn name_status_keeps_non_utf8_paths() {
        use std::os::unix::ffi::OsStrExt;
        let out = b"M\0ok.rs\0A\0a\xff\0";
        let parsed = parse_name_status_z(out);
        assert_eq!(parsed[0].1, PathBuf::from("ok.rs"));
        assert_eq!(parsed[1].1.as_os_str().as_bytes(), b"a\xff");
    }
}
