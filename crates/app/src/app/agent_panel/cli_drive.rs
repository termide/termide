//! The run of a subagent on a CLI agent once its process is up.

use std::path::Path;

use anyhow::Result;
use termide_agent_core::{
    AcpConfig, AgentEvent, Backend, CancelToken, ChainedHooks, Message, ModeHandle,
    PermissionAnswer, PermissionRules, ReviewerSetup, ToolRegistry, ToolUpdate, UserMessage,
};
use termide_agent_tools::SubagentOutcome;

use super::delegate_log::DelegateLog;
use super::steps::StepBudget;
use super::subagents::SubagentReport;

/// The run of a subagent on a CLI agent once its process is up.
pub(super) struct CliDrive<'a> {
    /// What the user does to the task from a panel following it.
    pub(super) control: &'a termide_panel_agent::DelegateControl,
    pub(super) name: &'a str,
    /// The model to pick for the task, empty for the agent's own.
    pub(super) model: &'a str,
    /// The reasoning level to pick, as the agent names it; empty for its
    /// own.
    pub(super) reasoning: &'a str,
    /// The agent's own permission requests, refused: nobody watches. `None`
    /// when they go to the user of its parent's panel instead.
    pub(super) permission_rx:
        Option<&'a std::sync::mpsc::Receiver<termide_agent_core::PermissionEnvelope>>,
    pub(super) refusal: &'a str,
    /// The model calls it may take before it is cut off.
    pub(super) steps: StepBudget,
    /// The `start_session` call that handed the task over.
    pub(super) call: &'a str,
    /// Where it works: its calls' paths are shown relative to it.
    pub(super) cwd: &'a Path,
    /// The connection its agent runs on, named when the task stops there.
    pub(super) connection: &'a str,
    pub(super) budget: &'a CancelToken,
    pub(super) cancel: &'a CancelToken,
    /// The run ended while its panel's pause held it — the panel closed —
    /// so its log reads as paused, to be carried on.
    pub(super) held_at_end: std::cell::Cell<bool>,
}

impl CliDrive<'_> {
    /// Pick the model, hand `backend` the task and follow it to its end,
    /// reporting what it says; `starting` says whether its handshake is
    /// still under way.
    pub(super) fn run(
        &self,
        backend: &dyn Backend,
        starting: &dyn Fn() -> bool,
        message: UserMessage,
        log: &mut DelegateLog,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> Result<SubagentOutcome, String> {
        let stopped = || {
            self.cancel.is_cancelled()
                || self.budget.is_cancelled()
                || self.control.stop_token().is_cancelled()
        };
        // The model goes before the task does, so the whole task runs on it.
        if !self.model.is_empty() {
            while starting() && !stopped() {
                std::thread::sleep(CLI_SUBAGENT_POLL);
            }
            let models = backend.available_models();
            match termide_agent_acp::match_model(self.model, &models) {
                Some(id) => {
                    if let Err(error) = backend.select_model(id) {
                        log::warn!(
                            "subagent {}: cannot pick {}: {error}",
                            self.name,
                            self.model
                        );
                    }
                }
                None if !models.is_empty() => log::warn!(
                    "subagent {}: no model {}; its default runs",
                    self.name,
                    self.model
                ),
                None => {}
            }
        }
        // So does the reasoning level; one the model does not offer is
        // skipped, as for a panel.
        if !self.reasoning.is_empty() {
            while starting() && !stopped() {
                std::thread::sleep(CLI_SUBAGENT_POLL);
            }
            backend.apply_choices(vec![(
                termide_agent_core::THOUGHT_LEVEL_OPTION.to_string(),
                self.reasoning.to_string(),
            )]);
        }
        if stopped() {
            return Err("the subagent was stopped".into());
        }
        let origin = message.origin.clone();
        backend
            .prompt(message)
            .map_err(|error| format!("the subagent did not start: {error:?}"))?;
        let mut report = SubagentReport::new(self.steps.clone(), self.connection, self.call);
        let mut aborted: Option<std::time::Instant> = None;
        let mut idle = 0;
        // The agent runs its own loop, which no pause reaches: held at its
        // panel's pause, its turn is cut short, and once the pause is lifted
        // the same session is asked to carry on.
        let mut holding: Option<std::time::Instant> = None;
        // Something came of the turn: an agent cut short before that may go
        // on with the cut prompt out of sight, so the cut waits for it.
        let mut heard = false;
        'run: loop {
            for envelope in self.permission_rx.into_iter().flat_map(|rx| rx.try_iter()) {
                let _ = envelope
                    .reply
                    .send(PermissionAnswer::DenyWithReason(self.refusal.to_string()).into());
            }
            let mut ended = false;
            for event in backend.drain() {
                heard = true;
                if let AgentEvent::MessageEnd(message) = &event {
                    log.note(message);
                }
                match event {
                    AgentEvent::MessageEnd(Message::Assistant(message)) => {
                        let over = report.turn();
                        report.said(&message, on_update);
                        if over {
                            self.budget.cancel();
                        }
                    }
                    AgentEvent::ToolExecutionStart { call } => {
                        report.called(&call, self.cwd, on_update);
                    }
                    AgentEvent::ToolExecutionEnd { result } => {
                        report.call_ended(&result, on_update);
                    }
                    AgentEvent::ExternalSession { agent, session_id } => {
                        log.note_external_session(&agent, &session_id);
                    }
                    AgentEvent::AgentEnd => {
                        ended = true;
                        break;
                    }
                    _ => {}
                }
            }
            // An agent that went away without saying it ended is over too,
            // as is one that does not end within a while of being stopped.
            idle = if backend.is_busy() { 0 } else { idle + 1 };
            // A cut that does not end the turn within a while is taken as
            // ended, as a stop's is.
            let over = ended
                || idle > 1
                || holding.is_some_and(|at| at.elapsed() > CLI_SUBAGENT_ABORT_WAIT);
            if over && holding.is_some() && !stopped() {
                // The cut turn is over: wait out the pause, then go on.
                while self.control.is_paused() && !stopped() {
                    std::thread::sleep(CLI_SUBAGENT_POLL);
                }
                if stopped() {
                    // A pause still on: its panel closed, holding it.
                    self.held_at_end.set(self.control.is_paused());
                    break 'run;
                }
                let mut carry_on = UserMessage::text(CLI_SUBAGENT_CARRY_ON);
                carry_on.origin.clone_from(&origin);
                if backend.prompt(carry_on).is_err() {
                    break 'run;
                }
                (holding, heard, idle) = (None, false, 0);
                continue;
            }
            if over || aborted.is_some_and(|at| at.elapsed() > CLI_SUBAGENT_ABORT_WAIT) {
                break;
            }
            if aborted.is_none() && stopped() {
                aborted = Some(std::time::Instant::now());
                // Stopped while its turn was being cut for the pause: the
                // pause still on means its panel closed, holding it.
                if holding.is_some() {
                    self.held_at_end.set(self.control.is_paused());
                }
                self.budget.cancel();
                backend.abort();
            } else if holding.is_none() && heard && self.control.is_paused() {
                holding = Some(std::time::Instant::now());
                backend.abort();
            }
            std::thread::sleep(CLI_SUBAGENT_POLL);
        }
        Ok(match self.control.ended_by_user() {
            Some(why) if !self.cancel.is_cancelled() => report.ended_by_user(why),
            _ => report.into_outcome(self.cancel.is_cancelled()),
        })
    }
}

