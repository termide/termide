//! File-system helpers shared across termide crates.
//!
//! [`write_atomic`] is the one crash-safe write: the editor's save, the
//! agent's tools, the project store and the config all replace files
//! through it.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

mod tree;
pub use tree::{prune_empty_dirs, rebase, transfer_tree};

/// How many symlink hops to follow before giving up on resolution.
const MAX_SYMLINK_HOPS: usize = 40;

/// Write `contents` to `path`, replacing it atomically where possible: the
/// data goes to a temporary file next to the target, is synced, and is then
/// renamed over it, so a crash leaves the old file or the new one, never a
/// truncated mix.
///
/// - A symlink is followed: its final target is replaced and the link stays.
/// - The permissions (and, on Unix, the owner when allowed) of an existing
///   file carry over to the new one.
/// - A file with several hard links, anything but a regular file, or a file
///   in a directory where no temporary file can be created is rewritten in
///   place, since a rename would split the links, replace the special file,
///   or is impossible there.
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    let target = resolve_symlinks(path)?;
    let existing = fs::metadata(&target).ok();

    // Renaming over a pipe or a device would replace it with a plain file.
    if existing
        .as_ref()
        .is_some_and(|meta| !meta.is_file() || has_other_hard_links(meta))
    {
        return write_in_place(&target, contents);
    }

    let dir = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let (temp_path, mut temp) = match create_temp(&dir, &target) {
        Ok(t) => t,
        // A writable file in a read-only directory can still be written.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied && existing.is_some() => {
            return write_in_place(&target, contents);
        }
        Err(e) => return Err(e),
    };

    let result = (|| {
        temp.write_all(contents)?;
        if let Some(meta) = &existing {
            copy_metadata(&temp, meta)?;
        }
        temp.sync_all()?;
        drop(temp);
        fs::rename(&temp_path, &target)?;
        sync_dir(&dir);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

/// Follow `path` through symlinks to the file that actually holds the data.
/// A dangling link resolves to the path it points at, so writing creates it.
fn resolve_symlinks(path: &Path) -> io::Result<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..MAX_SYMLINK_HOPS {
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let link = fs::read_link(&current)?;
                current = match current.parent() {
                    Some(parent) if link.is_relative() => parent.join(link),
                    _ => link,
                };
            }
            _ => return Ok(current),
        }
    }
    Err(io::Error::other(format!(
        "Too many levels of symbolic links: {}",
        path.display()
    )))
}

fn create_temp(dir: &Path, target: &Path) -> io::Result<(PathBuf, File)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp_path = dir.join(format!(".{name}.{}.{n}.termide-tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => return Ok((temp_path, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

fn write_in_place(target: &Path, contents: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(target)?;
    file.write_all(contents)?;
    // fsync of a pipe or a device fails with EINVAL on Linux; only a
    // regular file has data to make durable.
    if file.metadata()?.is_file() {
        file.sync_all()?;
    }
    Ok(())
}

#[cfg(unix)]
fn has_other_hard_links(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.is_file() && meta.nlink() > 1
}

#[cfg(not(unix))]
fn has_other_hard_links(_meta: &fs::Metadata) -> bool {
    false
}

fn copy_metadata(file: &File, meta: &fs::Metadata) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Only root may give a file away; for everyone else the new file
        // already has the right owner, so a failure here is expected.
        let _ = std::os::unix::fs::fchown(file, Some(meta.uid()), Some(meta.gid()));
    }
    file.set_permissions(meta.permissions())
}

/// Make the rename itself durable. Best effort: not every platform or
/// filesystem lets a directory be opened and synced.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// A directory for `name` under the system's temporary directory that only
/// this user can reach: `<tmp>/termide-<uid>/<name>` on Unix, created
/// owner-only (`0700`). A directory already there is used only when it is
/// a real directory, not a link, owned by this user; access others had is
/// taken away. Anything else — a link or a directory planted by another
/// account in a shared `/tmp` — is an error rather than a place to write.
pub fn private_temp_dir(name: &str) -> io::Result<PathBuf> {
    #[cfg(unix)]
    let base = std::env::temp_dir().join(format!("termide-{}", euid()));
    #[cfg(not(unix))]
    let base = std::env::temp_dir().join("termide");
    ensure_private_dir(&base)?;
    let dir = base.join(name);
    ensure_private_dir(&dir)?;
    Ok(dir)
}

