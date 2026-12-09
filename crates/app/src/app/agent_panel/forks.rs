//! Forks of an agent session: the copies a panel or an agent's
//! `start_session` call makes, and the names they take.

use std::path::{Path, PathBuf};

use anyhow::Result;
use termide_agent_core::{ForkSource, Session, SessionParent, SessionSummary, UserMessage};
use termide_panel_agent::AgentPanel;

use super::connections::usable_connection;
use super::{restore_numbered_agent_panel, session_dir_of};
use crate::app::App;

/// The external agent's session a fork of `source` working in `cwd`
/// branches off: the one the source runs on, when it still does. The agent
/// keeps its sessions by directory, so a copy working elsewhere opens one of
/// its own there.
pub(super) fn fork_source(
    source: &Session,
    cwd: &Path,
    opened: Option<std::sync::mpsc::Sender<()>>,
) -> Option<ForkSource> {
    source
        .external_session()
        .filter(|_| source.header().cwd == cwd)
        .map(|session| ForkSource { session, opened })
}

/// A fork the agent asked for: the id of its `start_session` call, the part of the
/// work the fork takes over, as the agent's message, and the name the copy
/// takes for it.
pub(in crate::app) struct Handover {
    pub call: String,
    pub first: UserMessage,
    pub title: String,
}

/// What the copy's log answers the `start_session` call with, in place of
/// the result the session it was copied from gets.
pub(super) const FORKED_RESULT: &str = "This session is the fork this call made: a copy of the \
     conversation in a panel of its own. The part of the work it takes over comes next. \
     Nothing goes back to the session it was copied from, which carries on with the rest; \
     you work on with the user here.";

/// [`FORKED_RESULT`] for a fork run out of sight whose answer goes back to
/// the session it was copied from.
pub(super) const FORKED_REPORTING: &str = "This session is the fork this call made: a copy of the \
     conversation, run out of sight. The part of the work it takes over comes next; your \
     final message is its answer, and goes back to the session it was copied from, which \
     carries on with the rest.";

/// [`FORKED_RESULT`] for a fork run out of sight whose answer goes nowhere.
const FORKED_SILENT: &str = "This session is the fork this call made: a copy of the \
     conversation, run out of sight. The part of the work it takes over comes next. Nothing \
     goes back to the session it was copied from, which carries on with the rest.";

/// Bring the copy at `copy` to rest where the run that forked it stood: the
/// call `call` answered with `result` as the one that made the fork, any
/// other call of that reply as one the fork does not run, and the run ended.
pub(super) fn settle_fork(copy: &Path, call: &str, result: &str) -> Result<(), String> {
    let mut session = Session::open_exclusive(copy).map_err(|error| error.to_string())?;
    session
        .settle(|open| {
            if open.id == call {
                termide_agent_core::ToolResultMessage::text(open, result)
            } else {
                termide_agent_core::ToolResultMessage::error(
                    open,
                    "not run: the session was forked before this call ran",
                )
            }
        })
        .map_err(|error| error.to_string())
}

impl App {
    /// Copy the session of panel `from` into a log of its own for a fork run
    /// out of sight, named after `title` and naming `parent` as the session
    /// that started it: the copy's path, brought to rest with the call
    /// answered as the one that made the fork. `report`: its answer goes back.
    pub(in crate::app) fn copy_for_agent(
        &mut self,
        from: Option<u64>,
        parent: SessionParent,
        title: &str,
        report: bool,
    ) -> Result<PathBuf, String> {
        let source = self
            .layout_manager
            .iter_all_panels_mut()
            .filter_map(|panel| panel.downcast_mut::<AgentPanel>())
            .find(|panel| Some(panel.panel_id()) == from)
            .ok_or("the panel this call comes from is gone")?;
        // The reply that made this call may still wait among the runtime's
        // events: applied now, the copy holds it.
        source.flush_runtime();
        let path = source
            .session_path()
            .ok_or("this session keeps no log to copy")?
            .to_path_buf();
        let cwd = source.cwd().to_path_buf();
        let source = Session::open(&path).map_err(|error| error.to_string())?;
        let name = fork_name(&source, Some(title));
        let call = parent.call.clone();
        let copy = source
            .fork_delegate(&cwd, name.as_deref(), parent)
            .map_err(|error| format!("cannot copy this session: {error}"))?;
        let result = if report {
            FORKED_REPORTING
        } else {
            FORKED_SILENT
        };
        settle_fork(&copy, &call, result).map_err(|error| {
            let _ = std::fs::remove_file(&copy);
            format!("cannot copy this session: {error}")
        })?;
        Ok(copy)
    }

    /// The banner of a fresh agent panel asked to work elsewhere: let the
    /// user pick the directory, starting from the one it works in.
    pub(in crate::app) fn ask_agent_cwd(&mut self, session: Option<PathBuf>, cwd: PathBuf) {
        let t = termide_i18n::t();
        let modal = termide_modal::DirectoryPickerModal::new(
            cwd.clone(),
            t.agent_cwd_title().to_string(),
            t.directory_picker_select().to_string(),
        )
        .with_keybindings(&self.state.config.file_manager.keybindings);
        self.state.set_pending_action(
            termide_state::PendingAction::ChangeAgentCwd { session, cwd },
            termide_modal::ActiveModal::DirectoryPicker(Box::new(modal)),
        );
    }

