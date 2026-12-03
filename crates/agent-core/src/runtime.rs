//! Worker-thread host for an [`Agent`], following termide's background
//! pipeline convention: `std::thread` plus `mpsc`, polled from `tick()`.
//!
//! Prompts travel over a channel and run one at a time. Steering, follow-up
//! and abort must reach a loop that is blocked inside `run`, so they go
//! out-of-band through the shared [`QueueHandle`] and [`CancelToken`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::agent::{Agent, AgentEvent, Hooks, QueueHandle, Reconnect, Refit};
use crate::cancel::CancelToken;
use crate::classifier::ReviewerSetup;
use crate::compaction::CompactionReason;
use crate::goal::GoalPrompt;
use crate::handoff::HandoffPrompt;
use crate::layers::SkillInfo;
use crate::message::{Message, ToolCall, UserMessage};
use crate::permissions::{ChannelPrompter, Mode, ModeHandle, PermissionRules, PersistRule};
use crate::plan::PlanPrompt;
use crate::provider::ModelSpec;
use crate::session::ExternalSessionRef;
use crate::tool::{ToolContext, ToolRegistry};
use std::path::PathBuf;

/// Why a prompt was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptError {
    /// A run is in progress; queue the text with `steer` or `follow_up`.
    Busy,
    /// The worker thread is gone.
    Stopped,
    /// The backend has no such knob: an external agent takes no model,
    /// tool or prompt changes from the panel.
    Unsupported,
}

impl std::fmt::Display for PromptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("agent is busy"),
            Self::Stopped => f.write_str("agent runtime has stopped"),
            Self::Unsupported => f.write_str("not available for an external agent"),
        }
    }
}

impl std::error::Error for PromptError {}

enum WorkerCommand {
    Prompt(UserMessage),
    /// Continue a paused run on the existing transcript (no new message).
    Resume,
    /// Try again the request a failed reply left unanswered.
    Retry,
    /// Applied to the agent between runs.
    Update(Box<dyn FnOnce(&mut Agent) + Send>),
    /// Summarise the older part of the transcript now, on the user's word.
    Compact(Option<String>),
    /// Judge whether the autonomous goal is reached (`/goal`), read-only.
    Judge(String),
    /// Write a handoff brief of the unfinished work (`/handoff`), read-only.
    Handoff,
    Shutdown,
}

/// A model an external backend offers for the panel's picker. The built-in
/// loop lists its models through its [`crate::Provider`] instead; these come
/// from an ACP agent that advertises its models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendModel {
    /// Id the backend expects back in [`Backend::select_model`].
    pub id: String,
    /// Human label for the picker; falls back to the id.
    pub name: String,
}

/// A setting an external agent offers for its session: an ACP config option
/// of the `select` type (reasoning effort, fast mode, the agent's own mode,
/// …), with the value in use and the values it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendOption {
    /// Id the backend expects back in [`Backend::set_option`].
    pub id: String,
    /// Human label; falls back to the id.
    pub name: String,
    /// ACP's semantic category (`mode`, `model`, `thought_level`,
    /// `model_config`, or the agent's own), when it gave one.
    pub category: Option<String>,
    /// The value in use.
    pub current: String,
    /// The values it takes, in the agent's order; `id` is the value.
    pub values: Vec<BackendModel>,
}

impl BackendOption {
    /// Whether the option belongs to `category`.
    #[must_use]
    pub fn is(&self, category: &str) -> bool {
        self.category.as_deref() == Some(category)
    }

    /// The label of the value in use.
    #[must_use]
    pub fn current_name(&self) -> &str {
        self.values
            .iter()
            .find(|value| value.id == self.current)
            .map_or(self.current.as_str(), |value| value.name.as_str())
    }
}

/// Whether a restored setting is to be asked for: `id` (the model under
/// [`crate::MODEL_OPTION`]) is offered with `value` among its values, and
/// `value` is not already in effect. A value the agent no longer offers is
/// left as the agent has it.
#[must_use]
pub fn choice_wanted(
    id: &str,
    value: &str,
    models: &[BackendModel],
    current_model: Option<&str>,
    options: &[BackendOption],
) -> bool {
    if id == crate::MODEL_OPTION {
        models.iter().any(|m| m.id == value) && current_model != Some(value)
    } else {
        options
            .iter()
            .find(|o| o.id == id)
            .is_some_and(|o| o.current != value && o.values.iter().any(|v| v.id == value))
    }
}

/// How a pick [`Backend::choose`] asked for off the caller's thread went:
/// setting `id` (the model under [`crate::MODEL_OPTION`]) to `value`, or the
/// agent's error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceOutcome {
    pub id: String,
    pub value: String,
    pub result: Result<(), String>,
}

/// A command an external agent offers (ACP's `available_commands_update`),
/// run by sending `/<name> <input>` as a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCommand {
    pub name: String,
    pub description: String,
    /// What to type after the name, empty when it takes nothing.
    pub hint: String,
}

