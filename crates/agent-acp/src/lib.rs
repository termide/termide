//! An external agent over the Agent Client Protocol as a [`Backend`] of the
//! panel.
//!
//! termide is the ACP *client*: it starts the agent process, speaks
//! newline-delimited JSON-RPC 2.0 on its stdin/stdout and translates
//! `session/update` notifications into the same [`AgentEvent`]s the built-in
//! loop emits, so the panel renders both alike. The agent's own requests
//! are answered here: `session/request_permission` goes to the user through
//! the shared permission channel, `fs/read_text_file` and
//! `fs/write_text_file` are served from the working directory through the
//! same checks as the `read` and `write` tools, terminals are not offered.
//!
//! Starting an agent (`npx …` adapters take seconds) happens on a thread; a
//! prompt sent before the session exists waits in the queue and goes out as
//! soon as it does.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use termide_agent_core::{chars_for_tokens, handoff, recap};
use termide_agent_core::{
    companion_tools, parse_verdict, GoalPrompt, HandoffPrompt, IntentLog, ModelSpec, Provider,
    ReviewerSetup, SessionView, Spender, ThinkingLevel,
};
use termide_agent_core::{
    expand_env, now_millis, AcpConfig, AcpFlavor, Agent, AgentCommand, AgentEvent,
    AssistantContent, AssistantMessage, Backend, BackendModel, BackendOption, BackendSetup,
    BackgroundCall, CancelToken, Capabilities, ChoiceOutcome, DecidedBy, Decision,
    ExternalSessionRef, Failure, FailureKind, ForkSource, Hooks, HostTools, Message, Mode,
    ModeHandle, PermissionHooks, PermissionNote, PlanPrompt, PromptError, StopReason, StreamEvent,
    ToolCall, ToolContext, ToolDecision, ToolRegistry, ToolResultMessage, Usage, UserMessage,
    ACP_PROVIDER, MODEL_OPTION, RECAP_LIMIT,
};
use termide_agent_core::{CommandDir, CompactionCall, CompactionReason, SHELL_TOOL};
use termide_agent_mcp::{McpServer, SERVER_NAME};

mod calls;
mod choices;
mod compaction;
mod provider;
mod rpc;
mod serve;
mod session;
mod side;
mod steer;
mod turns;
mod updates;
mod windows;
pub use provider::{match_model, AcpProvider};
pub use windows::remember_windows_in;

use calls::*;
use compaction::*;
use rpc::*;
use serve::*;
use session::*;
use side::*;
use turns::*;
use updates::*;

/// The protocol version requested.
pub const PROTOCOL_VERSION: u64 = 1;

/// Where the connection stands.
enum Conn {
    Starting,
    Ready { session_id: String },
    Failed(String),
}

