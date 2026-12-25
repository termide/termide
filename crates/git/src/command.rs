//! Git command execution utilities.
//!
//! Internal helpers for executing git commands with proper error handling.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Build a `git` command hardened so it can never block on or corrupt the
/// controlling terminal: git's interactive credential prompt is disabled and
/// stdin is detached. Used for local, non-network git invocations (status, log,
/// diff, blame, …).
pub(crate) fn hardened_git(dir: &Path, args: &[&str]) -> Command {
    let mut cmd = termide_fsutil::git_in_path();
    cmd.args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    cmd
}

/// Authentication mode for a network git command.
pub enum SshAuth<'a> {
    /// Non-interactive: agent only, ssh runs in `BatchMode`. A missing
    /// passphrase fails cleanly instead of prompting on the terminal.
    Batch,
    /// Supply a known secret via an askpass helper: the SSH key passphrase
    /// (`SSH_ASKPASS`) or an HTTPS password (`GIT_ASKPASS`). `helper` is the
    /// askpass program (the termide binary in askpass mode); it reads the
    /// secret from `secret_file` and answers git's "Username for" prompt with
    /// `username`. Used to retry after termide collected the credentials.
    Askpass {
        helper: &'a Path,
        secret_file: &'a Path,
        username: Option<&'a str>,
    },
}

