//! Whether a terminal can take another command: which custom command opened
//! it, and whether its shell waits at an empty prompt.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::{Terminal, TitleSource};

/// The custom command a terminal was opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOrigin {
    /// The command's identifier in `commands.toml`.
    pub name: String,
    /// Whether it is the project's command rather than the user's.
    pub is_project: bool,
    /// The directory it was started in.
    pub cwd: PathBuf,
    /// The variables its shell was started with.
    pub env: Vec<(String, String)>,
}

/// What was typed at the shell since it last had an empty line.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum Typed {
    #[default]
    Nothing,
    /// A line not sent yet: another one would be glued to it.
    Line,
    /// A line sent when the shell had shown `prompts` prompts; the next
    /// prompt says it was read, and what it ran is over.
    Sent { prompts: u64 },
}

impl Terminal {
    /// The custom command this terminal was opened for, if any.
    pub fn command_origin(&self) -> Option<&CommandOrigin> {
        self.command_origin.as_ref()
    }

    /// Remember the custom command this terminal is opened for.
    pub fn set_command_origin(&mut self, origin: CommandOrigin) {
        self.command_origin = Some(origin);
    }

    /// Whether the user has typed at the shell's prompt, so that where the
    /// shell stands is the user's doing and not only its command's.
    pub fn used_by_hand(&self) -> bool {
        self.used_by_hand
    }

    /// Whether the shell is in `dir` right now.
    pub fn stands_in(&self, dir: &Path) -> bool {
        // Asked of the process, not the cache the title reads: a `cd` just
        // made must count.
        let cwd = self.read_shell_cwd_raw();
        let real = |path: &Path| dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        cwd == dir || real(&cwd) == real(dir)
    }

    /// Whether the shell waits at an empty prompt, so a line typed now runs
    /// as a command of its own. In doubt, it does not.
    pub fn is_idle(&self) -> bool {
        if self.agent_shell
            || !matches!(self.title, TitleSource::Shell { .. })
            || !self.is_alive()
            || !self.shell_in_foreground()
        {
            return false;
        }
        let screen = self.read_screen();
        if screen.use_alt_screen {
            return false;
        }
        // A shell that reports its prompts is believed; of one that does
        // not, the foreground process is all there is to go by.
        let prompts = screen.marks.prompts();
        let reports = self.marks_expected || prompts > 0;
        let at_prompt = !reports || screen.marks.at_prompt();
        match self.typed {
            Typed::Nothing => at_prompt,
            Typed::Line => false,
            Typed::Sent { prompts: before } => at_prompt && (!reports || prompts > before),
        }
    }

    /// Whether the shell itself, and not a program it runs, reads the
    /// terminal. Jobs in the background, a prompt theme's helpers among
    /// them, do not count.
    #[cfg(unix)]
    fn shell_in_foreground(&self) -> bool {
        let leader = self
            .pty
            .lock()
            .ok()
            .and_then(|pty| pty.process_group_leader())
            .and_then(|pid| u32::try_from(pid).ok());
        leader.is_some() && leader == self.shell_pid
    }

    #[cfg(not(unix))]
    fn shell_in_foreground(&self) -> bool {
        !termide_core::Panel::has_running_processes(self)
    }

    /// Note a key about to go to the program in the terminal.
    pub(crate) fn note_key(&mut self, key: &KeyEvent) {
        let sends = (key.code == KeyCode::Enter && key.modifiers.is_empty())
            || (key.modifiers == KeyModifiers::CONTROL
                && matches!(key.code, KeyCode::Char('c' | 'C')));
        self.note_input(sends);
    }

    /// Note text the user pasted: a line until sent.
    pub(crate) fn note_paste(&mut self) {
        self.note_input(false);
    }

    /// Note a line typed by the app, Enter included.
    pub(crate) fn note_command(&mut self) {
        let prompts = self.read_screen().marks.prompts();
        self.typed = Typed::Sent { prompts };
    }