struct Shared {
    writer: SharedWriter,
    pending: Pending,
    next_id: AtomicU64,
    events: Sender<AgentEvent>,
    conn: Mutex<Conn>,
    /// Messages waiting for the session or for the current turn to end.
    queue: Mutex<Vec<UserMessage>>,
    busy: AtomicBool,
    cancel: CancelToken,
    /// The same permission logic the built-in agent runs: read-only commands
    /// and matching rules pass without a prompt, and grants (session or
    /// always) are remembered here so a request is asked only once.
    hooks: Mutex<PermissionHooks>,
    cwd: PathBuf,
    name: String,
    /// The assistant message being streamed, if any: text and thought count.
    open_message: Mutex<Option<String>>,
    /// The reasoning streamed into that message, kept with it in the log as
    /// the built-in loop keeps its own.
    open_thought: Mutex<String>,
    child: Mutex<Option<Child>>,
    /// What the agent's process prints on stderr, when termide started it.
    stderr: Option<Arc<StderrTail>>,
    /// Models the agent advertised at `session/new`, for the picker; empty when
    /// it advertises none.
    models: Mutex<Vec<BackendModel>>,
    /// The agent's current model id, from `session/new` and kept up to date by
    /// `current_model_update` notifications and `select_model`.
    current_model: Mutex<Option<String>>,
    /// The id of the session config option that picks the model, when the
    /// agent offers its models that way (`configOptions`) rather than as
    /// `models`; a switch then goes through `session/set_config_option`.
    model_option: Mutex<Option<String>>,
    /// The session's config options of the `select` type, the model's among
    /// them, as the agent last stated them all: in the session's result, in a
    /// `session/set_config_option` reply or a `config_option_update`.
    options: Mutex<Vec<BackendOption>>,
    /// The model and option changes asked for, sent one at a time.
    choices: Mutex<choices::Choices>,
    /// The commands the agent offers, as it last listed them.
    commands: Mutex<Vec<AgentCommand>>,
    /// Which adapter this is.
    flavor: AcpFlavor,
    /// termide's system prompt, for an adapter that takes it.
    system_prompt: String,
    /// termide's tools, until the handshake serves them.
    host_tools: Mutex<Option<HostTools>>,
    /// The panel's session log, for the calls' [`SessionView`].
    session_log: Option<String>,
    /// The server of termide's tools, alive as long as the agent.
    mcp_server: Mutex<Option<McpServer>>,
    /// Calls of termide's tools the agent closed while the server still ran
    /// them (see [`Backend::background_calls`]), as their blocks have them.
    background: Mutex<Vec<ToolCall>>,
    /// Whether termide's MCP servers have all answered, which Codex and
    /// Gemini CLI wait on (for [`MCP_SETTLE`] at most) to open their session.
    mcp_settled: Mutex<bool>,
    mcp_settled_changed: Condvar,
    /// Calls announced without their arguments yet, by id.
    announced: Mutex<HashMap<String, Value>>,
    /// The running calls of termide's own tools, by id, with the tool's name
    /// and arguments: the agent may still ask for their permission, which
    /// termide judges on its server, their end may not name the tool again,
    /// and the details the server kept for the UI are found by them. The
    /// server knows each call it runs by its id here.
    host_calls: Arc<Mutex<HashMap<String, (String, Value)>>>,
    /// How each of the agent's own calls asked about was decided, by id,
    /// until its result is logged with it.
    decided: Mutex<HashMap<String, PermissionNote>>,
    /// The files the user let the agent read or edit when it asked this
    /// turn, by [`grant_key`], each with whether it may be written: its
    /// `fs/` request for one of them is not asked about again — a write
    /// only where an edit was let through, a read where either was.
    granted_files: Mutex<BTreeMap<PathBuf, bool>>,
    /// The calls on their way into the session log.
    calls: Mutex<CallLog>,
    /// The context's fill and size, `(used, size)`, as `usage_update` last
    /// reported them.
    context: Mutex<Option<(u64, u64)>>,
    /// The window the user limited the agent to, 0 for none: a reported
    /// size above it is taken as it.
    context_limit: AtomicU64,
    /// The panel's live permission mode.
    mode: ModeHandle,
    /// Held while the agent is told the mode: Codex takes it in two
    /// requests, and two switches told at once could leave it with one
    /// request of each — full access in plan mode.
    applying_mode: Mutex<()>,
    /// Plan mode's texts, which Claude Code is told as notes.
    plan: PlanPrompt,
    /// What Claude Code was last told of plan mode, a [`ToldPlan`]. Its
    /// system prompt, fixed for the session, never holds the instructions:
    /// they and `leave` reach it as notes before a turn.
    told_plan: AtomicU8,
    /// Whether the session log records plan mode: a resumed session of the
    /// agent's may hold instructions it was not told are off.
    plan_seen: bool,
    /// termide's tools Claude Code was last told it has — those its session
    /// started with, then those a note named — and those served now, which
    /// change as the session switches tools or MCP servers come and go; a
    /// difference reaches it as a note before the next turn.
    told_tools: Mutex<Option<BTreeSet<String>>>,
    served_tools: Mutex<BTreeSet<String>>,
    /// The agent's own session to resume, when the log names one.
    resume: Option<ExternalSessionRef>,
    /// For a fork's copy, the source's session to branch off; taken by the
    /// handshake, which drops it once the session is open.
    fork: Mutex<Option<ForkSource>>,
    /// What the reviewer judges the agent's requests against: the user's
    /// messages and the agent's calls, as the built-in loop records them.
    intent: IntentLog,
    /// The agent's own subscription for the reviewer that runs on "the
    /// session's model", when the agent was started from a command.
    session_provider: OnceLock<Arc<dyn Provider>>,
    /// The conversation so far, until the handshake knows whether the
    /// agent resumed it or is to be told a recap of it.
    history: Mutex<Vec<Message>>,
    /// The conversation a new session of the agent is still to be told,
    /// before its first request: as a record cut down to half its window
    /// ([`handoff`]) when that is known, else as a recap of the decisions
    /// ([`recap`]). Made when the request goes, once the model is settled.
    untold: Mutex<Option<Vec<Message>>>,
    /// A new session not yet put in the log, reported with its first
    /// request: Claude Code keeps a session only once it is sent one, so a
    /// session recorded before that cannot be resumed, and the conversation
    /// would go on in yet another, told it again.
    unrecorded: Mutex<Option<String>>,
    /// Where the windows agents report are remembered, see [`windows`].
    windows: OnceLock<PathBuf>,
    /// Set while `session/load` replays the conversation, which the panel
    /// already shows and the log already holds.
    replaying: AtomicBool,
    /// Whether the agent takes a message into the turn it is running
    /// (`_session/steering`, which its `initialize` result announces under
    /// `_meta.steering.supported`), as the built-in loop does at a step.
    steering: AtomicBool,
    /// Set while a `session/prompt` is out: the window in which a message
    /// can steer the turn.
    turn_running: AtomicBool,
    /// Messages the running turn took, waiting to be logged until the calls
    /// it has open are answered, so the log never puts a message between a
    /// call and its result.
    steered: Mutex<Vec<UserMessage>>,
    /// The `_session/steering` requests out, by id, with their message: the
    /// reply is taken in the reader, in order with the updates, so the
    /// message is logged before the text that answers it.
    steering_out: Mutex<HashMap<u64, UserMessage>>,
    /// A connection for side requests alone ([`AcpProvider`]): the
    /// handshake opens no session, each request opens its own.
    service: bool,
    /// Whether the agent forks a session (`session/fork`) and closes one
    /// (`session/close`), which a side request (the `/goal` judge, the
    /// `/handoff` brief) is sent in, so the conversation is left as it was.
    can_fork: AtomicBool,
    can_close: AtomicBool,
    /// Whether the agent takes image blocks in a prompt
    /// (`promptCapabilities.image`); without it attached images are left out.
    takes_images: AtomicBool,
    /// The side request in flight: the session it runs in and the answer
    /// so far, which reaches neither the panel nor the log.
    side: Mutex<HashMap<String, String>>,
    goal: GoalPrompt,
    handoff: HandoffPrompt,
    /// The blocks of the last turn sent, kept while it failed, for a retry
    /// to send them again.
    last_prompt: Mutex<Option<Vec<Value>>>,
    /// Whether the turn running (or the last one) called a tool: a failed
    /// turn that did is not sent again as it was, it is asked to go on.
    turn_acted: AtomicBool,
    /// A retry waits for the session like a message; its blocks are made
    /// when it goes, once a new agent's handshake has settled the recap.
    retry_pending: AtomicBool,
    /// When the account's limit resets (Unix seconds), as Claude Code last
    /// reported it rejected.
    limit_reset: Mutex<Option<u64>>,
    /// Set while the agent works with no turn of ours out: Claude Code goes
    /// on by itself when a task it moved to the background finishes. The
    /// panel sees it as a run (busy, its clock ticking) until the agent falls
    /// quiet, the user stops it or a message of theirs starts a turn.
    unsolicited: AtomicBool,
    /// When the agent last streamed something, and whether it was answer
    /// text: after the answer it is done sooner than after a call, which
    /// the model may take a while to follow up.
    last_update: Mutex<Instant>,
    last_was_text: AtomicBool,
    /// How long the agent must stay quiet to end a run of its own, after
    /// answer text and after anything else (milliseconds).
    quiet_after_text_ms: AtomicU64,
    quiet_ms: AtomicU64,
    /// The compaction of its context the agent reported started
    /// (`compaction_update`), until it reports how it ended.
    compaction: Mutex<Option<OpenCompaction>>,
    /// The id of the compaction that ended last: the agent may repeat its
    /// end, which must not reach the panel twice.
    compaction_ended: Mutex<Option<String>>,
}