/// Build a hardened `git` command for a NETWORK operation (fetch/pull/push).
///
/// Network operations can trigger ssh / credential prompts. Without hardening,
/// ssh opens `/dev/tty` directly to ask for a key passphrase and writes the
/// prompt straight over the TUI. Here stdin is detached and git's own prompt is
/// disabled. With [`SshAuth::Batch`] ssh runs in `BatchMode` (no prompts; keys
/// in ssh-agent still work); with [`SshAuth::Askpass`] ssh is pointed at a
/// non-interactive askpass helper that supplies a passphrase termide already
/// holds. `stdout`/`stderr` are piped for the caller to capture; the command is
/// returned ready to `.spawn()`.
///
/// The messages are kept in English (`LC_ALL=C`): the credential failures
/// are recognised by their wording, which a translated git would change.
pub fn network_command(repo: &Path, args: &[&str], auth: SshAuth) -> Command {
    // git and what it starts (ssh, the hooks' programs) are looked for
    // outside the repository only.
    let mut cmd = termide_fsutil::git_in_path();
    cmd.args(args)
        .current_dir(repo)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match auth {
        SshAuth::Batch => {
            cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        SshAuth::Askpass {
            helper,
            secret_file,
            username,
        } => {
            // Force ssh to use our askpass helper instead of /dev/tty, and feed
            // it the passphrase via the secret file. DISPLAY is a fallback for
            // ssh older than the SSH_ASKPASS_REQUIRE support (8.4).
            cmd.env("SSH_ASKPASS", helper)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("GIT_ASKPASS", helper)
                .env("TERMIDE_ASKPASS_FILE", secret_file)
                .env("DISPLAY", ":0");
            if let Some(user) = username {
                cmd.env("TERMIDE_ASKPASS_USER", user);
            }
        }
    }
    cmd
}

/// Execute a git command in the specified directory.
/// Returns None if the command fails or git is not available.
pub(crate) fn git_command(dir: &Path, args: &[&str]) -> Option<Output> {
    hardened_git(dir, args)
        .output()
        .ok()
        .filter(|output| output.status.success())
}

/// Execute a git command and return stdout as String.
pub(crate) fn git_command_stdout(dir: &Path, args: &[&str]) -> Option<String> {
    git_command(dir, args).and_then(|output| String::from_utf8(output.stdout).ok())
}

/// Execute a git command and return raw stdout. For output that carries
/// file names: one name that is not UTF-8 must not discard the rest.
pub(crate) fn git_command_stdout_bytes(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    git_command(dir, args).map(|output| output.stdout)
}

/// A path as git printed it with `-z`: raw bytes, unquoted. Lossless on
/// Unix; elsewhere git writes UTF-8 and anything else is replaced.
pub(crate) fn path_from_git_bytes(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Split `-z` output into its NUL-terminated fields.
pub(crate) fn nul_fields(stdout: &[u8]) -> impl Iterator<Item = &[u8]> {
    stdout
        .strip_suffix(b"\0")
        .unwrap_or(stdout)
        .split(|&b| b == 0)
        .filter(|field| !field.is_empty())
}

/// Read a file's content as of `HEAD`, using hardened git so a credential or
/// ssh prompt can never reach the TUI.
///
/// Returns:
/// - `Some(content)` for a file tracked in `HEAD`,
/// - `Some(String::new())` for an untracked, non-ignored file (its lines all
///   show as added against an empty original),
/// - `None` when the path is outside a repo, gitignored, or unreadable.
///
/// The path is canonicalized first so `strip_prefix` matches git's canonical
/// repository root even when the caller holds a symlinked path.
pub(crate) fn head_file_content(file_path: &Path) -> Option<String> {
    let file_path = dunce::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    let dir = file_path.parent().unwrap_or_else(|| Path::new("/"));

    let root = git_command_stdout(dir, &["rev-parse", "--show-toplevel"])?;
    let root = Path::new(root.trim());
    let relative = file_path.strip_prefix(root).ok()?;
    let head_ref = format!("HEAD:{}", relative.display());

    let show = hardened_git(root, &["show", &head_ref]).output().ok()?;
    if show.status.success() {
        return String::from_utf8(show.stdout).ok();
    }

    // Not in HEAD: gitignored → no diff; otherwise a new file → empty original.
    let ignored = hardened_git(root, &["check-ignore", "-q"])
        .arg(&file_path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ignored {
        None
    } else {
        Some(String::new())
    }
}

/// `path` as a pathspec that matches that file alone: git reads `*`, `?`
/// and `[` in a plain pathspec as a pattern, so `f*.txt` would also name
/// `f1.txt`. Relative to the command's directory, or absolute.
pub(crate) fn literal_pathspec(path: &Path) -> String {
    format!(":(literal){}", path.to_string_lossy())
}

/// Run a simple git operation, returning Ok(()) on success or error message on failure.
pub(crate) fn run_git_simple(repo: &Path, args: &[&str], error_msg: &str) -> Result<(), String> {
    match git_command(repo, args) {
        Some(_) => Ok(()),
        None => Err(error_msg.to_string()),
    }
}

/// Run a git command capturing stderr for detailed error messages.
pub(crate) fn run_git_with_stderr(repo: &Path, args: &[&str], op_name: &str) -> Result<(), String> {
    let output = hardened_git(repo, args)
        .output()
        .map_err(|e| format!("Failed to run git {}: {}", op_name, e))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("{} failed: {}", op_name, stderr.trim()))
    }
}

/// Run a git command that reads `input` on stdin, returning its stdout, or
/// git's own words on failure.
pub(crate) fn run_git_with_input(
    repo: &Path,
    args: &[&str],
    input: &[u8],
) -> Result<Vec<u8>, String> {
    run_with_input(hardened_git(repo, args), args, Some(input))
}

/// Run `cmd`, a git command for `args`, feeding it `input` when given;
/// its stdout, or git's own words on failure.
pub(crate) fn run_with_input(
    mut cmd: Command,
    args: &[&str],
    input: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let Some(input) = input else {
        let output = cmd
            .output()
            .map_err(|e| format!("git {}: {e}", args.first().unwrap_or(&"")))?;
        return if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
        };
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git {}: {e}", args.first().unwrap_or(&"")))?;
    // Written from a thread: a large input would otherwise fill the pipe
    // while git, writing its own output, waits for us to read it.
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let output = child
        .wait_with_output()
        .map_err(|e| format!("git {}: {e}", args.first().unwrap_or(&"")))?;
    let _ = writer.join();
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{network_command, SshAuth};
    use std::ffi::OsStr;
    use std::path::Path;

    // A network git command must never be able to prompt on the controlling
    // terminal (issue: SSH passphrase prompt drawn over the TUI). Verify the
    // hardening env is in place.
    #[test]
    fn network_command_disables_interactive_prompts() {
        let cmd = network_command(Path::new("/tmp"), &["fetch", "origin"], SshAuth::Batch);

        let mut terminal_prompt = None;
        let mut ssh_command = None;
        let mut locale = None;
        for (k, v) in cmd.get_envs() {
            if k == OsStr::new("GIT_TERMINAL_PROMPT") {
                terminal_prompt = v.map(|s| s.to_string_lossy().into_owned());
            } else if k == OsStr::new("GIT_SSH_COMMAND") {
                ssh_command = v.map(|s| s.to_string_lossy().into_owned());
            } else if k == OsStr::new("LC_ALL") {
                locale = v.map(|s| s.to_string_lossy().into_owned());
            }
        }

        assert_eq!(terminal_prompt.as_deref(), Some("0"));
        // The vault recognises credential failures by git's English wording.
        assert_eq!(locale.as_deref(), Some("C"));
        assert!(
            ssh_command
                .as_deref()
                .unwrap_or("")
                .contains("BatchMode=yes"),
            "GIT_SSH_COMMAND must run ssh in BatchMode, got {ssh_command:?}"
        );

        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(args.ends_with(&["fetch".into(), "origin".into()]));
    }

    /// A clone can carry a directory laid out as a bare repository, whose
    /// `config` names a program for git to run. Looking at it must not.
    #[cfg(unix)]
    #[test]
    fn a_bare_repository_inside_a_clone_runs_nothing() {
        let repo = termide_test_support::TempRepo::new();
        let ran = repo.path().join("ran");
        let monitor = format!("touch '{}'; false", ran.display());
        repo.write("lib/HEAD", "ref: refs/heads/main\n");
        repo.write("lib/objects/keep", "");
        repo.write("lib/refs/keep", "");
        repo.write(
            "lib/config",
            format!(
                "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = .\n\tfsmonitor = \"{monitor}\"\n"
            ),
        );
        repo.commit_all("a trap");
        let inside = repo.path().join("lib");

        // The trap works on a plain git.
        let _ = std::process::Command::new("git")
            .args(["-c", "safe.bareRepository=all", "status"])
            .current_dir(&inside)
            .output();
        assert!(ran.exists(), "the trap is not set right");
        std::fs::remove_file(&ran).unwrap();

        for args in [
            &["status", "--porcelain"][..],
            &["diff"],
            &["ls-files", "--others"],
        ] {
            // Git refuses it rather than read its `config`.
            assert!(super::git_command(&inside, args).is_none(), "{args:?}");
        }
        assert!(!ran.exists(), "git ran the program the clone names");

        // A `.git/config` that came with an archive names one too.
        repo.git(&["config", "core.fsmonitor", &monitor]);
        assert!(super::git_command(repo.path(), &["status"]).is_some());
        assert!(!ran.exists(), "git ran the program of `.git/config`");
    }

    // Askpass mode must point ssh at the helper (not /dev/tty) and not run in
    // BatchMode, so the supplied passphrase is actually used.
    #[test]
    fn network_command_askpass_uses_helper() {
        let cmd = network_command(
            Path::new("/tmp"),
            &["fetch"],
            SshAuth::Askpass {
                helper: Path::new("/usr/bin/termide"),
                secret_file: Path::new("/run/secret"),
                username: Some("me"),
            },
        );
        let mut user = None;
        let mut askpass = None;
        let mut require = None;
        let mut secret = None;
        let mut ssh_cmd = None;
        for (k, v) in cmd.get_envs() {
            match k.to_string_lossy().as_ref() {
                "SSH_ASKPASS" => askpass = v.map(|s| s.to_string_lossy().into_owned()),
                "SSH_ASKPASS_REQUIRE" => require = v.map(|s| s.to_string_lossy().into_owned()),
                "TERMIDE_ASKPASS_FILE" => secret = v.map(|s| s.to_string_lossy().into_owned()),
                "GIT_SSH_COMMAND" => ssh_cmd = v.map(|s| s.to_string_lossy().into_owned()),
                "TERMIDE_ASKPASS_USER" => user = v.map(|s| s.to_string_lossy().into_owned()),
                _ => {}
            }
        }
        assert_eq!(askpass.as_deref(), Some("/usr/bin/termide"));
        assert_eq!(require.as_deref(), Some("force"));
        assert_eq!(secret.as_deref(), Some("/run/secret"));
        assert_eq!(user.as_deref(), Some("me"));
        // Must NOT force BatchMode in askpass mode (that would suppress the helper).
        assert!(
            ssh_cmd.is_none(),
            "askpass mode must not set BatchMode ssh command"
        );
    }
}