/// What the panel hands an external backend when it starts it.
pub struct BackendSetup {
    pub cwd: PathBuf,
    /// Permission prompts go to the user through this.
    pub prompter: ChannelPrompter,
    /// Set by the panel's abort.
    pub cancel: CancelToken,
    /// The same rules the built-in agent runs under (config plus this
    /// session's grants): read-only commands and rules an external agent's
    /// permission requests match are answered without troubling the user.
    pub rules: PermissionRules,
    /// The panel's live permission mode, which those decisions follow.
    pub mode: ModeHandle,
    /// Persists an "allow always" grant to the configuration, as for the
    /// built-in agent; `None` when there is nowhere to write it.
    pub persist: Option<PersistRule>,
    /// termide's system prompt for the agent, for a backend that takes it in
    /// place of its own. It never holds plan mode's instructions: a prompt
    /// fixed for the session would keep them after the mode went off.
    pub system_prompt: String,
    /// Plan mode's texts, which a backend whose prompt cannot change tells
    /// the agent as notes before its turns: the instructions while the mode
    /// is on, `leave` once it went off.
    pub plan: PlanPrompt,
    /// Whether the session log records plan mode, so an agent session
    /// resumed from it may hold plan instructions it was not told are off.
    pub plan_seen: bool,
    /// The `/goal` judge's and the `/handoff` brief's texts, which a backend
    /// without a call of its own for them sends the agent as a request.
    pub goal: GoalPrompt,
    pub handoff: HandoffPrompt,
    /// The `auto` mode reviewer, which judges the agent's requests (and its
    /// calls of termide's tools) as the built-in loop's.
    pub reviewer: ReviewerSetup,
    /// termide's tools, for a backend that has the agent call them in place
    /// of its own; `None` offers none.
    pub host_tools: Option<HostTools>,
    /// The agent's own session of this conversation, when the log names
    /// one it can still resume.
    pub resume: Option<ExternalSessionRef>,
    /// For a fork's copy, the agent's session of the source to branch off
    /// when the agent forks sessions: the copy goes on in a session of its
    /// own holding the same conversation, with no recap. Taken when there is
    /// no session of the copy's own to resume.
    pub fork: Option<ForkSource>,
    /// The conversation so far, as the log has it, for an agent that
    /// cannot resume a session of its own: it is told a recap instead.
    pub history: Vec<Message>,
}

/// The agent's session a fork's copy branches off, and who waits for it.
pub struct ForkSource {
    pub session: ExternalSessionRef,
    /// Dropped once the copy has its session — branched off, or opened anew
    /// when it could not branch — or never will: whoever holds the receiver
    /// (the `start_session` call that forks, so that its source goes on only after the branch)
    /// waits for that.
    pub opened: Option<std::sync::mpsc::Sender<()>>,
}

/// termide's tools served to an external agent, and the hooks every call
/// runs through: the built-in loop's chain, the permission decisions
/// included, so a call is judged the same whoever's model made it.
pub struct HostTools {
    pub tools: ToolRegistry,
    pub hooks: Box<dyn Hooks>,
    /// What each call runs with besides its directory, which is the
    /// agent's: the panel's asker, suggester and shell runner, so
    /// `question` and `suggest_command` reach the user as they do from the
    /// built-in loop.
    pub context: ToolContext,
    /// The skills the `skill` tool loads, for an agent served it beside its
    /// own tools and prompt, which does not list them (see
    /// [`crate::companion_tools`]).
    pub skills: Vec<SkillInfo>,
    /// The panel's session log the agent's conversation is written to, so
    /// `recall` leaves out what is still in the agent's context; `None` for
    /// a run that keeps no log (a subagent).
    pub session_id: Option<String>,
}

/// A call the agent stopped waiting on that termide still runs for it:
/// Claude Code moves a long call to the background to take a message typed
/// meanwhile. `call` is as its block in the transcript has it.
#[derive(Debug, Clone, PartialEq)]
pub struct BackgroundCall {
    pub call: ToolCall,
    pub elapsed: std::time::Duration,
}