pub struct AcpRuntime {
    shared: Arc<Shared>,
    events: Receiver<AgentEvent>,
}

/// How [`AcpRuntime::connect`] speaks to the agent.
struct ConnectOptions {
    /// How long the handshake waits for each answer, in seconds.
    timeout_secs: u64,
    flavor: AcpFlavor,
    /// A service for side requests only: the handshake opens no session.
    service: bool,
    /// The agent process's stderr, when there is one.
    stderr: Option<Arc<StderrTail>>,
}

impl AcpRuntime {
    /// Start the agent named `name` as `config` says. Returns at once; the
    /// handshake runs on a thread and its failure reaches the panel as a
    /// failed assistant message when the first prompt goes out.
    pub fn start(name: &str, config: &AcpConfig, setup: BackendSetup) -> Result<Self, String> {
        Self::launch(name, config, setup, false)
    }

    /// Whether the handshake is still under way: neither a session nor a
    /// failure yet. The agent's models are known once it is over.
    #[must_use]
    pub fn is_starting(&self) -> bool {
        matches!(
            *self
                .shared
                .conn
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            Conn::Starting
        )
    }

    /// Start the agent named `name` as a service for side requests only
    /// ([`AcpProvider`]): the handshake opens no session of its own.
    fn start_service(name: &str, config: &AcpConfig, setup: BackendSetup) -> Result<Self, String> {
        Self::launch(name, config, setup, true)
    }

