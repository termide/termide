//! The terminal panel a `terminal` command runs in: one already open that can
//! take it, or a new one.

use std::path::{Path, PathBuf};

use termide_config::commands::{CommandItem, CommandReuse};
use termide_config::Quoting;
use termide_core::Panel;
use termide_panel_terminal::{CommandOrigin, Terminal};

use super::super::App;

/// How an open terminal can take a command, the best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    /// The command's own: its line is typed there.
    Own,
    /// The command's own, but its shell was started with other variables or
    /// the command left it in another directory: a new shell takes its place.
    Restart,
    /// Another idle one in the command's directory: the line is typed there.
    Other,
}

fn is_origin(origin: &CommandOrigin, command: &CommandItem) -> bool {
    origin.name == command.name && origin.is_project == command.is_project
}

/// Whether `terminal` can take `command`, to run in `cwd` with `env`.
fn fit(
    terminal: &Terminal,
    command: &CommandItem,
    cwd: &Path,
    env: &[(String, String)],
) -> Option<Fit> {
    let origin = terminal.command_origin();
    let own = origin.filter(|origin| is_origin(origin, command));
    let may_take = match command.reuse() {
        CommandReuse::Never => false,
        CommandReuse::Own => own.is_some(),
        // Variables a shell was started with stay in it: neither the
        // command's go into another's shell, nor another's into its run.
        CommandReuse::Idle => {
            own.is_some() || (env.is_empty() && origin.is_none_or(|o| o.env.is_empty()))
        }
    };
    if !may_take || !terminal.is_idle() {
        return None;
    }
    let here = terminal.stands_in(cwd);
    // A new shell in its place ends the old one with all it started: a
    // server in the background, a suspended editor.
    let restart = || (!terminal.has_running_processes()).then_some(Fit::Restart);
    let Some(own) = own else {
        return here.then_some(Fit::Other);
    };
    if here {
        return if own.env == env {
            Some(Fit::Own)
        } else {
            restart()
        };
    }
    // `cd sub && make` leaves its shell in `sub`. A shell the user has moved
    // is the user's.
    (own.cwd == cwd && !terminal.used_by_hand())
        .then(restart)
        .flatten()
}

/// The best of `panels` to take the command and its position; of equals, the
/// one at `active`, then the first.
fn find<'a>(
    panels: impl Iterator<Item = &'a dyn Panel>,
    active: Option<usize>,
    command: &CommandItem,
    cwd: &Path,
    env: &[(String, String)],
) -> Option<(usize, Fit)> {
    panels
        .enumerate()
        .filter_map(|(position, panel)| {
            let terminal = panel.downcast_ref::<Terminal>()?;
            Some((position, fit(terminal, command, cwd, env)?))
        })
        .min_by_key(|(position, fit)| (*fit, Some(*position) != active))
}

/// The directory `command` was started in, when `panel` is its own terminal
/// and only the command has moved the shell since: run from there again, it
/// starts where it did, not where it ended.
pub(super) fn launch_dir(panel: &dyn Panel, command: &CommandItem) -> Option<PathBuf> {
    let terminal = panel.downcast_ref::<Terminal>()?;
    let origin = terminal.command_origin()?;
    (is_origin(origin, command) && !terminal.used_by_hand()).then(|| origin.cwd.clone())
}

impl App {
    /// Run `command` in a terminal panel, which gets the focus; `line` makes
    /// the line to type from the quoting of the panel's shell.
    pub(super) fn run_in_command_terminal(
        &mut self,
        command: &CommandItem,
        cwd: PathBuf,
        env: Vec<(String, String)>,
        line: impl Fn(Quoting) -> String,
    ) {
        let found = find(
            self.layout_manager.iter_all_panels().map(|p| p.as_ref()),
            self.layout_manager.active_panel_position(),
            command,
            &cwd,
            &env,
        );
        if let Some((position, Fit::Own | Fit::Other)) = found {
            let terminal = self
                .layout_manager
                .iter_all_panels_mut()
                .nth(position)
                .and_then(|panel| panel.downcast_mut::<Terminal>());
            if let Some(terminal) = terminal {
                // A refused line is told by the terminal itself.
                let _ = terminal.send_command(&line(terminal.shell_kind().quoting()));
                let pid = terminal.child_pid();
                self.focus_terminal(pid);
                return;
            }
        }

        let height = self.state.terminal.height.saturating_sub(3);
        let width = self.state.terminal.width.saturating_sub(2);
        let mut terminal = match Terminal::new_with_cwd_env(height, width, Some(cwd.clone()), &env)
        {
            Ok(terminal) => terminal,
            Err(e) => {
                log::error!(
                    "Failed to create terminal for command '{}': {}",
                    command.name,
                    e
                );
                self.show_error_modal(termide_i18n::t().command_run_failed_fmt(&e.to_string()));
                return;
            }
        };
        let _ = terminal.send_command(&line(terminal.shell_kind().quoting()));
        terminal.set_command_origin(CommandOrigin {
            name: command.name.clone(),
            is_project: command.is_project,
            cwd,
            env,
        });
        match found {
            Some((position, _)) => {
                let pid = terminal.child_pid();
                self.layout_manager
                    .replace_panel_at(position, Box::new(terminal));
                self.state.needs_watcher_registration = true;
                self.focus_terminal(pid);
            }
            None => self.add_panel(Box::new(terminal)),
        }
        self.auto_save_layout();
    }