/// What the panel drives: the built-in agent on its worker thread, or an
/// external agent speaking ACP. Events come out through [`Backend::drain`]
/// from the panel's `tick()` either way.
pub trait Backend: Send {
    /// Start a run; [`PromptError::Busy`] while one is active.
    fn prompt(&self, message: UserMessage) -> Result<(), PromptError>;
    /// Queue a message for the running turn's next boundary.
    fn steer(&self, message: UserMessage);
    /// Queued messages: `(steering, follow_up)`.
    fn queue_lens(&self) -> (usize, usize);
    /// Take back every message still queued (not yet delivered), oldest
    /// first, so the UI can put the text back in its input to edit; the
    /// default has no queue to take from.
    fn take_queued(&self) -> Vec<UserMessage> {
        Vec::new()
    }
    /// How many of the messages [`Self::queue_lens`] counts the running
    /// turn already holds: offered to it or taken by it, not yet logged.
    /// They are the oldest of those counted, and [`Self::take_queued`]
    /// cannot take them back. The default hands nothing over early.
    fn handed_over(&self) -> usize {
        0
    }
    /// Ask the active run to stop.
    fn abort(&self);
    /// Whether a run can pause at a step boundary: the built-in loop can; an
    /// external agent, which runs its own loop, cannot.
    fn can_pause(&self) -> bool {
        false
    }
    /// Ask the active run to pause gracefully at the next step boundary; the
    /// default is a no-op (an external agent has no such control).
    fn pause(&self) {}
    /// Withdraw a pause asked for that the run has not reached yet; the
    /// default is a no-op, like [`Self::pause`].
    fn cancel_pause(&self) {}
    /// Continue a paused run; the default reports it is unsupported.
    fn resume(&self) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }
    /// Try again the request the last run failed on, without a new message
    /// from the user; the default reports it is unsupported.
    fn retry(&self) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }
    fn is_busy(&self) -> bool;
    /// Everything that happened since the last call, without blocking.
    fn drain(&self) -> Vec<AgentEvent>;
    /// Run on `model` (an id or a reasoning level changed): between runs at
    /// once, during one from its next step. [`PromptError::Unsupported`] for
    /// an external agent, whose model goes through [`Self::select_model`].
    fn set_model(&self, _model: ModelSpec) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }
    /// Set aside the prompt and tools the agent takes where its prompt
    /// cache is lost anyway ([`QueueHandle::set_refit`]); `None` withdraws
    /// them. Nothing for an external agent, whose prompt is its own.
    fn set_refit(&self, _refit: Option<Refit>) {}
    /// Move the built-in agent to another connection: at once between
    /// runs, during one from its next step ([`QueueHandle::set_reconnect`]).
    /// [`PromptError::Unsupported`] for an external agent, which is
    /// restarted on the connection instead.
    fn reconnect(&self, _reconnect: Reconnect) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }
    /// Change the built-in agent between runs; [`PromptError::Unsupported`]
    /// for an external one.
    fn update(&self, update: Box<dyn FnOnce(&mut Agent) + Send>) -> Result<(), PromptError>;
    /// Summarise the older part of the transcript now (`/compact`), with an
    /// optional focus; [`PromptError::Unsupported`] for an external agent.
    fn compact(&self, focus: Option<String>) -> Result<(), PromptError>;
    /// Judge whether the autonomous goal is reached (`/goal`); the default
    /// reports it is unsupported (an external agent has no such call).
    fn judge(&self, _goal: String) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }
    /// Write a handoff brief of the unfinished work (`/handoff`); the default
    /// reports it is unsupported (an external agent has no such call).
    fn handoff(&self) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }
    /// Models the backend offers for a picker, current first when known. Empty
    /// means it cannot enumerate them (the built-in loop lists via its
    /// provider instead); an ACP agent that advertises models returns them.
    fn available_models(&self) -> Vec<BackendModel> {
        Vec::new()
    }
    /// The backend's current model id, when it tracks one (an ACP agent).
    fn current_model(&self) -> Option<String> {
        None
    }
    /// Whether an external agent is still starting: its handshake has not
    /// finished, so its models and settings are not known yet. The built-in
    /// loop is ready at once.
    fn is_starting(&self) -> bool {
        false
    }
    /// Whether the backend's session opened anew on a conversation it is to
    /// be told before its next request (an external agent that could neither
    /// resume nor branch a session). The built-in loop holds its history.
    fn awaits_recap(&self) -> bool {
        false
    }
    /// How full the context is and how large it is, `(used, size)` in tokens,
    /// when the backend reports it (an ACP agent's `usage_update`). The
    /// built-in loop's figures come from its own messages instead.
    fn context_usage(&self) -> Option<(u64, u64)> {
        None
    }
    /// Whether the session's permission mode means something to this backend:
    /// the built-in loop, or an external agent whose calls termide judges or
    /// whose own modes the panel's are mapped onto. The default — an external
    /// agent answering only to its own configuration — does not follow it.
    fn follows_mode(&self) -> bool {
        false
    }
    /// The session's permission mode is now `mode`. The built-in loop reads
    /// the shared handle; an external agent maps it onto its own modes.
    fn set_mode(&self, _mode: Mode) {}
    /// Whether the model calls termide's tools: the built-in loop's, or those
    /// served to an external agent in place of its own. The default — an
    /// external agent on its own tools — does not, so the session has no
    /// toolset of termide's to show or switch.
    fn runs_host_tools(&self) -> bool {
        false
    }
    /// Whether the model works under termide's system prompt: the built-in
    /// loop's, or an external agent's that takes it in place of its own. The
    /// default — an external agent on its own prompt — does not.
    fn takes_system_prompt(&self) -> bool {
        false
    }
    /// Whether an external agent on its own tools is served the tools of
    /// termide's MCP servers beside them, through termide's checks. The
    /// default takes none.
    fn takes_mcp_tools(&self) -> bool {
        false
    }
    /// Serve `tools` in place of the termide tools the external agent has
    /// (all of them, or its MCP servers' alone, as the two above say), so
    /// that a change of the set, such as an MCP server of termide's
    /// connecting or going, reaches it. The built-in loop changes its tools through
    /// [`Backend::update`] instead; the default here says it is unsupported.
    fn update_host_tools(&self, _tools: ToolRegistry) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }
    /// termide's MCP servers have all answered (connected, failed or waiting
    /// for a sign-in) and their tools are handed over: an agent that lists
    /// its tools once, when its session starts, may start it now. The
    /// default has nothing waiting on it.
    fn host_tools_settled(&self) {}
    /// Switch the backend's model for the runs that follow, reporting the
    /// agent's own error on failure. The built-in loop changes model through
    /// [`Backend::update`] instead; the default here says it is unsupported.
    fn select_model(&self, _model_id: String) -> Result<(), String> {
        Err("model selection is not supported".to_string())
    }
    /// The settings the backend offers beside its model (an ACP agent's
    /// config options), in its order. The model is not among them: it goes
    /// through [`Self::available_models`]. Empty for the built-in loop.
    fn config_options(&self) -> Vec<BackendOption> {
        Vec::new()
    }
    /// The commands the backend offers of its own, run by sending
    /// `/<name> <input>` as a request; none for the built-in loop.
    fn agent_commands(&self) -> Vec<AgentCommand> {
        Vec::new()
    }
    /// Set option `id` to `value`, at any time — during a run too, where the
    /// agent applies it as soon as it can; reports the agent's own error.
    fn set_option(&self, _id: String, _value: String) -> Result<(), String> {
        Err("options are not supported".to_string())
    }
    /// Ask for a session's saved settings when it is restored: `(id, value)`
    /// pairs, the model under [`crate::MODEL_OPTION`]. The model goes first,
    /// as the settings offered can change with it; each setting is then
    /// asked for only when it is offered and not already in effect (see
    /// [`choice_wanted`]). The agent's answers can take seconds and several
    /// panels restore at once, so a backend that waits on its agent asks off
    /// the caller's thread; its [`Self::current_model`] and
    /// [`Self::config_options`] show the settings once they are taken. A
    /// refusal is logged, as the user did not ask for it then. The default
    /// asks here, one after another.
    fn apply_choices(&self, mut choices: Vec<(String, String)>) {
        choices.sort_by_key(|(id, _)| id != crate::MODEL_OPTION);
        for (id, value) in choices {
            let current_model = self.current_model();
            if !choice_wanted(
                &id,
                &value,
                &self.available_models(),
                current_model.as_deref(),
                &self.config_options(),
            ) {
                continue;
            }
            let outcome = if id == crate::MODEL_OPTION {
                self.select_model(value.clone())
            } else {
                self.set_option(id.clone(), value.clone())
            };
            if let Err(error) = outcome {
                log::warn!("cannot ask the agent for {id} = {value}: {error}");
            }
        }
    }
    /// Set `id` (the model under [`crate::MODEL_OPTION`]) to `value`, as the
    /// user picked it. `Some` with the outcome when it was settled here;
    /// `None` when the backend asks off the caller's thread and reports it
    /// through [`Self::choice_outcomes`]. A pick goes to the agent after
    /// whatever was asked before it, and a restored setting still waiting
    /// (see [`Self::apply_choices`]) gives way to it. The default asks here.
    fn choose(&self, id: String, value: String) -> Option<Result<(), String>> {
        Some(if id == crate::MODEL_OPTION {
            self.select_model(value)
        } else {
            self.set_option(id, value)
        })
    }
    /// The picks of [`Self::choose`] settled off the caller's thread since
    /// the last call, in the order they were made.
    fn choice_outcomes(&self) -> Vec<ChoiceOutcome> {
        Vec::new()
    }
    /// The calls the agent moved to the background that termide still runs
    /// for it, the longest-running first; none for the built-in loop, which
    /// waits on every call it makes.
    fn background_calls(&self) -> Vec<BackgroundCall> {
        Vec::new()
    }
    /// Stop the call in the background known as `id`, as the user's stop
    /// stops a call; whether there was one.
    fn stop_background_call(&self, _id: &str) -> bool {
        false
    }
    /// Stop and hand the built-in agent back, when there is one.
    fn into_agent(self: Box<Self>) -> Option<Agent>;
}