/// Make `dir` an owner-only directory of this user's, creating it when
/// missing; see [`private_temp_dir`].
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        match fs::DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let meta = fs::symlink_metadata(dir)?;
        if !meta.is_dir() || meta.uid() != euid() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "{} is not a directory of this user's; not using it",
                    dir.display()
                ),
            ));
        }
        if meta.mode() & 0o077 != 0 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    fs::create_dir_all(dir)
}

#[cfg(unix)]
fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

#[cfg(test)]
#[cfg(unix)]
mod private_dir_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_private_dir_is_created_owner_only_and_tightened() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        ensure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap();
        ensure_private_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn a_link_or_a_file_is_not_taken_for_a_private_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        fs::set_permissions(&elsewhere, fs::Permissions::from_mode(0o755)).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        let err = ensure_private_dir(&link).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        // The link's target is left as it was.
        assert_eq!(mode(&elsewhere), 0o755);

        let file = tmp.path().join("file");
        fs::write(&file, "").unwrap();
        assert!(ensure_private_dir(&file).is_err());
    }

    #[test]
    fn the_private_temp_dir_is_this_users() {
        let dir = private_temp_dir("fsutil-test").unwrap();
        assert!(dir.ends_with("fsutil-test"));
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(dir.parent().unwrap()), 0o700);
        let name = dir.parent().unwrap().file_name().unwrap().to_string_lossy();
        assert_eq!(name, format!("termide-{}", euid()));
        let _ = fs::remove_dir(&dir);
    }
}

/// `PATH` without its relative entries (`.`, an empty one, `bin`): a program
/// termide starts by name in a project's directory would be found through
/// them in the project, where a repository can plant one. Pass it as the
/// child's `PATH`, which is also where the child is looked for.
pub fn absolute_path_var() -> OsString {
    absolute_entries(&std::env::var_os("PATH").unwrap_or_default())
}

fn absolute_entries(paths: &OsStr) -> OsString {
    std::env::join_paths(std::env::split_paths(paths).filter(|dir| dir.is_absolute()))
        .unwrap_or_default()
}

/// A command that starts `program` from the absolute entries of `PATH`, with
/// those as the child's `PATH` (see [`absolute_path_var`]). A `program` with
/// a directory in it is started as it is given.
///
/// The program is named by the path it is found at. One not found keeps its
/// name, so that starting it fails as it would have.
///
/// - On Unix, given a name and a `PATH` of the child's own, std cannot use
///   `posix_spawn` and forks, which on macOS holds up every allocation of a
///   large process for tens of milliseconds.
/// - On Windows std looks for `<name>.exe` alone, and would miss the `.cmd`
///   launchers npm installs. Given the path of one, it quotes the arguments
///   as `cmd.exe` needs.
pub fn command_in_path(program: &str) -> Command {
    let path = absolute_path_var();
    let bare = Path::new(program).components().count() == 1;
    let found = bare.then(|| find_executable(program, &path)).flatten();
    let mut command = match &found {
        Some(found) => Command::new(found),
        None => Command::new(program),
    };
    if cfg!(windows) && found.is_some_and(|found| is_batch_file(&found)) {
        // The launcher starts `node` by name, which `cmd.exe` would look for
        // in the current directory, the project, before `PATH`.
        command.env("NoDefaultCurrentDirectoryInExePath", "1");
    }
    command.env("PATH", path);
    command
}

fn is_batch_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
}

/// `git` from [`command_in_path`], for a directory whose contents may be a
/// stranger's: standing in it must not run a program it names.
///
/// - A committed directory laid out as a bare repository (`HEAD`, `objects`,
///   `refs`, `config`) is one to git, which takes `core.fsmonitor` and other
///   programs from its `config`. `safe.bareRepository=explicit` has git
///   refuse it; `.git`, worktrees and submodules are found as before.
/// - `core.fsmonitor` is off, since a git older than 2.38 does not know the
///   first setting, and a repository unpacked from an archive brings its own
///   `.git/config`.
pub fn git_in_path() -> Command {
    let mut command = command_in_path("git");
    command.args(GIT_SAFE_CONFIG);
    command
}