    /// The picked directory for the agent panel that asked: its session log
    /// moves to that directory's sessions, keeping the connection, model and
    /// agent it was set up with, and the panel is rebuilt there in place —
    /// its tools, agents, hooks and shell all come from where it works.
    pub(in crate::app) fn handle_change_agent_cwd(
        &mut self,
        value: termide_modal::ModalOutput,
        session: Option<&Path>,
        cwd: &Path,
    ) -> Result<()> {
        let Some(new_cwd) = value.get::<PathBuf>() else {
            return Ok(());
        };
        if new_cwd == cwd {
            return Ok(());
        }
        // A modal moves no focus, so the panel that asked is the focused one;
        // checked all the same, as nothing else may be replaced. The log is
        // compared with the panel's own: its saved state leaves out a log
        // nothing was sent in, which is every log a panel that may move holds.
        let same_session = self
            .layout_manager
            .active_panel()
            .and_then(|panel| panel.downcast_ref::<AgentPanel>())
            .is_some_and(|panel| panel.session_path() == session);
        if !same_session {
            return Ok(());
        }
        let (agent, setup) = match self
            .layout_manager
            .active_panel_mut()
            .and_then(|panel| panel.to_state(Path::new("")))
        {
            Some(termide_core::PanelState::Agent {
                cwd: active_cwd,
                agent,
                setup,
                ..
            }) if active_cwd == cwd => (agent, setup),
            _ => return Ok(()),
        };
        let settings = self.state.config.ai.clone();
        if usable_connection(&settings).is_none() {
            let t = termide_i18n::t();
            self.show_error_modal(t.agent_not_configured().to_string());
            return Ok(());
        }
        // A log that cannot move is left where it is, and the panel starts
        // over on a fresh one in the new directory.
        let moved = session
            .zip(session_dir_of(new_cwd))
            .and_then(|(path, dir)| {
                Session::open(path)
                    .and_then(|log| log.move_into(&dir, new_cwd))
                    .map_err(|error| {
                        log::warn!("cannot move the agent session {}: {error}", path.display());
                    })
                    .ok()
            });
        // Rebuilt in place, the panel keeps its number: other agents address
        // it by that.
        let number = self
            .layout_manager
            .active_panel()
            .and_then(|panel| panel.downcast_ref::<AgentPanel>())
            .map(AgentPanel::panel_id);
        let Some(panel) = restore_numbered_agent_panel(
            &settings,
            &self.project_root,
            new_cwd.clone(),
            moved,
            agent,
            setup,
            number,
            None,
        ) else {
            return Ok(());
        };
        // The old panel lets its log go; it finds the file moved, and an
        // empty one it would have discarded is already gone.
        if let Some(mut old) = self.layout_manager.replace_active_panel(Box::new(panel)) {
            old.kill_processes();
        }
        self.state.needs_redraw = true;
        self.auto_save_layout();
        Ok(())
    }
}

/// The name a fork of `source` takes, so the two are told apart in the
/// session picker and in the panel's title: `Refactor` becomes `Refactor (2)`,
/// then `Refactor (3)`. A source the user never named is labelled by its first
/// prompt, so the copy takes that with the counter on it — otherwise the
/// picker would show two identical rows, which is what the suffix is for.
///
/// `None` when there is nothing to tell apart: a session nothing was ever sent
/// to. Naming its copy would mark that copy worth keeping — a named session
/// survives even when empty — and so leave an empty log on the disk that
/// would otherwise be discarded once its panel closes.
///
/// The counter counts up from the names already in the directory, so forking
/// one session twice gives two different names without either panel having to
/// remember the other. Two forks cannot race for one number: this runs on the
/// app's main thread, which is the only place a fork is made.
///
/// `title` is the name the agent gave a fork it asked for: the copy takes it
/// as it is, and with a counter only when another session there has it.
pub(super) fn fork_name(source: &Session, title: Option<&str>) -> Option<String> {
    if source.is_empty() {
        return None;
    }
    let taken: Vec<String> = source
        .path()
        .parent()
        .and_then(|dir| Session::list(dir).ok())
        .map(|list| {
            list.into_iter()
                .filter_map(|summary| summary.name)
                .collect()
        })
        .unwrap_or_default();
    let title = title.map(str::trim).filter(|title| !title.is_empty());
    if let Some(title) = title.filter(|title| !taken.iter().any(|name| name == title)) {
        return Some(title.to_string());
    }
    // A name forked before keeps its counter, so the next one counts on from
    // it rather than starting again at two.
    let base = match title {
        Some(title) => Session::split_fork_counter(title).0.to_string(),
        None => match source.name() {
            Some(name) => Session::split_fork_counter(name).0.to_string(),
            None => SessionSummary::from(source).label(),
        },
    };
    (2..)
        .find(|n| !taken.iter().any(|name| name == &format!("{base} ({n})")))
        .map(|n| format!("{base} ({n})"))
}

/// How long a fork's name runs, in characters, when it comes from the first
/// line of the request the agent handed over.
pub(super) const FORK_TITLE_CHARS: usize = 48;

/// The name of a fork the agent asked for: the `title` it gave, or else the
/// first line of the part of the work it handed over, cut short — so the
/// panel says what that copy is doing rather than repeating the name of the
/// session it came from.
pub(super) fn fork_title(title: Option<&str>, prompt: &str) -> String {
    if let Some(title) = title.map(str::trim).filter(|title| !title.is_empty()) {
        return title.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= FORK_TITLE_CHARS {
        return line;
    }
    let cut: String = line.chars().take(FORK_TITLE_CHARS - 1).collect();
    // Cut at the last word that fits, when there is one to cut at.
    let cut = match cut.rsplit_once(' ') {
        Some((words, _)) if !words.is_empty() => words,
        _ => cut.as_str(),
    };
    format!("{}…", cut.trim_end())
}