impl Backend for AgentRuntime {
    fn prompt(&self, message: UserMessage) -> Result<(), PromptError> {
        AgentRuntime::prompt(self, message)
    }

    /// The loop's hooks read the shared mode handle.
    fn follows_mode(&self) -> bool {
        true
    }

    fn runs_host_tools(&self) -> bool {
        true
    }

    fn takes_system_prompt(&self) -> bool {
        true
    }

    fn can_pause(&self) -> bool {
        true
    }
    fn steer(&self, message: UserMessage) {
        AgentRuntime::steer(self, message);
    }
    fn queue_lens(&self) -> (usize, usize) {
        self.queues().lens()
    }
    fn take_queued(&self) -> Vec<UserMessage> {
        let (mut steering, follow_up) = self.clear_queue();
        steering.extend(follow_up);
        steering
    }
    fn abort(&self) {
        AgentRuntime::abort(self);
    }
    fn pause(&self) {
        AgentRuntime::pause(self);
    }
    fn cancel_pause(&self) {
        AgentRuntime::cancel_pause(self);
    }
    fn resume(&self) -> Result<(), PromptError> {
        AgentRuntime::resume(self)
    }
    fn retry(&self) -> Result<(), PromptError> {
        AgentRuntime::retry(self)
    }
    fn is_busy(&self) -> bool {
        AgentRuntime::is_busy(self)
    }
    fn drain(&self) -> Vec<AgentEvent> {
        AgentRuntime::drain(self)
    }
    fn update(&self, update: Box<dyn FnOnce(&mut Agent) + Send>) -> Result<(), PromptError> {
        AgentRuntime::update(self, update)
    }
    fn set_model(&self, model: ModelSpec) -> Result<(), PromptError> {
        AgentRuntime::set_model(self, model)
    }
    fn set_refit(&self, refit: Option<Refit>) {
        self.queues.set_refit(refit);
    }
    fn reconnect(&self, reconnect: Reconnect) -> Result<(), PromptError> {
        AgentRuntime::reconnect(self, reconnect)
    }
    fn compact(&self, focus: Option<String>) -> Result<(), PromptError> {
        AgentRuntime::compact(self, focus)
    }
    fn judge(&self, goal: String) -> Result<(), PromptError> {
        AgentRuntime::judge(self, goal)
    }
    fn handoff(&self) -> Result<(), PromptError> {
        AgentRuntime::handoff(self)
    }
    fn into_agent(self: Box<Self>) -> Option<Agent> {
        (*self).shutdown()
    }
}