/// The global options [`git_in_path`] starts git with.
const GIT_SAFE_CONFIG: [&str; 4] = [
    "-c",
    "safe.bareRepository=explicit",
    "-c",
    "core.fsmonitor=false",
];

/// The paths a program called `name` may be at in the absolute entries of
/// `paths`, in the order they are to be tried.
pub fn program_candidates<'a>(
    name: &'a str,
    paths: &'a OsStr,
) -> impl Iterator<Item = PathBuf> + 'a {
    candidates(name, paths, PROGRAM_EXTENSIONS)
}

/// What a program's file name adds to the name it is called by. The bare name
/// comes last: npm puts a shell script under it, which Windows cannot start,
/// beside the `.cmd`.
const PROGRAM_EXTENSIONS: &[&str] = if cfg!(windows) {
    &[".exe", ".cmd", ".bat", ""]
} else {
    &[""]
};

fn candidates<'a>(
    name: &'a str,
    paths: &'a OsStr,
    extensions: &'a [&str],
) -> impl Iterator<Item = PathBuf> + 'a {
    std::env::split_paths(paths)
        .filter(|dir| dir.is_absolute())
        .flat_map(move |dir| {
            extensions
                .iter()
                .map(move |extension| dir.join(format!("{name}{extension}")))
        })
}

/// The first of the [`program_candidates`] that may be executed. It is
/// looked for on every call: what is installed meanwhile is found.
fn find_executable(program: &str, paths: &OsStr) -> Option<PathBuf> {
    program_candidates(program, paths).find(|path| path.is_file() && may_execute(path))
}

/// Windows has no such permission: the extension tells.
#[cfg(not(unix))]
fn may_execute(_: &Path) -> bool {
    true
}

#[cfg(unix)]
fn may_execute(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
}

#[cfg(test)]
#[cfg(unix)]
mod path_tests {
    use super::*;

