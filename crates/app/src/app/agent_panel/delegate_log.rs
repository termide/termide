//! The session log a delegated task writes as it runs.

use std::path::{Path, PathBuf};

use termide_agent_core::{Message, Session, SessionParent, Spender, Usage};
use termide_agent_tools::SubagentOutcome;

/// The log of a delegated task's session, written as the task runs, so what
/// the delegate did can be read, searched and carried on afterwards. Nothing
/// is written when the log cannot be started; the task runs all the same.
pub(super) struct DelegateLog(pub(super) Option<Session>);

impl DelegateLog {
    /// A log in `dir`, of a session in `cwd` naming `parent`, that starts
    /// on its connection and model (empty for an agent's own) with its
    /// agent, as a panel's does; none without a `dir`.
    pub(super) fn start(
        dir: Option<&Path>,
        cwd: &Path,
        parent: SessionParent,
        run: &DelegateRun,
    ) -> Self {
        let Some(dir) = dir else {
            return Self(None);
        };
        let mut session = match Session::create_delegate_on(dir, cwd, parent, run.route.clone()) {
            Ok(session) => session,
            Err(error) => {
                log::warn!("cannot start a delegate's session log: {error}");
                return Self(None);
            }
        };
        let mut written = session.append_connection_change(run.connection).map(drop);
        if !run.model.is_empty() {
            written = written.and_then(|()| {
                session
                    .append_model_change(run.provider, run.model, run.context_window)
                    .map(drop)
            });
        }
        if let Err(error) = written.and_then(|()| session.append_agent_change(run.agent).map(drop))
        {
            log::warn!("delegate session write failed: {error}");
        }
        Self(Some(session))
    }

    /// The log a delegated task already made, taken up to be run on: its
    /// header and its steps stay as they are, and the run goes on from there.
    pub(super) fn resume(session: Session) -> Self {
        Self(Some(session))
    }

    /// Log what the task's reviewer spent since the last look, by model, as
    /// a panel logs its own reviewer's; the sum comes back for the outcome.
    pub(super) fn note_reviews(&mut self, reviews: &termide_agent_core::SpentMeter) -> Usage {
        let mut total = Usage::default();
        for (model, usage) in reviews.take_by_model() {
            total.add(&usage);
            if let Some(session) = &mut self.0 {
                if let Err(error) = session.append_spent(Spender::Reviewer, &model, usage) {
                    log::warn!("delegate session write failed: {error}");
                }
            }
        }
        total
    }

    /// Record that the task's context was compacted, as a panel's log does,
    /// so the task carried on from the log goes on from the summary.
    pub(super) fn note_compaction(
        &mut self,
        summary: &str,
        tokens_before: u64,
        kept: usize,
        tokens_after: u64,
        call: &termide_agent_core::CompactionCall,
    ) {
        if let Some(session) = self.0.as_mut().filter(|_| !summary.is_empty()) {
            if let Err(error) = session.append_compaction_with(
                summary,
                tokens_before,
                kept,
                Some(tokens_after),
                Some(call.clone()),
            ) {
                log::warn!("delegate session write failed: {error}");
            }
        }
    }

    /// Write a finished message of the task's.
    pub(super) fn note(&mut self, message: &Message) {
        if let Some(session) = &mut self.0 {
            if let Err(error) = session.append_message(message) {
                log::warn!("delegate session write failed: {error}");
            }
        }
    }

    /// Record that the task's run started, after its first message, as a
    /// panel's does: from here the log reads as a run under way, so a task
    /// cut off by termide quitting is known as unfinished and its session
    /// offers to carry on.
    pub(super) fn note_run_start(&mut self) {
        if let Some(session) = &mut self.0 {
            if let Err(error) = session.append_run_start() {
                log::warn!("delegate session write failed: {error}");
            }
        }
    }

    /// Record that the task's run ended, `paused` when it stands at a pause
    /// rather than an answer: the reopened session then asks to carry it on.
    pub(super) fn note_run_end(&mut self, paused: bool) {
        if let Some(session) = &mut self.0 {
            if let Err(error) = session.append_run_end(paused) {
                log::warn!("delegate session write failed: {error}");
            }
        }
    }

    /// Record the session an external agent opened for the task, so the
    /// task carried on from this log goes on in it.
    pub(super) fn note_external_session(&mut self, agent: &str, session_id: &str) {
        if let Some(session) = &mut self.0 {
            if let Err(error) = session.append_external_session(agent, session_id) {
                log::warn!("delegate session write failed: {error}");
            }
        }
    }

    /// The external agent's session the task ran in, when the agent still
    /// holds it, and what the log holds of the task, for an agent that does
    /// not: told it as a recap.
    pub(super) fn external_resume(
        &self,
    ) -> (Option<termide_agent_core::ExternalSessionRef>, Vec<Message>) {
        self.0.as_ref().map_or((None, Vec::new()), |session| {
            (session.external_session(), session.context_messages())
        })
    }

    /// Where the task works: the directory its log names.
    pub(super) fn cwd(&self) -> Option<PathBuf> {
        self.0.as_ref().map(|session| session.header().cwd.clone())
    }

    /// The log's path, when there is one.
    pub(super) fn path(&self) -> Option<PathBuf> {
        self.0.as_ref().map(|session| session.path().to_path_buf())
    }

    /// `outcome` with the log noted beside it.
    pub(super) fn into_outcome(self, mut outcome: SubagentOutcome) -> SubagentOutcome {
        outcome.session = self.0.map(|session| session.path().to_path_buf());
        outcome
    }
}

/// What a delegate's session starts on, for its log.
pub(super) struct DelegateRun<'a> {
    pub(super) connection: &'a str,
    /// The connection's provider kind.
    pub(super) provider: &'a str,
    pub(super) model: &'a str,
    pub(super) context_window: Option<u64>,
    pub(super) agent: &'a str,
    /// Where the user agreed to have it run, when that is not its agent's
    /// own route.
    pub(super) route: Option<termide_agent_core::DelegateRoute>,
}