/// Owns the worker thread that runs the agent.
pub struct AgentRuntime {
    commands: Sender<WorkerCommand>,
    events: Receiver<AgentEvent>,
    queues: QueueHandle,
    cancel: CancelToken,
    busy: Arc<AtomicBool>,
    worker: Option<JoinHandle<Agent>>,
}

impl AgentRuntime {
    /// Move `agent` onto a new thread. `hooks` run on that thread.
    #[must_use]
    pub fn spawn(agent: Agent, hooks: Box<dyn Hooks>) -> Self {
        Self::spawn_with_cancel(agent, hooks, CancelToken::new())
    }

    /// Like [`AgentRuntime::spawn`], sharing `cancel` with anything else that
    /// must notice an abort (a blocking permission prompt, for example).
    #[must_use]
    pub fn spawn_with_cancel(
        mut agent: Agent,
        mut hooks: Box<dyn Hooks>,
        cancel: CancelToken,
    ) -> Self {
        let (commands, command_rx) = mpsc::channel::<WorkerCommand>();
        let (event_tx, events) = mpsc::channel::<AgentEvent>();
        let queues = agent.queues();
        let busy = Arc::new(AtomicBool::new(false));

        let worker_cancel = cancel.clone();
        let worker_busy = busy.clone();
        let worker = std::thread::Builder::new()
            .name("termide-agent".into())
            .spawn(move || {
                while let Ok(command) = command_rx.recv() {
                    // A switch the last run did not reach applies before
                    // anything else, so a later one between runs wins.
                    agent.adopt_next_model();
                    match command {
                        WorkerCommand::Prompt(prompt) => {
                            agent.run(prompt, hooks.as_mut(), &worker_cancel, &mut |event| {
                                // A closed receiver means the UI dropped the
                                // runtime; the run finishes on its own.
                                let _ = event_tx.send(event);
                            });
                            worker_busy.store(false, Ordering::Release);
                        }
                        WorkerCommand::Resume => {
                            agent.resume(hooks.as_mut(), &worker_cancel, &mut |event| {
                                let _ = event_tx.send(event);
                            });
                            worker_busy.store(false, Ordering::Release);
                        }
                        WorkerCommand::Retry => {
                            agent.retry(hooks.as_mut(), &worker_cancel, &mut |event| {
                                let _ = event_tx.send(event);
                            });
                            worker_busy.store(false, Ordering::Release);
                        }
                        WorkerCommand::Update(update) => update(&mut agent),
                        WorkerCommand::Compact(focus) => {
                            let _ = agent.compact(
                                CompactionReason::Manual,
                                focus.as_deref(),
                                &worker_cancel,
                                &mut |event| {
                                    let _ = event_tx.send(event);
                                },
                            );
                        }
                        WorkerCommand::Judge(goal) => {
                            let _ = agent.judge(&goal, &worker_cancel, &mut |event| {
                                let _ = event_tx.send(event);
                            });
                        }
                        WorkerCommand::Handoff => {
                            agent.handoff(&worker_cancel, &mut |event| {
                                let _ = event_tx.send(event);
                            });
                        }
                        WorkerCommand::Shutdown => break,
                    }
                }
                agent
            })
            .expect("spawn agent worker thread");

        Self {
            commands,
            events,
            queues,
            cancel,
            busy,
            worker: Some(worker),
        }
    }