    /// A program the project holds is not found through `.`.
    #[test]
    fn a_program_in_the_project_is_not_found_through_a_relative_path_entry() {
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::Command;
        let joined = std::env::join_paths(["", ".", "/usr/bin", "bin"]).unwrap();
        assert_eq!(absolute_entries(&joined), OsString::from("/usr/bin"));

        let project = tempfile::tempdir().unwrap();
        let planted = project.path().join("planted-tool");
        fs::write(&planted, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&planted, fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([".", "/usr/bin"]).unwrap();
        let found = |path: OsString| {
            Command::new("planted-tool")
                .current_dir(project.path())
                .env("PATH", path)
                .status()
                .is_ok()
        };
        assert!(found(path.clone()), "the stand-in is reachable through `.`");
        assert!(!found(absolute_entries(&path)));
    }

    /// The first executable wins; a file that may not be executed and a
    /// directory of that name are passed over, as `execvp` does.
    #[test]
    fn only_an_executable_file_is_found() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().unwrap();
        let dirs = ["plain", "directory", "first", "second"].map(|d| root.path().join(d));
        for dir in &dirs {
            fs::create_dir(dir).unwrap();
        }
        fs::write(dirs[0].join("tool"), "").unwrap();
        fs::set_permissions(dirs[0].join("tool"), fs::Permissions::from_mode(0o644)).unwrap();
        fs::create_dir(dirs[1].join("tool")).unwrap();
        for dir in &dirs[2..] {
            fs::write(dir.join("tool"), "#!/bin/sh\n").unwrap();
            fs::set_permissions(dir.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let paths = std::env::join_paths(&dirs).unwrap();
        assert_eq!(find_executable("tool", &paths), Some(dirs[2].join("tool")));
        assert_eq!(find_executable("no-such-tool", &paths), None);
    }

    /// Named by its path, so that std can use `posix_spawn`, and with the
    /// `PATH` that keeps relative entries from the child.
    #[test]
    fn a_command_names_its_program_by_path() {
        let command = command_in_path("sh");
        assert!(Path::new(command.get_program()).is_absolute());
        let path = command
            .get_envs()
            .find_map(|(name, value)| (name == "PATH").then_some(value))
            .flatten();
        assert_eq!(path, Some(absolute_path_var().as_os_str()));

        let missing = command_in_path("no-such-termide-tool");
        assert_eq!(missing.get_program(), "no-such-termide-tool");

        // One given with a directory is not looked for.
        assert_eq!(command_in_path("./sh").get_program(), "./sh");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// npm on Windows installs `tool`, a shell script, beside `tool.cmd`. The
    /// extensions are given, so that this is checked on every platform.
    #[test]
    fn a_launcher_with_an_extension_comes_before_the_bare_name() {
        let root = tempfile::tempdir().unwrap();
        let (npm, later) = (root.path().join("npm"), root.path().join("later"));
        for (dir, files) in [
            (&npm, &["tool", "tool.cmd", "script"][..]),
            (&later, &["tool.exe"][..]),
        ] {
            fs::create_dir(dir).unwrap();
            for file in files {
                fs::write(dir.join(file), "").unwrap();
            }
        }
        let paths = std::env::join_paths([Path::new("relative"), &npm, &later]).unwrap();
        let found = |name| {
            candidates(name, &paths, &[".exe", ".cmd", ".bat", ""]).find(|path| path.is_file())
        };
        assert_eq!(found("tool"), Some(npm.join("tool.cmd")));
        assert_eq!(found("tool.cmd"), Some(npm.join("tool.cmd")));
        assert_eq!(found("script"), Some(npm.join("script")));
        assert_eq!(found("missing"), None);
        assert!(is_batch_file(&npm.join("tool.CMD")) && !is_batch_file(&later.join("tool.exe")));
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".termide-tmp"))
            .collect()
    }

    #[test]
    fn replaces_an_existing_file_and_leaves_no_temp_behind() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        fs::write(&path, "a much longer old content").unwrap();
        write_atomic(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        write_atomic(&dir.path().join("created.txt"), b"x").unwrap();
        assert!(leftovers(dir.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn keeps_permissions_symlinks_and_hard_links() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("script.sh");
        fs::write(&script, "old").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o751)).unwrap();
        write_atomic(&script, b"new").unwrap();
        let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o751);

        let link = dir.path().join("link.sh");
        std::os::unix::fs::symlink("script.sh", &link).unwrap();
        write_atomic(&link, b"through").unwrap();
        assert!(fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read(&script).unwrap(), b"through");

        let twin = dir.path().join("twin.sh");
        fs::hard_link(&script, &twin).unwrap();
        write_atomic(&script, b"both").unwrap();
        assert_eq!(fs::read(&twin).unwrap(), b"both");
    }

    /// A special file is written into, not replaced by a plain file.
    #[cfg(unix)]
    #[test]
    fn a_special_file_is_not_replaced() {
        use std::os::unix::fs::FileTypeExt;
        let dir = tempfile::tempdir().unwrap();
        let pipe = dir.path().join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        if !made.is_ok_and(|s| s.success()) {
            return;
        }
        let reader = {
            let pipe = pipe.clone();
            std::thread::spawn(move || fs::read(pipe).unwrap())
        };
        write_atomic(&pipe, b"through").unwrap();
        assert_eq!(reader.join().unwrap(), b"through");
        assert!(fs::symlink_metadata(&pipe).unwrap().file_type().is_fifo());
    }

    /// A write that cannot complete leaves the previous file whole and no
    /// temporary file behind.
    #[test]
    fn a_failed_write_keeps_the_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        fs::write(&path, "previous").unwrap();
        // Renaming a file over a non-empty directory fails after the
        // temporary file was written.
        let blocked = dir.path().join("blocked");
        fs::create_dir(&blocked).unwrap();
        fs::write(blocked.join("x"), "").unwrap();
        assert!(write_atomic(&blocked, b"new").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
        let mut names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["blocked", "session.toml"]);
    }
}