    fn launch(
        name: &str,
        config: &AcpConfig,
        setup: BackendSetup,
        service: bool,
    ) -> Result<Self, String> {
        let mut child = agent_command(config, &setup.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot start {}: {error}", config.command))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let stderr = child.stderr.take().map(|stderr| {
            let tail = Arc::new(StderrTail::default());
            tail.follow(name.to_string(), stderr);
            tail
        });
        let cwd = setup.cwd.clone();
        let runtime = Self::connect(
            name,
            stdout,
            stdin,
            setup,
            ConnectOptions {
                timeout_secs: config.timeout_secs,
                flavor: config.flavor,
                service,
                stderr,
            },
        );
        runtime
            .shared
            .context_limit
            .store(config.context_limit.unwrap_or(0), Ordering::Release);
        // The reviewer on "the session's model" asks the agent's own
        // subscription, in a process of its own.
        if !service {
            let _ = runtime.shared.session_provider.set(Arc::new(CurrentModel {
                inner: AcpProvider::new(name, config.clone(), cwd),
                shared: Arc::downgrade(&runtime.shared),
            }));
        }
        *runtime
            .shared
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(child);
        Ok(runtime)
    }

    /// Speak over any pair of streams (tests, other transports).
    pub fn from_streams(
        name: &str,
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        setup: BackendSetup,
        timeout_secs: u64,
        flavor: AcpFlavor,
    ) -> Self {
        Self::connect(
            name,
            reader,
            writer,
            setup,
            ConnectOptions {
                timeout_secs,
                flavor,
                service: false,
                stderr: None,
            },
        )
    }

    /// [`Self::from_streams`], as `options` say.
    fn connect(
        name: &str,
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        setup: BackendSetup,
        options: ConnectOptions,
    ) -> Self {
        let ConnectOptions {
            timeout_secs,
            flavor,
            service,
            stderr,
        } = options;
        let (events_tx, events) = mpsc::channel();
        let shared = Arc::new(Shared {
            writer: Arc::new(Mutex::new(Some(Box::new(writer)))),
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(1),
            events: events_tx,
            conn: Mutex::new(Conn::Starting),
            queue: Mutex::new(Vec::new()),
            busy: AtomicBool::new(false),
            cancel: setup.cancel.clone(),
            hooks: Mutex::new({
                let mut hooks = PermissionHooks::new(setup.rules, Box::new(setup.prompter))
                    .with_mode_handle(setup.mode.clone())
                    .with_classifier(Box::new(setup.reviewer.classifier(setup.cancel.clone())));
                if let Some(persist) = setup.persist {
                    hooks = hooks.with_persist(persist);
                }
                hooks
            }),
            cwd: setup.cwd,
            name: name.to_string(),
            open_message: Mutex::new(None),
            open_thought: Mutex::new(String::new()),
            child: Mutex::new(None),
            stderr,
            models: Mutex::new(Vec::new()),
            current_model: Mutex::new(None),
            model_option: Mutex::new(None),
            options: Mutex::new(Vec::new()),
            choices: Mutex::default(),
            commands: Mutex::new(Vec::new()),
            flavor,
            system_prompt: setup.system_prompt,
            session_log: setup
                .host_tools
                .as_ref()
                .and_then(|host| host.session_id.clone()),
            // Codex and Gemini CLI keep their own tools: of termide's they
            // are served those they have no counterpart of (the project's
            // memory and skills, the panel's cards), and those of its MCP
            // servers, which the panel hands over as they connect.
            host_tools: Mutex::new(setup.host_tools.map(|host| {
                if matches!(flavor, AcpFlavor::Codex | AcpFlavor::GeminiCli) {
                    HostTools {
                        tools: companion_tools(&host.tools, &host.skills),
                        ..host
                    }
                } else {
                    host
                }
            })),
            mcp_server: Mutex::new(None),
            background: Mutex::new(Vec::new()),
            mcp_settled: Mutex::new(false),
            mcp_settled_changed: Condvar::new(),
            announced: Mutex::new(HashMap::new()),
            host_calls: Arc::default(),
            decided: Mutex::new(HashMap::new()),
            granted_files: Mutex::new(BTreeMap::new()),
            calls: Mutex::new(CallLog::default()),
            context: Mutex::new(None),
            context_limit: AtomicU64::new(0),
            told_plan: AtomicU8::new(ToldPlan::Never as u8),
            plan_seen: setup.plan_seen,
            told_tools: Mutex::new(None),
            served_tools: Mutex::new(BTreeSet::new()),
            mode: setup.mode,
            applying_mode: Mutex::new(()),
            plan: setup.plan,
            resume: setup.resume,
            fork: Mutex::new(setup.fork),
            intent: {
                let intent = IntentLog::new();
                for message in &setup.history {
                    match message {
                        Message::User(user) => intent.record_user(user),
                        Message::Assistant(assistant) => intent.push_calls(assistant.tool_calls()),
                        Message::ToolResult(_) => {}
                    }
                }
                intent
            },
            session_provider: OnceLock::new(),
            history: Mutex::new(setup.history),
            untold: Mutex::new(None),
            unrecorded: Mutex::new(None),
            windows: windows::windows_file().map_or_else(OnceLock::new, OnceLock::from),
            replaying: AtomicBool::new(false),
            steering: AtomicBool::new(false),
            turn_running: AtomicBool::new(false),
            steered: Mutex::new(Vec::new()),
            steering_out: Mutex::new(HashMap::new()),
            service,
            can_fork: AtomicBool::new(false),
            can_close: AtomicBool::new(false),
            takes_images: AtomicBool::new(false),
            side: Mutex::new(HashMap::new()),
            goal: setup.goal,
            handoff: setup.handoff,
            last_prompt: Mutex::new(None),
            turn_acted: AtomicBool::new(false),
            retry_pending: AtomicBool::new(false),
            limit_reset: Mutex::new(None),
            unsolicited: AtomicBool::new(false),
            last_update: Mutex::new(Instant::now()),
            last_was_text: AtomicBool::new(false),
            compaction: Mutex::new(None),
            compaction_ended: Mutex::new(None),
            quiet_after_text_ms: AtomicU64::new(UNSOLICITED_QUIET_AFTER_TEXT.as_millis() as u64),
            quiet_ms: AtomicU64::new(UNSOLICITED_QUIET.as_millis() as u64),
        });
        let for_reader = Arc::clone(&shared);
        std::thread::spawn(move || for_reader.read_loop(reader));
        let for_handshake = Arc::clone(&shared);
        std::thread::spawn(move || for_handshake.handshake(Duration::from_secs(timeout_secs)));
        Self { shared, events }
    }
}