    /// Start a run. Fails with [`PromptError::Busy`] while one is active;
    /// callers then choose between `steer` and `follow_up`.
    pub fn prompt(&self, message: UserMessage) -> Result<(), PromptError> {
        if self.worker.is_none() {
            return Err(PromptError::Stopped);
        }
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(PromptError::Busy);
        }
        self.cancel.reset();
        self.commands
            .send(WorkerCommand::Prompt(message))
            .map_err(|_| {
                self.busy.store(false, Ordering::Release);
                PromptError::Stopped
            })
    }

    /// Change the agent for the runs that follow (model, system prompt,
    /// tools). Refused while a run is active: the worker reads commands only
    /// between runs, so the change would otherwise land silently after the
    /// current one.
    pub fn update(
        &self,
        update: impl FnOnce(&mut Agent) + Send + 'static,
    ) -> Result<(), PromptError> {
        if self.worker.is_none() {
            return Err(PromptError::Stopped);
        }
        if self.is_busy() {
            return Err(PromptError::Busy);
        }
        self.commands
            .send(WorkerCommand::Update(Box::new(update)))
            .map_err(|_| PromptError::Stopped)
    }

    /// Run on `model` from now: between runs through [`Self::update`], during
    /// one from its next step, which takes it at the boundary.
    pub fn set_model(&self, model: ModelSpec) -> Result<(), PromptError> {
        if self.worker.is_none() {
            return Err(PromptError::Stopped);
        }
        if self.is_busy() {
            self.queues.set_next_model(model);
            return Ok(());
        }
        self.update(move |agent| agent.set_model(model))
    }

    /// Move the agent to another connection: between runs at once, during
    /// one from its next step, as [`Self::set_model`] does a model.
    pub fn reconnect(&self, reconnect: Reconnect) -> Result<(), PromptError> {
        if self.worker.is_none() {
            return Err(PromptError::Stopped);
        }
        if self.is_busy() {
            self.queues.set_reconnect(reconnect);
            return Ok(());
        }
        self.update(move |agent| agent.reconnect(reconnect))
    }

    /// Compact the transcript between runs; refused while a run is active,
    /// like [`AgentRuntime::update`]. Progress arrives as `CompactionStart`,
    /// `Compacted` or `CompactionFailed` events.
    pub fn compact(&self, focus: Option<String>) -> Result<(), PromptError> {
        if self.worker.is_none() {
            return Err(PromptError::Stopped);
        }
        if self.is_busy() {
            return Err(PromptError::Busy);
        }
        self.commands
            .send(WorkerCommand::Compact(focus))
            .map_err(|_| PromptError::Stopped)
    }

    /// Judge whether the autonomous goal is reached, between runs; refused
    /// while a run is active, like [`AgentRuntime::compact`]. The verdict
    /// arrives as a `GoalJudged` or `GoalJudgeFailed` event.
    pub fn judge(&self, goal: String) -> Result<(), PromptError> {
        if self.worker.is_none() {
            return Err(PromptError::Stopped);
        }
        if self.is_busy() {
            return Err(PromptError::Busy);
        }
        self.commands
            .send(WorkerCommand::Judge(goal))
            .map_err(|_| PromptError::Stopped)
    }

    /// Write a handoff brief between runs; refused while a run is active, like
    /// [`AgentRuntime::compact`]. The brief arrives as a `Handoff` event.
    pub fn handoff(&self) -> Result<(), PromptError> {
        if self.worker.is_none() {
            return Err(PromptError::Stopped);
        }
        if self.is_busy() {
            return Err(PromptError::Busy);
        }
        self.commands
            .send(WorkerCommand::Handoff)
            .map_err(|_| PromptError::Stopped)
    }

    /// Queue a message for the next turn boundary of the active run.
    pub fn steer(&self, message: UserMessage) {
        self.queues.steer(message);
    }

    /// Queue a message for when the active run would otherwise stop.
    pub fn follow_up(&self, message: UserMessage) {
        self.queues.follow_up(message);
    }

    /// Drop queued messages, returning `(steering, follow_up)`.
    pub fn clear_queue(&self) -> (Vec<UserMessage>, Vec<UserMessage>) {
        self.queues.clear()
    }

    /// Ask the active run to stop at its next check. No-op while idle.
    pub fn abort(&self) {
        if self.is_busy() {
            self.cancel.cancel();
        }
    }

    /// Ask the active run to pause gracefully at its next turn boundary — the
    /// current step finishes and the run can be resumed. No-op while idle.
    pub fn pause(&self) {
        if self.is_busy() {
            self.queues.pause();
        }
    }

    /// Withdraw a pause asked for that the run has not reached yet. Once the
    /// run has stopped at it, the pause stands and `resume` continues it.
    pub fn cancel_pause(&self) {
        self.queues.clear_pause();
    }

    /// Continue a paused run on the existing transcript. Fails with
    /// [`PromptError::Busy`] while a run is active, [`PromptError::Stopped`]
    /// once the worker is gone.
    pub fn resume(&self) -> Result<(), PromptError> {
        self.start(WorkerCommand::Resume)
    }

    /// Try again the request the last run failed on. Fails as
    /// [`Self::resume`] does.
    pub fn retry(&self) -> Result<(), PromptError> {
        self.start(WorkerCommand::Retry)
    }

    /// Hand the worker a command that starts a run.
    fn start(&self, command: WorkerCommand) -> Result<(), PromptError> {
        if self.worker.is_none() {
            return Err(PromptError::Stopped);
        }
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(PromptError::Busy);
        }
        self.cancel.reset();
        self.commands.send(command).map_err(|_| {
            self.busy.store(false, Ordering::Release);
            PromptError::Stopped
        })
    }

    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    #[must_use]
    pub fn queues(&self) -> &QueueHandle {
        &self.queues
    }

    /// The token `abort` sets; shared with prompters that block the run.
    #[must_use]
    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    /// Non-blocking: the next event, if any. Call from `tick()` until it
    /// returns `None`.
    #[must_use]
    pub fn try_recv(&self) -> Option<AgentEvent> {
        // Disconnected means the worker is gone; there is nothing more to
        // read either way.
        self.events.try_recv().ok()
    }

    /// Everything queued so far, without blocking.
    #[must_use]
    pub fn drain(&self) -> Vec<AgentEvent> {
        std::iter::from_fn(|| self.try_recv()).collect()
    }

    /// Stop the worker after the current run and get the agent back with its
    /// transcript. Returns `None` if the worker panicked.
    pub fn shutdown(mut self) -> Option<Agent> {
        self.cancel.cancel();
        let _ = self.commands.send(WorkerCommand::Shutdown);
        self.worker.take().and_then(|worker| worker.join().ok())
    }
}