    /// Focus the terminal panel whose shell is `pid`.
    fn focus_terminal(&mut self, pid: Option<u32>) {
        self.layout_manager.focus_panel_where(|panel| {
            panel
                .downcast_ref::<Terminal>()
                .is_some_and(|terminal| terminal.child_pid() == pid)
        });
        self.state.needs_redraw = true;
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::time::Duration;
    use termide_config::commands::CommandMetadata;
    use termide_test_support::poll_until;

    fn command(name: &str, reuse: CommandReuse) -> CommandItem {
        CommandItem {
            name: name.into(),
            command: Some("true".into()),
            mode: Default::default(),
            cwd: Default::default(),
            is_project: false,
            metadata: Some(CommandMetadata {
                reuse: Some(reuse),
                ..Default::default()
            }),
        }
    }

    fn env(value: &str) -> Vec<(String, String)> {
        vec![("TERMIDE_PARAM_X".into(), value.into())]
    }

    /// An idle terminal in `dir`, opened by the command `origin` if given.
    fn terminal(dir: &Path, origin: Option<&str>, env: &[(String, String)]) -> Terminal {
        let mut term =
            Terminal::new_with_cwd_env(24, 80, Some(dir.to_path_buf()), env).expect("a terminal");
        if let Some(name) = origin {
            term.set_command_origin(CommandOrigin {
                name: name.into(),
                is_project: false,
                cwd: dir.to_path_buf(),
                env: env.to_vec(),
            });
        }
        settle(&term);
        term
    }

    fn settle(term: &Terminal) {
        assert!(
            poll_until(Duration::from_secs(20), || term.is_idle()),
            "the shell never got to its prompt"
        );
    }

    #[test]
    fn a_command_takes_its_own_idle_terminal() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let test = command("test", CommandReuse::Own);
        let mut term = terminal(dir.path(), Some("test"), &[]);

        assert_eq!(fit(&term, &test, dir.path(), &[]), Some(Fit::Own));
        assert_eq!(
            fit(&term, &test, dir.path(), &env("1")),
            Some(Fit::Restart),
            "other variables need another shell"
        );
        assert_eq!(fit(&term, &test, elsewhere.path(), &[]), None);
        let mut project = test.clone();
        project.is_project = true;
        assert_eq!(fit(&term, &project, dir.path(), &[]), None);
        let never = command("test", CommandReuse::Never);
        assert_eq!(fit(&term, &never, dir.path(), &[]), None);

        term.send_command("sleep 300").unwrap();
        assert_eq!(fit(&term, &test, dir.path(), &[]), None, "it is busy");
    }

    #[test]
    fn a_command_that_moved_its_shell_starts_where_it_did() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let test = command("test", CommandReuse::Own);
        let mut term = terminal(dir.path(), Some("test"), &[]);
        term.send_command("cd sub").unwrap();
        settle(&term);
        assert_eq!(launch_dir(&term, &test).as_deref(), Some(dir.path()));
        assert_eq!(fit(&term, &test, dir.path(), &[]), Some(Fit::Restart));

        // The user's own `cd` is left alone.
        term.send_cd(&dir.path().join("sub")).unwrap();
        settle(&term);
        assert_eq!(launch_dir(&term, &test), None);
        assert_eq!(fit(&term, &test, dir.path(), &[]), None);
    }

    /// Its idle shell may have a server in the background or a suspended
    /// editor, which a new shell in the same panel would end.
    #[test]
    fn a_terminal_with_background_jobs_is_not_restarted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        let test = command("test", CommandReuse::Own);
        let mut term = terminal(dir.path(), Some("test"), &[]);
        term.send_command("sleep 300 &").unwrap();
        settle(&term);

        assert_eq!(fit(&term, &test, dir.path(), &[]), Some(Fit::Own));
        assert_eq!(fit(&term, &test, dir.path(), &env("1")), None);
        term.send_command("cd sub").unwrap();
        settle(&term);
        assert_eq!(fit(&term, &test, dir.path(), &[]), None);
    }

    #[test]
    fn another_idle_terminal_is_taken_only_when_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let idle = command("test", CommandReuse::Idle);
        let plain = terminal(dir.path(), None, &[]);
        assert_eq!(
            fit(&plain, &command("test", CommandReuse::Own), dir.path(), &[]),
            None
        );
        assert_eq!(fit(&plain, &idle, dir.path(), &[]), Some(Fit::Other));
        assert_eq!(fit(&plain, &idle, dir.path(), &env("1")), None);
        let others = terminal(dir.path(), Some("deploy"), &env("prod"));
        assert_eq!(fit(&others, &idle, dir.path(), &[]), None);

        // Its own comes before any other, wherever the focus is.
        let own = terminal(dir.path(), Some("test"), &[]);
        let panels: [&dyn Panel; 3] = [&plain, &others, &own];
        assert_eq!(
            find(panels.into_iter(), Some(0), &idle, dir.path(), &[]),
            Some((2, Fit::Own))
        );
    }
}