    fn note_input(&mut self, sends: bool) {
        let (alt_screen, prompts, at_prompt) = {
            let screen = self.read_screen();
            (
                screen.use_alt_screen,
                screen.marks.prompts(),
                screen.marks.at_prompt(),
            )
        };
        // A full-screen program reads its keys itself; none reach the shell.
        if alt_screen {
            return;
        }
        if at_prompt || prompts == 0 {
            self.used_by_hand = true;
        }
        self.typed = if sends {
            Typed::Sent { prompts }
        } else {
            Typed::Line
        };
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::time::Duration;

    use super::*;
    use termide_test_support::poll_until;

    fn key(term: &mut Terminal, code: KeyCode, modifiers: KeyModifiers) {
        let key = KeyEvent::new(code, modifiers);
        termide_core::Panel::handle_key(
            term,
            termide_core::KeyChord {
                raw: key,
                canonical: key,
            },
        );
    }

    fn screen_has_line(term: &Terminal, line: &str) -> bool {
        term.read_screen().active_buffer().iter().any(|row| {
            let mut text = String::new();
            for cell in row {
                cell.push_text(&mut text);
            }
            text.trim() == line
        })
    }

    fn becomes_idle(term: &Terminal) -> bool {
        poll_until(Duration::from_secs(20), || term.is_idle())
    }

    fn bash(dir: &Path) -> Terminal {
        let home = [("HOME".to_string(), dir.display().to_string())];
        Terminal::spawn_shell(24, 80, "/bin/bash", Some(dir.to_path_buf()), &home).unwrap()
    }

    #[test]
    fn a_shell_is_idle_only_at_an_empty_prompt() {
        if !Path::new("/bin/bash").exists() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut term = bash(dir.path());
        assert!(becomes_idle(&term));
        assert!(!term.used_by_hand());

        // A program, then a builtin, which has no process of its own.
        // The program says it runs: `Ctrl+C` between bash's start mark and the
        // program's own start is lost now and then, on a busy machine.
        let program = "sh -c 'echo u\"\"p; exec sleep 300'";
        for line in [program, "read answer"] {
            term.send_command(line).unwrap();
            assert!(!term.is_idle(), "{line} was only just typed");
            let runs = poll_until(Duration::from_secs(20), || {
                !term.read_screen().marks.at_prompt()
            });
            assert!(runs && !term.is_idle(), "{line} runs");
            if line == program {
                let up = || screen_has_line(&term, "up");
                assert!(poll_until(Duration::from_secs(20), up), "{line} runs");
            }
            key(&mut term, KeyCode::Char('c'), KeyModifiers::CONTROL);
            assert!(becomes_idle(&term), "{line} was interrupted");
        }
        assert!(
            !term.used_by_hand(),
            "Ctrl+C went to the command, not the prompt"
        );

        // A line not sent yet would be glued to the next command.
        key(&mut term, KeyCode::Char(':'), KeyModifiers::NONE);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!term.is_idle(), "a line is being typed");
        assert!(term.used_by_hand());
        key(&mut term, KeyCode::Enter, KeyModifiers::NONE);
        assert!(becomes_idle(&term), "the line was sent");

        // An unfinished command goes on at the next line.
        term.paste_text("echo 'open").unwrap();
        key(&mut term, KeyCode::Enter, KeyModifiers::NONE);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!term.is_idle(), "the quote is still open");
    }

    #[test]
    fn a_terminal_follows_its_shells_directory() {
        if !Path::new("/bin/bash").exists() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let mut term = bash(dir.path());
        assert!(becomes_idle(&term));
        assert!(term.stands_in(dir.path()));
        term.send_command("cd sub").unwrap();
        assert!(becomes_idle(&term));
        assert!(!term.stands_in(dir.path()));
        assert!(term.stands_in(&dir.path().join("sub")));
    }

    // A command run in place of a shell never hands the terminal back.
    #[test]
    fn a_terminal_without_a_shell_is_never_idle() {
        let argv = ["cat".to_string()];
        let term = Terminal::new_with_command(24, 80, &argv).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!term.is_idle());
    }
}