impl Backend for AcpRuntime {
    fn prompt(&self, message: UserMessage) -> Result<(), PromptError> {
        if matches!(
            *self
                .shared
                .conn
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            Conn::Failed(_)
        ) {
            return Err(PromptError::Stopped);
        }
        {
            // The turn is claimed and its message queued under the queue's
            // lock, which `kick` decides under: a kick from the handshake
            // finishing in between would otherwise find a claimed turn with
            // nothing to run and end it, stranding the message.
            let mut queue = self
                .shared
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if self
                .shared
                .busy
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Err(PromptError::Busy);
            }
            self.shared.cancel.reset();
            let _ = self.shared.events.send(AgentEvent::AgentStart);
            queue.insert(0, message);
        }
        self.shared.kick();
        Ok(())
    }

    /// The failed turn goes again (see [`Shared::retry_blocks`]); a dead
    /// agent cannot take it — the panel starts a new one first.
    fn retry(&self) -> Result<(), PromptError> {
        if matches!(
            *self
                .shared
                .conn
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            Conn::Failed(_)
        ) {
            return Err(PromptError::Stopped);
        }
        {
            // Claimed under the queue's lock, as in `prompt`.
            let _queue = self
                .shared
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if self
                .shared
                .busy
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Err(PromptError::Busy);
            }
            self.shared.retry_pending.store(true, Ordering::Release);
            self.shared.cancel.reset();
            let _ = self.shared.events.send(AgentEvent::AgentStart);
        }
        self.shared.kick();
        Ok(())
    }

    /// The message waits in the queue, shown as queued; an agent that takes
    /// a message into its running turn is handed it at once, else it goes
    /// as the next turn.
    fn steer(&self, message: UserMessage) {
        self.shared
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(message.clone());
        self.shared.report_queue();
        // The agent working by itself takes no steering: its run ends and
        // the message goes as a turn.
        if self.shared.unsolicited.load(Ordering::Acquire) {
            self.shared.finish_unsolicited(StopReason::Stop, None);
            return;
        }
        // Held while the agent compacts, see [`Shared::compacting`].
        if self.shared.steering.load(Ordering::Acquire)
            && self.shared.turn_running.load(Ordering::Acquire)
            && !self.shared.compacting()
        {
            self.shared.steer_now(message);
        }
    }

    fn take_queued(&self) -> Vec<UserMessage> {
        let failed = self.shared.failed();
        let mut queue = self
            .shared
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // While the session is starting, the first message is the run's own
        // prompt, not one waiting; it stays. Once the agent is gone nothing
        // will take it: it goes back with the rest.
        let keep =
            usize::from(!self.shared.busy.load(Ordering::Acquire) && !queue.is_empty() && !failed);
        let keep = keep.min(queue.len());
        let taken = queue.split_off(keep);
        drop(queue);
        let lens = self.queue_lens();
        let _ = self.shared.events.send(AgentEvent::QueueUpdate {
            steering: lens.0,
            follow_up: lens.1,
        });
        taken
    }

    /// While a turn runs, its own message is not in the queue; while the
    /// session is starting, the first message is (see [`Shared::waiting`]).
    fn queue_lens(&self) -> (usize, usize) {
        (self.shared.waiting(), 0)
    }

    fn has_stopped(&self) -> bool {
        self.shared.failed()
    }

    fn handed_over(&self) -> usize {
        self.shared.in_flight()
    }

    fn abort(&self) {
        if !self.is_busy() {
            return;
        }
        self.shared.cancel.cancel();
        if let Conn::Ready { session_id } = &*self
            .shared
            .conn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            let _ = self
                .shared
                .notify("session/cancel", json!({ "sessionId": session_id }));
        }
        // A call the agent moved to the background is no longer its turn's,
        // so its cancel leaves it running: the stop takes it down here.
        if let Some(server) = &*self
            .shared
            .mcp_server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            server.cancel_running();
        }
        // No turn of ours answers the cancel: the agent's own run ends here.
        self.shared
            .finish_unsolicited(StopReason::Aborted, Some("aborted".to_string()));
    }

    fn is_busy(&self) -> bool {
        self.shared.busy.load(Ordering::Acquire)
    }

    fn background_calls(&self) -> Vec<BackgroundCall> {
        self.shared.background_calls()
    }

    fn stop_background_call(&self, id: &str) -> bool {
        let Some(call) = self
            .shared
            .background
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|call| call.id == id)
            .cloned()
        else {
            return false;
        };
        let server = self
            .shared
            .mcp_server
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(server) = server.as_ref() else {
            return false;
        };
        let running = server.running_calls();
        running_one(&call, &running).is_some_and(|at| server.cancel_call(&running[at].id))
    }

    fn drain(&self) -> Vec<AgentEvent> {
        std::iter::from_fn(|| self.events.try_recv().ok()).collect()
    }

    fn update(&self, _update: Box<dyn FnOnce(&mut Agent) + Send>) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }

    fn compact(&self, _focus: Option<String>) -> Result<(), PromptError> {
        Err(PromptError::Unsupported)
    }

    /// The judge's instructions and request go to the agent as one side
    /// request; its answer is read as the built-in judge's is.
    fn judge(&self, goal: String) -> Result<(), PromptError> {
        self.shared.side_ready()?;
        let shared = Arc::clone(&self.shared);
        std::thread::spawn(move || {
            let text = format!(
                "{}\n\n{}",
                shared.goal.system_prompt(&goal),
                shared.goal.request
            );
            let (answer, usage) = shared.side_query(&text);
            shared.report_spent(Spender::GoalJudge, usage);
            let event = match answer {
                Ok(reply) if !reply.trim().is_empty() => match parse_verdict(&reply) {
                    Ok(verdict) => AgentEvent::GoalJudged {
                        outcome: verdict.outcome,
                        reason: verdict.reason,
                        reply,
                    },
                    Err(error) => AgentEvent::GoalJudgeFailed { error, reply },
                },
                Ok(_) => AgentEvent::GoalJudgeFailed {
                    error: "the judge call did not complete".to_string(),
                    reply: String::new(),
                },
                Err(error) => AgentEvent::GoalJudgeFailed {
                    error,
                    reply: String::new(),
                },
            };
            let _ = shared.events.send(event);
        });
        Ok(())
    }

    /// The brief's instructions and request go to the agent as one side
    /// request; its answer is the brief.
    fn handoff(&self) -> Result<(), PromptError> {
        self.shared.side_ready()?;
        let shared = Arc::clone(&self.shared);
        std::thread::spawn(move || {
            let text = format!(
                "{}\n\n{}",
                shared.handoff.instructions, shared.handoff.request
            );
            let (answer, usage) = shared.side_query(&text);
            shared.report_spent(Spender::Handoff, usage);
            let brief = match answer {
                Ok(reply) if !reply.trim().is_empty() => Ok(reply.trim().to_string()),
                Ok(_) => Err("the handoff call did not produce a brief".to_string()),
                Err(error) => Err(error),
            };
            let _ = shared.events.send(AgentEvent::Handoff { brief });
        });
        Ok(())
    }

    fn available_models(&self) -> Vec<BackendModel> {
        self.shared
            .models
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn current_model(&self) -> Option<String> {
        self.shared
            .current_model
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn is_starting(&self) -> bool {
        matches!(
            *self
                .shared
                .conn
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
            Conn::Starting
        )
    }

    fn context_usage(&self) -> Option<(u64, u64)> {
        *self
            .shared
            .context
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// - `follows_mode`: Claude Code's calls of termide's tools, and its
    ///   permission requests, are judged here; Codex's and Gemini CLI's modes
    ///   are mapped from the panel's. Another agent answers to its own
    ///   configuration.
    /// - `runs_host_tools`: Claude Code, while termide's tools are still to
    ///   be served or the server of them runs: a server that failed to start
    ///   leaves it on its own tools.
    /// - `takes_system_prompt`: Claude Code, which is handed termide's prompt
    ///   for its own when its session starts.
    /// - `takes_mcp_tools`: Codex and Gemini CLI, on the same terms as
    ///   `runs_host_tools`, and only when they take an MCP server over HTTP.
    /// - `can_pause`: never, as the agent runs its own loop.
    ///
    /// Whether the server is up changes as it starts or fails, so it is
    /// looked up on every call.
    fn capabilities(&self) -> Capabilities {
        let shared = &self.shared;
        let flavor = shared.flavor;
        let claude = flavor == AcpFlavor::ClaudeCode;
        let mcp = matches!(flavor, AcpFlavor::Codex | AcpFlavor::GeminiCli);
        let serving = (claude || mcp) && shared.serving();
        Capabilities {
            follows_mode: flavor != AcpFlavor::Generic,
            runs_host_tools: claude && serving,
            takes_system_prompt: claude && !shared.system_prompt.is_empty(),
            takes_mcp_tools: mcp && serving,
            can_pause: false,
        }
    }

    fn host_tools_settled(&self) {
        *self
            .shared
            .mcp_settled
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        self.shared.mcp_settled_changed.notify_all();
    }

    /// The set the server will start with, else the running server's. The
    /// locks are taken in the order `session/new` takes them, which holds the
    /// first while it starts the server, so no change falls between the two.
    fn update_host_tools(&self, tools: ToolRegistry) -> Result<(), PromptError> {
        let shared = &self.shared;
        *shared
            .served_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = tool_names(&tools);
        let mut pending = shared
            .host_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(host) = pending.as_mut() {
            host.tools = tools;
            return Ok(());
        }
        match &*shared
            .mcp_server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            Some(server) => {
                server.set_tools(tools);
                Ok(())
            }
            None => Err(PromptError::Unsupported),
        }
    }

    fn set_mode(&self, mode: Mode) {
        // The hooks read the shared handle; Codex and Gemini CLI are told, off
        // the UI thread, the mode the handle holds once their turn comes.
        self.shared.mode.set(mode);
        if matches!(self.shared.flavor, AcpFlavor::Codex | AcpFlavor::GeminiCli) {
            let shared = Arc::clone(&self.shared);
            std::thread::spawn(move || shared.apply_mode());
        }
    }

    /// Taken during a turn too: ACP lets a session's configuration change
    /// at any time, and the agent applies it as soon as it can. Waits its
    /// turn behind the changes asked for before.
    fn select_model(&self, model_id: String) -> Result<(), String> {
        self.shared
            .pick_and_wait(MODEL_OPTION.to_string(), model_id)
    }

    /// Off the UI thread: each answer can take the agent seconds, and the
    /// panels of a project reopened at startup all ask on entering it.
    fn apply_choices(&self, choices: Vec<(String, String)>) {
        self.shared.restore_choices(choices);
    }

    /// Off the UI thread too: the panel takes the outcome from
    /// [`Backend::choice_outcomes`].
    fn choose(&self, id: String, value: String) -> Option<Result<(), String>> {
        self.shared.pick(id, value, None);
        None
    }

    fn choice_outcomes(&self) -> Vec<ChoiceOutcome> {
        self.shared.take_choice_outcomes()
    }

    fn config_options(&self) -> Vec<BackendOption> {
        let model = self
            .shared
            .model_option
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.shared
            .options
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|option| Some(&option.id) != model.as_ref())
            .cloned()
            .collect()
    }

    fn set_option(&self, id: String, value: String) -> Result<(), String> {
        self.shared.pick_and_wait(id, value)
    }

    fn awaits_recap(&self) -> bool {
        self.shared
            .untold
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    fn agent_commands(&self) -> Vec<AgentCommand> {
        self.shared
            .commands
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn into_agent(self: Box<Self>) -> Option<Agent> {
        None
    }
}

/// The agent's process, in `cwd` with its environment, in a session of its
/// own with no controlling terminal.
///
/// Left on termide's terminal, the agent or anything it runs could open
/// `/dev/tty`: a read takes keys and halves of escape sequences from
/// termide, and a mode change takes the terminal out of raw mode.
fn agent_command(config: &AcpConfig, cwd: &Path) -> Command {
    let mut command = Command::new(&config.command);
    command.args(&config.args).current_dir(cwd);
    for (key, value) in &config.env {
        command.env(key, expand_env(value, |var| std::env::var(var).ok()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and touches no Rust state.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    command
}

impl Drop for AcpRuntime {
    fn drop(&mut self) {
        self.shared.cancel.cancel();
        // Closing stdin tells a well-behaved agent to exit; a moment later
        // its session's group goes, what the agent started with it. The
        // agent leads that group (`setsid` in `agent_command`).
        self.shared
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(child) = self
            .shared
            .child
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            termide_agent_mcp::process::retire(child, termide_agent_mcp::process::GRACE);
        }
    }
}

/// The names of `tools`.
fn tool_names(tools: &ToolRegistry) -> BTreeSet<String> {
    tools.names().into_iter().map(str::to_string).collect()
}

#[cfg(test)]
mod tests;