/// What a subagent on a CLI agent runs with, built as for termide's loop.
pub(super) struct CliSubagent {
    /// How its process is named in the logs.
    pub(super) name: String,
    /// The connection it runs on, named when the task stops there.
    pub(super) connection: String,
    /// The model calls it may take before it is cut off.
    pub(super) steps: StepBudget,
    /// Reviews its requests in `auto` mode.
    pub(super) reviewer: ReviewerSetup,
    /// How its process runs.
    pub(super) config: AcpConfig,
    /// The model to pick for the task, empty for the agent's own.
    pub(super) model: String,
    /// The reasoning level to pick, as the agent names it; empty for its
    /// own.
    pub(super) reasoning: String,
    pub(super) system_prompt: String,
    pub(super) tools: ToolRegistry,
    pub(super) skills: Vec<termide_agent_core::SkillInfo>,
    pub(super) hooks: ChainedHooks,
    pub(super) rules: PermissionRules,
    /// Its live mode, following its parent's panel.
    pub(super) mode: ModeHandle,
    /// Puts its questions to the user of its parent's panel.
    pub(super) asker: Option<termide_agent_core::UserAsker>,
    /// Puts its permission requests to that user.
    pub(super) prompter: Option<termide_agent_core::ChannelPrompter>,
    /// Its parent's panel, whose reads and changes its own count as.
    pub(super) panel: Option<u64>,
    /// Whether it runs on that panel's own connection, see
    /// [`termide_panel_agent::live::Parked::follows_panel`].
    pub(super) follows_panel: bool,
}

/// How often a subagent on a CLI agent is looked at while it runs.
pub(super) const CLI_SUBAGENT_POLL: std::time::Duration = std::time::Duration::from_millis(50);
/// How often a call waiting on a task looks whether the user asked it aside.
pub(super) const DETACH_POLL: std::time::Duration = std::time::Duration::from_millis(100);

/// How long a stopped subagent on a CLI agent may take to end its turn.
const CLI_SUBAGENT_ABORT_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// What a subagent on a CLI agent is told once the pause that cut its turn
/// short is lifted.
const CLI_SUBAGENT_CARRY_ON: &str = "You were paused, not stopped: carry the task on from where \
     you were cut off. Do not start it over.";
