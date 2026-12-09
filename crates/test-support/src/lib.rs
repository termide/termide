//! Test helpers shared across termide crates. A dev-dependency only: nothing
//! here is built into the application.
//!
//! - [`git`] and [`git_command`] run `git` isolated from the user's and the
//!   system's configuration and from the environment a git hook exports.
//! - [`TempRepo`] is a throwaway repository on `main`.
//! - [`wait_until`], [`wait_for`] and [`poll_until`] poll a condition that
//!   becomes true on another thread, instead of sleeping for a guessed time.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

mod repo;

pub use repo::TempRepo;

/// Variables git exports to hooks and aliases that would point a test's
/// `git` at another repository or identity: a commit's pre-commit hook runs
/// the tests with `GIT_INDEX_FILE` and the committer's identity set.
const LEAKED_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_AUTHOR_DATE",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "GIT_COMMITTER_DATE",
];

/// Configuration every test repository gets, ahead of the caller's own
/// arguments, so a caller's `-c user.name=alice` still wins.
const CONFIG: &[&str] = &[
    "user.name=t",
    "user.email=t@t",
    "commit.gpgsign=false",
    "tag.gpgsign=false",
    "color.ui=never",
    "init.defaultBranch=main",
    "protocol.file.allow=always",
];

/// A `git` command in `dir`, isolated from the user's and the system's
/// configuration and from what a git hook exports, with the identity `t
/// <t@t>`, no signing and no colour. The caller adds its arguments.
pub fn git_command(dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", null_device())
        .env("GIT_CONFIG_NOSYSTEM", "1");
    for name in LEAKED_ENV {
        cmd.env_remove(name);
    }
    for setting in CONFIG {
        cmd.args(["-c", setting]);
    }
    cmd
}

/// Run `git args` in `dir` through [`git_command`] and return its stdout;
/// panics, with git's output, if it fails.
#[track_caller]
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_command(dir).args(args).output().expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("git prints UTF-8")
}

fn null_device() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from("NUL")
    } else {
        PathBuf::from("/dev/null")
    }
}

/// How often the polling helpers check their condition.
const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Whether `done` holds within `timeout`, checking it every few
/// milliseconds; it is checked once more at the deadline. For a caller that
/// builds its own failure message: `assert!(poll_until(..), "{state:?}")`.
pub fn poll_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// Wait until `done` holds; panics naming `what` after `timeout`.
#[track_caller]
pub fn wait_until(timeout: Duration, what: &str, done: impl FnMut() -> bool) {
    assert!(poll_until(timeout, done), "timed out waiting until {what}");
}

/// Wait until `found` returns a value and return it; panics naming `what`
/// after `timeout`.
#[track_caller]
pub fn wait_for<T>(timeout: Duration, what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    let mut value = None;
    wait_until(timeout, what, || {
        value = found();
        value.is_some()
    });
    value.expect("set when the wait ended")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn a_condition_set_on_another_thread_is_waited_for() {
        let flag = Arc::new(AtomicBool::new(false));
        let setter = Arc::clone(&flag);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            setter.store(true, Ordering::SeqCst);
        });
        wait_until(Duration::from_secs(5), "the flag is set", || {
            flag.load(Ordering::SeqCst)
        });
        thread.join().unwrap();
    }

    #[test]
    fn a_condition_that_never_holds_times_out() {
        let mut checks = 0;
        assert!(!poll_until(Duration::from_millis(20), || {
            checks += 1;
            false
        }));
        assert!(
            checks >= 2,
            "checked at least at the start and the deadline"
        );
    }

    #[test]
    #[should_panic(expected = "timed out waiting until never")]
    fn a_wait_that_times_out_names_what_it_waited_for() {
        wait_until(Duration::from_millis(10), "never", || false);
    }

    #[test]
    fn a_found_value_is_returned() {
        let mut n = 0;
        let found = wait_for(Duration::from_secs(5), "three", || {
            n += 1;
            (n == 3).then_some(n)
        });
        assert_eq!(found, 3);
    }

    #[test]
    fn a_repository_commits_as_the_test_identity_on_main() {
        let repo = TempRepo::new();
        repo.write("dir/f", "x\n");
        repo.commit_all("one");
        assert_eq!(repo.git(&["branch", "--show-current"]).trim(), "main");
        assert_eq!(
            repo.git(&["log", "-1", "--format=%an <%ae> %s"]).trim(),
            "t <t@t> one"
        );
        // A caller's identity wins over the default one.
        repo.git(&[
            "-c",
            "user.name=alice",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "two",
        ]);
        assert_eq!(repo.git(&["log", "-1", "--format=%an"]).trim(), "alice");
    }

    #[test]
    fn a_failing_command_reports_git_s_error() {
        let repo = TempRepo::new();
        let out = git_command(repo.path())
            .args(["rev-parse", "nope"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        let panic = std::panic::catch_unwind(|| git(repo.path(), &["rev-parse", "nope"]));
        assert!(panic.is_err());
    }
}