impl Drop for AgentRuntime {
    fn drop(&mut self) {
        // Let the worker exit on its own; joining here could block the UI
        // thread behind a long tool call.
        self.cancel.cancel();
        let _ = self.commands.send(WorkerCommand::Shutdown);
    }
}

impl std::fmt::Debug for AgentRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentRuntime")
            .field("busy", &self.is_busy())
            .field("queues", &self.queues.lens())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::agent::test_support::*;
    use crate::agent::NoHooks;
    use crate::message::{AssistantMessage, StopReason};
    use crate::provider::{Provider, Request, StreamEvent};
    use crate::tool::ToolRegistry;

    fn wait_for_end(runtime: &AgentRuntime) -> Vec<AgentEvent> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut events = Vec::new();
        while Instant::now() < deadline {
            events.extend(runtime.drain());
            if events.iter().any(|e| matches!(e, AgentEvent::AgentEnd)) {
                return events;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("agent did not finish: {events:?}");
    }

    fn wait_until_idle(runtime: &AgentRuntime) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while runtime.is_busy() {
            assert!(Instant::now() < deadline, "runtime stayed busy");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn prompt_runs_on_the_worker_and_events_arrive_over_the_channel() {
        let provider = Arc::new(ScriptedProvider::new(vec![text_reply("hi there")]));
        let agent = Agent::new(
            provider,
            ToolRegistry::new(),
            model(),
            PathBuf::from("/tmp"),
        );
        let runtime = AgentRuntime::spawn(agent, Box::new(NoHooks));

        runtime.prompt(UserMessage::text("hello")).unwrap();
        let events = wait_for_end(&runtime);
        wait_until_idle(&runtime);

        assert!(
            events.contains(&AgentEvent::MessageUpdate(StreamEvent::TextDelta(
                "hi there".into()
            )))
        );
        let agent = runtime.shutdown().expect("worker returns the agent");
        assert_eq!(roles(agent.messages()), vec!["user", "assistant"]);
    }

    /// Blocks inside `stream` until the test releases it, so the runtime is
    /// observably busy.
    struct GatedProvider {
        gate: Mutex<Option<mpsc::Receiver<()>>>,
        cancelled: Arc<AtomicBool>,
        /// Set once `stream` is entered, so a test can steer only after the
        /// loop has passed its pre-call queue check.
        entered: Arc<AtomicBool>,
    }

    fn wait_until(flag: &AtomicBool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !flag.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "provider was never called");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    impl Provider for GatedProvider {
        fn name(&self) -> &str {
            "gated"
        }
        fn stream(
            &self,
            request: &Request<'_>,
            _on_event: &mut dyn FnMut(StreamEvent),
            cancel: &CancelToken,
        ) -> AssistantMessage {
            self.entered.store(true, Ordering::Release);
            if let Some(gate) = self.gate.lock().unwrap().take() {
                let _ = gate.recv();
            }
            if cancel.is_cancelled() {
                self.cancelled.store(true, Ordering::Release);
                return AssistantMessage::failed(
                    "gated",
                    &request.model.id,
                    StopReason::Aborted,
                    "aborted",
                );
            }
            text_reply("released")
        }
    }

    #[test]
    fn second_prompt_while_busy_is_rejected_and_abort_reaches_the_provider() {
        let (release, gate) = mpsc::channel::<()>();
        let cancelled = Arc::new(AtomicBool::new(false));
        let entered = Arc::new(AtomicBool::new(false));
        let provider = Arc::new(GatedProvider {
            gate: Mutex::new(Some(gate)),
            cancelled: cancelled.clone(),
            entered: entered.clone(),
        });
        let agent = Agent::new(
            provider,
            ToolRegistry::new(),
            model(),
            PathBuf::from("/tmp"),
        );
        let runtime = AgentRuntime::spawn(agent, Box::new(NoHooks));

        runtime.prompt(UserMessage::text("first")).unwrap();
        assert!(runtime.is_busy());
        assert_eq!(
            runtime.prompt(UserMessage::text("second")),
            Err(PromptError::Busy)
        );

        // Steering before the model call would be delivered at once; the
        // queue is only observable once the provider blocks.
        wait_until(&entered);
        runtime.steer(UserMessage::text("queued"));
        assert_eq!(runtime.queues().lens(), (1, 0));
        let (steering, _) = runtime.clear_queue();
        assert_eq!(steering.len(), 1);

        runtime.abort();
        release.send(()).unwrap();
        let events = wait_for_end(&runtime);
        wait_until_idle(&runtime);

        assert!(cancelled.load(Ordering::Acquire));
        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::MessageEnd(crate::Message::Assistant(a)) if a.stop_reason == StopReason::Aborted
        )));
        assert!(runtime.prompt(UserMessage::text("third")).is_ok());
        wait_for_end(&runtime);
    }

    #[test]
    fn abort_while_idle_does_not_poison_the_next_run() {
        let provider = Arc::new(ScriptedProvider::new(vec![text_reply("fine")]));
        let agent = Agent::new(
            provider,
            ToolRegistry::new(),
            model(),
            PathBuf::from("/tmp"),
        );
        let runtime = AgentRuntime::spawn(agent, Box::new(NoHooks));

        runtime.abort();
        runtime.prompt(UserMessage::text("go")).unwrap();
        let events = wait_for_end(&runtime);

        assert!(events.iter().any(|e| matches!(
            e,
            AgentEvent::MessageEnd(crate::Message::Assistant(a)) if a.stop_reason == StopReason::Stop
        )));
    }
    /// Holds its first call until released, answers it with a call of an
    /// unknown tool so the run takes another step, and records the model and
    /// reasoning level each call ran on.
    struct TwoStepProvider {
        gate: Mutex<Option<mpsc::Receiver<()>>>,
        entered: Arc<AtomicBool>,
        seen: Arc<Mutex<Vec<(String, crate::provider::ThinkingLevel)>>>,
    }

    impl Provider for TwoStepProvider {
        fn name(&self) -> &str {
            "two-step"
        }
        fn stream(
            &self,
            request: &Request<'_>,
            _on_event: &mut dyn FnMut(StreamEvent),
            _cancel: &CancelToken,
        ) -> AssistantMessage {
            self.seen
                .lock()
                .unwrap()
                .push((request.model.id.clone(), request.thinking));
            self.entered.store(true, Ordering::Release);
            if let Some(gate) = self.gate.lock().unwrap().take() {
                let _ = gate.recv();
                return tool_reply(
                    vec![("c1", "missing", serde_json::json!({}))],
                    StopReason::ToolUse,
                );
            }
            text_reply("done")
        }
    }

    #[test]
    fn set_model_applies_from_the_next_step_of_a_run_and_between_runs() {
        let (release, gate) = mpsc::channel::<()>();
        let entered = Arc::new(AtomicBool::new(false));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let provider = Arc::new(TwoStepProvider {
            gate: Mutex::new(Some(gate)),
            entered: Arc::clone(&entered),
            seen: Arc::clone(&seen),
        });
        let agent = Agent::new(
            provider,
            ToolRegistry::new(),
            model(),
            PathBuf::from("/tmp"),
        );
        let runtime = AgentRuntime::spawn(agent, Box::new(NoHooks));
        let other = ModelSpec {
            id: "other".into(),
            thinking: crate::provider::ThinkingLevel::High,
            ..model()
        };

        // During the run: the step in flight keeps its model, the next one
        // runs on the new model and level.
        runtime.prompt(UserMessage::text("first")).unwrap();
        wait_until(&entered);
        runtime.set_model(other.clone()).unwrap();
        release.send(()).unwrap();
        let events = wait_for_end(&runtime);
        wait_until_idle(&runtime);
        // The panel is told when the switch took over, once.
        let adopted: Vec<&AgentEvent> = events
            .iter()
            .filter(|e| matches!(e, AgentEvent::ModelAdopted { .. }))
            .collect();
        assert_eq!(
            adopted,
            vec![&AgentEvent::ModelAdopted {
                model: other.clone()
            }]
        );
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                ("test".to_string(), crate::provider::ThinkingLevel::Off),
                ("other".to_string(), crate::provider::ThinkingLevel::High),
            ]
        );

        // Between runs it applies at once, and a switch the run did not reach
        // does not override a later one.
        let third = ModelSpec {
            id: "third".into(),
            ..model()
        };
        runtime.queues().set_next_model(other.clone());
        runtime.set_model(third.clone()).unwrap();
        runtime
            .update(|agent| agent.set_system_prompt("terse"))
            .unwrap();
        let agent = runtime.shutdown().expect("worker returns the agent");
        assert_eq!(agent.model(), &third);
        assert_eq!(agent.system_prompt(), "terse");
    }
    #[test]
    fn a_manual_compaction_reports_through_the_events() {
        let provider = Arc::new(ScriptedProvider::new(vec![text_reply("hi")]));
        let agent = Agent::new(
            provider,
            ToolRegistry::new(),
            model(),
            PathBuf::from("/tmp"),
        );
        let runtime = AgentRuntime::spawn(agent, Box::new(NoHooks));
        runtime.compact(Some("the tests".into())).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let failed = loop {
            let events = runtime.drain();
            if let Some(AgentEvent::CompactionFailed { error, .. }) = events
                .into_iter()
                .find(|e| matches!(e, AgentEvent::CompactionFailed { .. }))
            {
                break error;
            }
            assert!(Instant::now() < deadline, "no compaction event");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(failed.contains("too few messages"), "{failed}");
    }
}
