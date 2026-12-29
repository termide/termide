//! The terminal of a custom command run in the background: it runs out of
//! the layout and a panel only shows it, so closing that panel hands it back
//! still running. The panel stays, readable, once the command has ended.

use std::path::Path;

use portable_pty::CommandBuilder;

use crate::{SharedChild, Terminal};

/// Runs the command's line, `$1`, in a shell of its own with `SIGHUP`
/// ignored: a program the line leaves running (`gimp x.png &`) would
/// otherwise be hung up as its shell, the terminal's session leader, exits.
const RUN_LINE: &str = "trap '' HUP\nexec sh -c \"$1\"";

/// Tells how the command of a terminal ended, wherever the terminal is.
#[derive(Clone)]
pub struct CommandExit(SharedChild);

impl CommandExit {
    /// The command's exit code; `None` while it runs.
    pub fn code(&self) -> Option<u32> {
        let mut child = self.0.lock().unwrap_or_else(|e| e.into_inner());
        child.try_wait().ok().flatten().map(|s| s.exit_code())
    }
}

impl Terminal {
    /// A terminal running `line` through `sh -c` in `cwd`, for the
    /// background command `id`, titled `title`. `env` is applied in order:
    /// variables to set, and with `None` to unset. Pagers are off unless
    /// `env` names one: nobody may be there to leave them.
    pub fn new_background_command(
        rows: u16,
        cols: u16,
        id: u64,
        line: &str,
        cwd: &Path,
        env: &[(String, Option<String>)],
        title: &str,
    ) -> anyhow::Result<Self> {
        let mut cmd = CommandBuilder::new("sh");
        cmd.args(["-c", RUN_LINE, "sh", line]);
        let mut set: Vec<(String, String)> = ["PAGER", "GIT_PAGER", "MANPAGER"]
            .map(|name| (name.to_string(), "cat".to_string()))
            .into();
        for (name, value) in env {
            set.retain(|(set, _)| set != name);
            match value {
                Some(value) => set.push((name.clone(), value.clone())),
                None => cmd.env_remove(name),
            }
        }
        let (mut term, _) = Self::spawn_command(
            rows,
            cols,
            cmd,
            Some(cwd.to_path_buf()),
            &set,
            title.to_string(),
            None,
        )?;
        term.background_command = Some(id);
        Ok(term)
    }

    /// The id of the background command this terminal runs, if it is one's.
    pub fn background_command(&self) -> Option<u64> {
        self.background_command
    }

    /// How the terminal's command ends.
    pub fn command_exit(&self) -> CommandExit {
        CommandExit(self.child.clone())
    }

    /// Whether a panel only shows this terminal, which lives on elsewhere
    /// when the panel closes: an agent's, or a background command's.
    pub fn is_borrowed(&self) -> bool {
        self.agent_shell || self.background_command.is_some()
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use termide_core::Panel;

    fn run(line: &str, env: &[(String, Option<String>)]) -> Terminal {
        Terminal::new_background_command(10, 80, 7, line, Path::new("/"), env, "job").unwrap()
    }

    fn ended(terminal: &Terminal) -> u32 {
        let exit = terminal.command_exit();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(code) = exit.code() {
                return code;
            }
            assert!(Instant::now() < deadline, "the command does not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for(terminal: &Terminal, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !crate::clipboard::tail_text(&terminal.screen, 50)
            .0
            .contains(text)
        {
            assert!(Instant::now() < deadline, "no {text:?} on the screen");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_exit_code_and_the_output_outlive_the_command() {
        let terminal = run(
            "echo \"it's $X\"; exit 3",
            &[("X".into(), Some("on".into()))],
        );
        assert_eq!(ended(&terminal), 3);
        wait_for(&terminal, "it's on");
        assert!(!terminal.should_auto_close(), "its last output stays");
    }

    #[test]
    fn a_panel_showing_a_running_command_closes_without_asking() {
        let terminal = run("sleep 30; true", &[]);
        assert!(terminal.is_borrowed());
        assert!(terminal.needs_close_confirmation().is_none());
        assert!(terminal.to_state(Path::new("/")).is_none());
        assert!(terminal.has_running_processes());
        assert_eq!(terminal.command_exit().code(), None);
    }

    #[test]
    fn a_program_the_line_leaves_running_is_not_hung_up() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("mark");
        let line = format!("(sleep 0.5; : > '{}') &", mark.display());
        let terminal = run(&line, &[]);
        assert_eq!(ended(&terminal), 0);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !mark.exists() {
            assert!(Instant::now() < deadline, "it was ended with its shell");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn dropping_the_terminal_ends_the_command() {
        let terminal = run("sleep 300; true", &[]);
        let exit = terminal.command_exit();
        drop(terminal);
        let deadline = Instant::now() + Duration::from_secs(20);
        while exit.code().is_none() {
            assert!(Instant::now() < deadline, "it runs on");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
