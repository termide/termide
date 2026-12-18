//! The coding agent panel: a transcript above a multi-line input, tool calls
//! collapsed to one line each, permission prompts routed through termide's
//! selection modal.
//!
//! The panel owns an [`AgentRuntime`] and mirrors its events into a
//! [`Transcript`] from `tick()`, so it never blocks the UI thread. Every
//! transcript change also goes to the JSONL [`Session`] when one is attached.

mod events;
mod export;
mod failure;
mod held;
mod input;
pub mod live;
mod mcp;
mod pan;
mod parked;
mod peers;
mod pending;
mod pickers;
mod render;
mod review;
mod rewind;
mod runtime;
mod select;
mod session_listing;
mod session_ops;
mod session_search;
mod slash;
mod spending;
mod strip;
mod submit;
mod toolset;
mod transcript;
mod unfinished;
mod watch;

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use crossterm::event::{KeyModifiers, MouseEvent};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use termide_agent_core::{
    Autorun, Backend, BackendModel, BackendOption, BackendSetup, CancelToken, CheckpointStore,
    CommandScript, CompactionPolicy, CompactionPrompts, Decision, Failure, GoalPrompt,
    HandoffPrompt, Hooks, LateTools, LimitPolicy, LoopPrompt, McpReload, McpServerState, Mode,
    ModeHandle, ModelInfo, ModelSpec, PermissionEnvelope, PermissionRules, PersistScope,
    PlanPrompt, PromptError, PromptTemplate, Provider, QuestionEnvelope, Refusals, ReviewerSetup,
    Session, SessionSummary, ShellOutput, ShellRunner, SideModels, SkillInfo, SuggestionEnvelope,
    Tool, ToolRegistry, UserMessage, DEFAULT_AGENT,
};
use termide_config::Config;
use termide_core::{
    CommandResult, InputAction, KeyChord, Panel, PanelCommand, PanelEvent, RenderContext,
    ScrollAxis, ScrollBars, StatusSegment, ThemeColors, TitleCut, WidthPreference,
};
use termide_panel_image::inline::{Graphics, InlinePictures};

use crate::render::PictureMotion;
use termide_theme::Theme;
use termide_ui::{ClickTracker, CompletionList, InputBar};

use crate::input::MentionSpan;
use crate::pending::Pending;
use crate::runtime::{
    acp_choices, checkpoint_store, preferred_acp_model, session_agent, session_model,
    spawn_model_list, spawn_runtime, start_session, RuntimeConfig, SpawnRequest, Spawned,
};
use crate::session_ops::discard_if_empty;
use crate::toolset::{served_skills, Blocked, TOOLSET_ACTION};

pub use failure::clock;
pub use peers::PeerState;
pub use pending::Card;
pub use runtime::local_minute;
pub use slash::user_skill_description;
pub use spending::{usage_report_lines, UsageReportLine};
pub use transcript::{FoldMode, Item, NoticeKind, Transcript};
pub use watch::{DelegateControl, Watch};

/// A duration in whole milliseconds, saturated to fit a `u32`.
fn millis(duration: Duration) -> u32 {
    duration.as_millis().min(u128::from(u32::MAX)) as u32
}

/// Context-menu action that renames the session.
const RENAME_ACTION: &str = "agent_rename";
/// Context-menu action that deletes the session (behind a confirmation).
const DELETE_SESSION_ACTION: &str = "agent_delete_session";
/// The confirmation of `Ctrl+T`, taking another agent's task over.
const TAKE_OVER_ACTION: &str = "agent_take_over";
/// Stop the task this panel follows, once confirmed.
const STOP_WATCHED_ACTION: &str = "agent_stop_watched";
/// Stop a task this panel handed over, once confirmed; the `start_session` call's id
/// follows the colon.
const STOP_TASK_ACTION: &str = "agent_stop_task:";
/// Stop a call the agent moved to the background, once confirmed; its id
/// follows the colon.
const STOP_CALL_ACTION: &str = "agent_stop_call:";
/// Close one of the session's terminals, once confirmed; its name follows
/// the colon.
const CLOSE_TERMINAL_ACTION: &str = "agent_close_terminal:";
/// Give up a delegate's task parked at a limit, once confirmed; the `start_session`
/// call's id follows the colon.
const GIVE_UP_PARKED_ACTION: &str = "agent_give_up_parked:";
/// Confirmation action that forks the session into a new panel (also `F5`).
const FORK_SESSION_ACTION: &str = "agent_fork_session";
/// Confirmation action that deletes the recent session picked in the banner.
const DELETE_RECENT_ACTION: &str = "agent_delete_recent_session";
/// Input action that renames the recent session picked in the banner.
const RENAME_RECENT_ACTION: &str = "agent_rename_recent_session";
/// Context-menu action that starts a fresh session.
const NEW_SESSION_ACTION: &str = "agent_new_session";
/// Context-menu action that opens the session picker.
const RESUME_ACTION: &str = "agent_resume";
/// What a click on a welcome-banner row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BannerHit {
    /// Runs the status action, as the matching status-bar chip does.
    Action(&'static str),
    /// Opens the recent session at this index of `recent_sessions`.
    Session(usize),
}
/// Status chip and context-menu action that opens the model picker.
const MODEL_ACTION: &str = "agent_model";
/// Status/banner action that switches the connection.
const CONNECTION_ACTION: &str = "agent_connection";
/// The card asking when a connection that restarts the session takes over
/// a run in flight: after it, or now, stopping it.
const CONNECTION_WHEN_ACTION: &str = "agent_connection_when";
/// The card asking before a switch that loses the prompt cache.
const CACHE_LOSS_ACTION: &str = "agent_cache_loss";
/// Input action carrying a model id typed by hand.
const MODEL_INPUT_ACTION: &str = "agent_model_input";
/// Status chip and context-menu action that opens the permission-mode picker.
const MODE_ACTION: &str = "agent_mode";
/// Status chip and picker that set how much the model is asked to reason.
const REASONING_ACTION: &str = "agent_reasoning";
/// Status chip and picker of an external agent's other settings.
const OPTIONS_ACTION: &str = "agent_options";
/// Picker of the values of one external agent's setting.
const OPTION_VALUE_ACTION: &str = "agent_option_value";
/// Context-menu action that opens the assembled system prompt in a viewer.
const SHOW_PROMPT_ACTION: &str = "agent_show_prompt";
/// Context-menu action that opens the session-info modal (also F3, `/usage`).
const SESSION_INFO_ACTION: &str = "agent_session_info";
/// Status chip and context-menu action that opens the agent picker.
const AGENT_ACTION: &str = "agent_agent";
/// Banner action that picks another working directory for a fresh session.
const CWD_ACTION: &str = "agent_cwd";
/// Context-menu action that opens the prompt-template picker.
const PROMPTS_ACTION: &str = "agent_prompts";
/// The built-in `/compact [focus]` command.
const COMPACT_COMMAND: &str = "compact";
/// How long an external fork's copy waits, once its agent has started, for
/// the agent to list a `/compact` that takes the fork's focus.
const FORK_COMMANDS_GRACE: Duration = Duration::from_secs(5);
/// The built-in `/undo` command.
const UNDO_COMMAND: &str = "undo";
/// The built-in `/changes` command: review the agent's changes in the diff
/// panel. Not `/review` or `/diff`, which external agents have of their own.
const CHANGES_COMMAND: &str = "changes";
/// The built-in `/new` command: start a fresh session, keeping the current one
/// in the list.
const NEW_COMMAND: &str = "new";
/// The built-in `/fork` command: copy the session log and carry on in a new
/// panel, leaving this one at its work.
const FORK_COMMAND: &str = "fork";
/// The built-in `/clear` command: discard the current session and start a fresh
/// one in its place.
const CLEAR_COMMAND: &str = "clear";
/// The built-in `/rename` and `/name` commands: rename the session, either from
/// an argument or through the same prompt as the menu.
const RENAME_COMMAND: &str = "rename";
const NAME_COMMAND: &str = "name";
/// The built-in `/pause` and `/continue` commands: stop the run gracefully
/// after the current step, and resume it.
const PAUSE_COMMAND: &str = "pause";
const CONTINUE_COMMAND: &str = "continue";
/// The built-in `/loop` command: re-run a prompt on an interval or back-to-back.
const LOOP_COMMAND: &str = "loop";
/// A `/loop` stops itself after this many iterations, so it cannot run away.
const LOOP_MAX_ITERATIONS: usize = 100;
/// The built-in `/goal` command: work autonomously toward a goal, a judge
/// deciding after each turn whether it is reached.
const GOAL_COMMAND: &str = "goal";
/// A `/goal` has no turn cap: it ends when the judge finds it reached or
/// out of reach. What stops one that spins is this many work turns in a row
/// without a single tool call — the goal then waits at a pause.
const GOAL_IDLE_TURNS: usize = 3;
/// A failed judge call is tried again this many times, waiting
/// [`GOAL_JUDGE_RETRY_DELAY`] times the attempt, before the goal is paused.
const GOAL_JUDGE_RETRIES: u32 = 2;
const GOAL_JUDGE_RETRY_DELAY: Duration = Duration::from_secs(10);
/// How soon a goal check refused as busy — an external agent still starting
/// after a reopen — is asked again.
const GOAL_JUDGE_BUSY_DELAY: Duration = Duration::from_secs(1);
/// The built-in `/handoff` command: distil the unfinished work into a brief for
/// a fresh session or another agent.
const HANDOFF_COMMAND: &str = "handoff";
/// The built-in `/usage` command: open the session-info modal (same as F3).
const USAGE_COMMAND: &str = "usage";
/// The built-in `/prompt` command: open the assembled system prompt in a viewer.
const PROMPT_COMMAND: &str = "prompt";
/// The built-in `/mcp` command: the MCP servers' status, a reload of their
/// configuration, a sign-in or a sign-out.
const MCP_COMMAND: &str = "mcp";
/// The built-in `/trust` command: what the project brings that runs
/// programs and waits for approval, and approving it.
const TRUST_COMMAND: &str = "trust";
/// When a built-in command is offered: in the `/` list, and in the list a
/// mistyped name gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Offer {
    Always,
    /// Run by termide's own agent loop, which an external agent replaces.
    Native,
    /// The panel keeps a session log to start, fork, clear or name.
    WithSessions,
    /// A run is under way that can be paused.
    Pausable,
    /// A pause, a pending pause or a failed request to carry on.
    Continuable,
}

/// A built-in `/name`: what the `/` list shows of it and when.
struct Builtin {
    name: &'static str,
    hint: fn(&dyn termide_i18n::Translation) -> &str,
    description: fn(&dyn termide_i18n::Translation) -> &str,
    offer: Offer,
}

/// Every built-in `/name`, whatever the state; a template, script or skill
/// of the same name never runs under it (see `slash`). What each one does is
/// `submit`'s.
const BUILTINS: [Builtin; 17] = [
    Builtin {
        name: UNDO_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_undo(),
        offer: Offer::Native,
    },
    Builtin {
        name: CHANGES_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_changes(),
        offer: Offer::Always,
    },
    Builtin {
        name: COMPACT_COMMAND,
        hint: |_| "[focus]",
        description: |t| t.agent_cmd_desc_compact(),
        offer: Offer::Native,
    },
    Builtin {
        name: NEW_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_new(),
        offer: Offer::WithSessions,
    },
    Builtin {
        name: FORK_COMMAND,
        hint: |_| "[focus]",
        description: |t| t.agent_cmd_desc_fork(),
        offer: Offer::WithSessions,
    },
    Builtin {
        name: CLEAR_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_clear(),
        offer: Offer::WithSessions,
    },
    Builtin {
        name: RENAME_COMMAND,
        hint: |_| "[name]",
        description: |t| t.agent_cmd_desc_rename(),
        offer: Offer::WithSessions,
    },
    Builtin {
        name: NAME_COMMAND,
        hint: |_| "[name]",
        description: |t| t.agent_cmd_desc_rename(),
        offer: Offer::WithSessions,
    },
    Builtin {
        name: PAUSE_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_pause(),
        offer: Offer::Pausable,
    },
    Builtin {
        name: CONTINUE_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_continue(),
        offer: Offer::Continuable,
    },
    Builtin {
        name: LOOP_COMMAND,
        hint: |t| t.agent_hint_loop(),
        description: |t| t.agent_cmd_desc_loop(),
        offer: Offer::Always,
    },
    Builtin {
        name: GOAL_COMMAND,
        hint: |t| t.agent_hint_goal(),
        description: |t| t.agent_cmd_desc_goal(),
        offer: Offer::Always,
    },
    Builtin {
        name: HANDOFF_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_handoff(),
        offer: Offer::Always,
    },
    Builtin {
        name: USAGE_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_usage(),
        offer: Offer::Always,
    },
    Builtin {
        name: PROMPT_COMMAND,
        hint: |_| "",
        description: |t| t.agent_cmd_desc_prompt(),
        offer: Offer::Always,
    },
    Builtin {
        name: MCP_COMMAND,
        hint: |t| t.agent_hint_mcp(),
        description: |t| t.agent_cmd_desc_mcp(),
        offer: Offer::Native,
    },
    Builtin {
        name: TRUST_COMMAND,
        hint: |t| t.agent_hint_trust(),
        description: |t| t.agent_cmd_desc_trust(),
        offer: Offer::Native,
    },
];

/// The built-in names, for checking what else a name may run.
fn builtin_names() -> Vec<&'static str> {
    BUILTINS.iter().map(|b| b.name).collect()
}
/// Context-menu action (also `Ctrl+S`) that saves the chat as Markdown.
const SAVE_CHAT_ACTION: &str = "agent_save_chat";
/// Context-menu action that undoes the last request.
const UNDO_ACTION: &str = "agent_undo";
/// Context-menu action (also `/changes`) that opens the review of the
/// agent's changes.
const REVIEW_ACTION: &str = "agent_review";

/// Everything the app resolves from configuration before opening the panel.
///
/// The panel keeps these so it can rebuild its agent when the user switches
/// to another session.
pub struct AgentPanelSetup {
    /// The number of the panel this one takes the place of, which it keeps;
    /// `None` gives it a number of its own.
    pub panel_id: Option<u64>,
    pub cwd: PathBuf,
    /// Name of the agent definition in use.
    pub agent: String,
    /// Resolves agent definitions when the user switches agents.
    pub catalog: Arc<dyn AgentCatalog>,
    /// Tools that arrive after the start (MCP servers connecting).
    pub late_tools: Option<Receiver<LateTools>>,
    /// Builds the hooks that run before the permission rules (command hooks);
    /// a factory, since every session switch spawns a fresh agent.
    pub hooks: Option<HooksFactory>,
    /// An external agent to drive instead of the built-in loop.
    pub backend: Option<BackendFactory>,
    /// The CLI agent (Claude Code, Codex, Gemini CLI) the connection drives
    /// over ACP, if it names one; it wins over an agent definition's own backend.
    pub provider_backend: Option<BackendFactory>,
    /// The connections a session can switch to; `None` offers none.
    pub connections: Option<Arc<dyn ConnectionCatalog>>,
    /// The connection in use.
    pub connection: String,
    /// That connection as the settings give it, the provider built from; the
    /// panel compares a later change against it.
    pub connection_settings: termide_config::Connection,
    pub provider: Arc<dyn Provider>,
    /// The provider's wire-protocol type (e.g. `openai_compatible`), recorded
    /// in the session log so a resume can rebuild the right provider.
    pub provider_kind: String,
    pub model: ModelSpec,
    pub tools: ToolRegistry,
    pub rules: PermissionRules,
    pub system_prompt: String,
    pub compaction: CompactionPolicy,
    /// The texts of a compaction, from the agent directory's `system/` files.
    pub compaction_prompts: CompactionPrompts,
    /// Plan mode's instructions and the request that carries a plan out.
    pub plan_prompt: PlanPrompt,
    /// The goal-judge texts, from the agent directory's `system/goal.md`.
    pub goal_prompt: GoalPrompt,
    /// The handoff-brief texts, from the agent directory's `system/handoff.md`.
    pub handoff_prompt: HandoffPrompt,
    /// The nudge after a call that went round in circles, from the agent
    /// directory's `system/loop.md`.
    pub loop_prompt: LoopPrompt,
    /// The `auto` mode reviewer: its texts from `system/classify.md`, and a
    /// model of its own when one is configured.
    pub reviewer: ReviewerSetup,
    /// The models the `/goal` judge and the `/handoff` brief run on.
    pub side_models: SideModels,
    /// What the model reads when a call is refused, from
    /// `system/permissions.md`.
    pub refusals: Refusals,
    /// Where "allow always" rules go, kept by the panel so it survives a
    /// session switch. `None` keeps such rules in memory only.
    pub persist_rule: Option<PersistFn>,
    /// Directory holding this project's session logs; `None` runs without
    /// persistence and without the session picker.
    pub session_dir: Option<PathBuf>,
    /// Session to start in; `None` creates one in `session_dir`.
    pub session: Option<Session>,
    /// When reasoning and tool calls fold to their headline (the answer
    /// always shows).
    pub fold: FoldMode,
    /// How a command the user ran by hand (`$` in the input) or confirmed on
    /// a card reaches the shell; `None` when there is no way to run one, and
    /// then both are refused with a notice. Built by the app over the same
    /// `shell` tool the agent uses.
    pub shell_run: Option<ShellRunner>,
    /// The agent sessions' terminals: what the agent is told of its open
    /// ones at each model call, and ended with the session when the panel
    /// leaves it. `None` where there are none.
    pub terminals: Option<Arc<dyn termide_agent_core::TerminalSessions>>,
    /// What to do when a run stops on a limit or an outage (`[ai]
    /// on_limit`); kept in step with the configuration as it changes.
    pub on_limit: LimitPolicy,
    /// For a fork's copy run by an external agent: the agent's session the
    /// copy branches off instead of being told the conversation anew.
    pub fork_from: Option<termide_agent_core::ForkSource>,
}

/// Records an "allow always" rule outside the panel, in the configuration
/// of the panel's project or in the global one.
pub type PersistFn = std::sync::Arc<dyn Fn(&str, &str, Decision, PersistScope) + Send + Sync>;

/// Makes the extra hooks of one agent (command hooks from `hooks.toml`).
pub type HooksFactory = Arc<dyn Fn() -> Box<dyn Hooks> + Send + Sync>;

/// Starts an external agent (ACP) in place of the built-in loop.
pub type BackendFactory =
    Arc<dyn Fn(BackendSetup) -> Result<Box<dyn Backend>, String> + Send + Sync>;

/// One connection the picker offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionEntry {
    pub name: String,
    /// Its wire protocol or CLI agent, as `[ai] provider` spells it.
    pub kind: String,
    pub model: String,
}

/// A connection made ready for an agent to run on.
pub struct ConnectionChoice {
    pub name: String,
    pub kind: String,
    pub provider: Arc<dyn Provider>,
    /// The connection's model and context window; the rest of the spec (output
    /// bound, reasoning) is the panel's own.
    pub model: String,
    pub context_window: u64,
    /// The CLI agent it drives over ACP instead of the built-in loop.
    pub backend: Option<BackendFactory>,
    /// Who reviews its sessions' calls in `auto` mode.
    pub reviewer: ReviewerSetup,
    /// The models the `/goal` judge and the `/handoff` brief run on.
    pub side_models: SideModels,
    /// The connection as the settings give it, built from: what the panel
    /// keeps to tell a later change of it from the same one.
    pub settings: termide_config::Connection,
    /// The reasoning level of termide's loop the agent it was built for is
    /// routed to on it; `None` keeps the panel's.
    pub thinking: Option<termide_agent_core::ThinkingLevel>,
}

/// The app's connections (`[ai.connections.<name>]`); the
/// panel only chooses among them.
pub trait ConnectionCatalog: Send + Sync {
    fn list(&self) -> Vec<ConnectionEntry>;
    /// Connection `name` built for `agent`; `None` when it does not exist.
    fn build(&self, name: &str, agent: &str) -> Option<ConnectionChoice>;
    /// The panel switched to `choice`: what it hands off (a delegated task)
    /// follows. The default hands nothing off.
    fn activate(&self, _choice: &ConnectionChoice) {}
    /// The connection `agent` is routed to, which a panel switched to the
    /// agent moves to; `None` leaves the panel where it is.
    fn connection_of(&self, _agent: &str) -> Option<String> {
        None
    }
    /// What `agent`'s route names for connection `name`, the one a panel
    /// switched to the agent stays on. The default names nothing.
    fn route_here(&self, _name: &str, _agent: &str) -> RouteHere {
        RouteHere::default()
    }
}

/// What an agent's route names for the connection a panel stays on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteHere {
    /// The model to run in place of the one the definition names.
    pub model: Option<String>,
    /// The reasoning level of termide's loop.
    pub thinking: Option<termide_agent_core::ThinkingLevel>,
    /// The connection the route names, which is not configured.
    pub missing: Option<String>,
}

/// One agent the picker offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentEntry {
    pub name: String,
    pub description: String,
    /// The header's icon from the definition; `None` keeps [`AGENT_ICON`].
    pub icon: Option<String>,
}

/// The header's icon for an agent whose definition names none.
pub const AGENT_ICON: &str = "🤖";

impl AgentEntry {
    /// The icon the header and the agent lists show: the definition's own,
    /// else [`AGENT_ICON`].
    #[must_use]
    pub fn glyph(&self) -> &str {
        self.icon.as_deref().unwrap_or(AGENT_ICON)
    }
}

/// What an agent definition changes about the panel's agent. `None` keeps
/// the current model or mode; the prompt and the tools always come from the
/// definition.
pub struct AgentProfile {
    pub system_prompt: String,
    pub tools: ToolRegistry,
    pub model: Option<String>,
    pub mode: Option<Mode>,
    /// Tools still connecting (MCP servers); they join `tools` as they come.
    pub late_tools: Option<Receiver<LateTools>>,
    /// An external agent to drive instead of the built-in loop.
    pub backend: Option<BackendFactory>,
    /// Every tool the agent has before a session switches any off, by name,
    /// in registry order.
    pub offered: Vec<String>,
    /// Every skill the agent has, by name.
    pub skills: Vec<String>,
}

/// A hook the project brings that is held back until approved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldHook {
    pub name: String,
    /// What it runs, for a person to read.
    pub launch: String,
    /// The fingerprint of that launch, which approving it must carry.
    pub fingerprint: String,
}

/// What [`AgentCatalog::trust`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trusted {
    /// Approved: a server with the report of its connecting, a hook with
    /// none.
    Approved(Option<McpReload>),
    /// Not approved: what is configured now is not the launch that was
    /// shown. This is the launch to show instead, a hook's when `hook`.
    Changed {
        hook: bool,
        launch: String,
        fingerprint: String,
    },
}

/// The app's view of the agent definitions (`agents/<name>/` across the
/// agent directories); the panel only chooses among them.
pub trait AgentCatalog: Send + Sync {
    fn list(&self) -> Vec<AgentEntry>;
    fn resolve(&self, name: &str) -> Option<AgentProfile>;
    /// `name`'s profile with what a session switched off (`off`: tool names,
    /// `skill:<name>`) left out of its registry and its prompt. The default
    /// can only drop tools from the registry; a catalog that builds the
    /// prompt rebuilds it without them.
    fn resolve_without(&self, name: &str, off: &BTreeSet<String>) -> Option<AgentProfile> {
        let mut profile = self.resolve(name)?;
        let offered: Vec<String> = profile
            .tools
            .iter()
            .map(|tool| tool.name().to_string())
            .collect();
        for tool in off {
            profile.tools.remove(tool);
        }
        if profile.offered.is_empty() {
            profile.offered = offered;
        }
        Some(profile)
    }
    /// Carry an unfinished delegated task on: run its delegate again out of
    /// its own session log, out of sight, under the `start_session` call that handed
    /// it over, answering the panel `parent` when it is done. Its permission
    /// requests come to that panel as cards, since it has none of its own.
    /// False when this catalog runs no subagents or the log is gone.
    fn restart_delegate(
        &self,
        _parent: u64,
        _caller: &str,
        _delegate: &termide_core::DelegateRestart,
    ) -> bool {
        false
    }
    /// Prompt templates (`prompts/<name>.md`), for `/<name>` in the input.
    fn prompts(&self) -> Vec<PromptTemplate> {
        Vec::new()
    }
    /// Command scripts (`commands/<name>`), for `/<name>` in the input.
    fn commands(&self) -> Vec<CommandScript> {
        Vec::new()
    }
    /// Skills, for `/<name>` and `/skill:<name>` in the input.
    fn skills(&self) -> Vec<SkillInfo> {
        Vec::new()
    }
    /// What the agent and tool definitions say that nothing reads, reported
    /// when the panel opens.
    fn definition_problems(&self) -> Vec<termide_agent_core::DefinitionProblem> {
        Vec::new()
    }
    /// The session's permission mode is now `mode`: what the catalog runs
    /// on the session's behalf (a delegated task) follows. The default runs
    /// nothing.
    fn set_mode(&self, _mode: Mode) {}
    /// Where each configured MCP server stands, for `/mcp` and the toolset
    /// list.
    fn mcp_status(&self) -> Vec<McpServerState> {
        Vec::new()
    }
    /// Connect the MCP server `server` again from the configuration as it
    /// is now, or let it go when it is no longer there.
    ///
    /// # Errors
    ///
    /// When there is no such server.
    fn mcp_reconnect(&self, server: &str) -> Result<McpReload, String> {
        Err(format!("no MCP server named {server}"))
    }
    /// Read the MCP configuration again. What changes reaches the panel as
    /// late tools; `None` when the catalog connects no servers.
    fn mcp_reload(&self) -> Option<McpReload> {
        None
    }
    /// Start a sign-in to the MCP server `server` in the browser; its outcome
    /// arrives as late tools.
    ///
    /// # Errors
    ///
    /// Why the sign-in cannot start.
    fn mcp_login(&self, server: &str) -> Result<(), String> {
        Err(format!("no MCP server named {server}"))
    }
    /// Forget the sign-in kept for `server` and reconnect it without one;
    /// `false` when none was kept.
    ///
    /// # Errors
    ///
    /// Why it cannot be forgotten.
    fn mcp_logout(&self, server: &str) -> Result<bool, String> {
        Err(format!("no MCP server named {server}"))
    }
    /// The hooks the project brings that are held back until approved, with
    /// what each runs.
    fn held_hooks(&self) -> Vec<HeldHook> {
        Vec::new()
    }
    /// Approve the MCP server or hook `name` the project brings, as it is
    /// configured now, when that is the launch the user was shown: `shown`
    /// is the fingerprint the notice or checkbox carried. A server is
    /// connected at once, and its report comes back; a hook runs from the
    /// next run on. A launch changed since is not approved but returned.
    ///
    /// # Errors
    ///
    /// When nothing of that name waits for approval, or the approval cannot
    /// be kept.
    fn trust(&self, name: &str, shown: &str) -> Result<Trusted, String> {
        let _ = shown;
        Err(termide_i18n::t().agent_notice_trust_unknown_fmt(name))
    }
}

/// What the agent is doing right now, for the live activity indicators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Waiting for the model's first token.
    Prefill,
    /// Streaming the model's answer.
    Generating,
    /// A tool is running.
    Tool,
    /// The conversation is being compacted.
    Compact,
    /// The `/goal` judge is deciding whether the goal is reached.
    Judge,
}

/// A run control on the prompt box's top border.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunButton {
    /// `[‖]`: pause at the next step, like `/pause`.
    Pause,
    /// `[▶]`: resume a paused run, or withdraw a pause not reached yet, like
    /// `/continue`.
    Continue,
    /// `[■]`: stop the run, like `Esc`; in a panel following another
    /// agent's task, stop that task, once confirmed.
    Stop,
    /// `[✎]`: take the task this panel follows over, once confirmed.
    TakeOver,
}

/// A button under the view of a delegate shown over the layout, which has
/// them in place of the prompt it could not type into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewButton {
    /// Move the view into a panel of its own, as `F9` does.
    Dock,
    /// Take the task over, once confirmed, as `Ctrl+T` does.
    TakeOver,
    /// Stop the task, once confirmed.
    Stop,
    /// Close the view, the task going on, as `Esc` does.
    Close,
}

/// Live state of the current run: the phase, when it started, and enough to
/// estimate the generation speed until the authoritative `Usage` arrives.
#[derive(Debug, Clone, Copy)]
struct Activity {
    phase: Phase,
    /// When the current phase started (for its ticking elapsed time).
    since: Instant,
    /// Characters streamed in the current generation, for a rough live token
    /// count and speed (reconciled to `Usage` at `MessageEnd`).
    gen_chars: usize,
    /// When the current model message began (`MessageStart`), for the block's
    /// prefill/generation split in its cost footer.
    msg_start: Instant,
    /// When the first token of the current message arrived.
    first_token: Option<Instant>,
    /// The loop's estimate of the prompt the model is reading, for the live
    /// prefill line; `None` when the backend cannot tell.
    prompt_tokens: Option<u64>,
    /// How far the server has read the prompt, `(processed, total, cached)`
    /// in tokens, from a server that reports it.
    prefill: Option<(u64, u64, u64)>,
    /// While the request waits for a free slot of its connection: how many
    /// wait before it.
    queued: Option<usize>,
}

impl Activity {
    fn new(phase: Phase) -> Self {
        let now = Instant::now();
        Self {
            phase,
            since: now,
            gen_chars: 0,
            msg_start: now,
            first_token: None,
            prompt_tokens: None,
            prefill: None,
            queued: None,
        }
    }

    fn enter(&mut self, phase: Phase) {
        self.phase = phase;
        self.since = Instant::now();
        self.gen_chars = 0;
    }

    /// A request's wait for a slot of its connection: how many wait before
    /// it, or, once it is sent, the model starts reading now — the wait is
    /// not the prefill's.
    fn note_queue(&mut self, event: &termide_agent_core::StreamEvent) {
        match event {
            termide_agent_core::StreamEvent::Queued { ahead } => self.queued = Some(*ahead),
            termide_agent_core::StreamEvent::Admitted => {
                self.queued = None;
                self.msg_start = Instant::now();
            }
            _ => {}
        }
    }

    /// Rough live token count from streamed characters (~4 chars per token).
    fn est_tokens(&self) -> u64 {
        (self.gen_chars / 4) as u64
    }

    /// The finished turn's cost from the phase timings and token `usage`:
    /// prefill (start→first token) and generation (first token→now).
    fn cost(&self, input: u64, output: u64) -> transcript::Cost {
        let ms = |d: Duration| d.as_millis() as u32;
        let prefill_ms = self.first_token.map_or(0, |ft| ms(ft - self.msg_start));
        let gen_ms = self
            .first_token
            .map_or(0, |ft| ms(ft.elapsed()))
            .min(ms(self.msg_start.elapsed()));
        transcript::Cost {
            prefill_ms,
            gen_ms,
            input,
            output,
        }
    }
}

/// A large paste kept out of the input: `placeholder` stands in the prompt
/// box, `text` is the full content spliced back in on submit. A pasted
/// picture holds it in `picture` instead: its placeholder stays in the text,
/// for the model to tell the pictures apart by, and the picture goes with
/// the message while the placeholder is still in it.
struct Paste {
    placeholder: String,
    text: String,
    picture: Option<termide_ui::clipboard::Picture>,
}

/// A running `/loop`: re-submit `prompt` after each run finishes — on
/// `interval`, or back-to-back when `None` — until stopped or the cap is hit.
struct LoopTask {
    prompt: String,
    interval: Option<Duration>,
    /// When the next iteration is due; `None` while a run is in flight.
    next_at: Option<Instant>,
    /// The same as wall-clock epoch millis while an interval is waited out,
    /// for the log: a reopen waits only what is left.
    due_ms: Option<u64>,
    iterations: usize,
    /// When the loop was started (or taken up again from the log), for the
    /// elapsed time in the state strip.
    started: Instant,
    /// The stop condition (`/loop … until: <condition>`): after each run a
    /// judge checks it, and the loop ends once it is met.
    until: Option<String>,
    /// When the judge call on the finished run is due; `None` without a
    /// condition, or while a run or the judge call is in flight.
    judge_at: Option<Instant>,
    /// The judge call in flight checks this loop's condition. A loop
    /// started while an earlier one's check was in flight does not take
    /// that verdict.
    judging: bool,
}

/// A running `/goal`: work autonomously toward `goal`. After each work turn a
/// judge decides whether the goal is reached; if not, the panel sends the next
/// continuation turn. Stops when the judge says done or impossible, or on an
/// error; pauses after [`GOAL_IDLE_TURNS`] work turns without a tool call.
struct GoalTask {
    goal: String,
    /// Work turns sent so far.
    iterations: usize,
    /// When the goal was set (or taken up again from the log), for the
    /// elapsed time in the state strip.
    started: Instant,
    /// The current work turn has called a tool.
    used_tools: bool,
    /// Finished work turns in a row that called no tool.
    idle_turns: usize,
    /// When the judge call is due (a work turn has finished); `None` while a
    /// work turn or the judge call is in flight.
    judge_at: Option<Instant>,
    /// A judge call is in flight; its verdict arrives as a `GoalJudged` event.
    judging: bool,
    /// Judge calls failed in a row; reset by a verdict.
    judge_failures: u32,
    /// The goal was set while a run was under way: its first turn, shown as
    /// this `/goal …`, goes once the run ends, in place of the judge.
    first_turn: Option<Option<String>>,
}

pub struct AgentPanel {
    runtime: Box<dyn Backend>,
    /// The runtime is an external agent: model and mode are not ours to set.
    external: bool,
    permission_rx: Receiver<PermissionEnvelope>,
    /// The model's questions to the user, from the `question` tool.
    question_rx: Receiver<QuestionEnvelope>,
    /// Commands the `suggest_command` tool offers, awaiting a card.
    suggestion_rx: Receiver<SuggestionEnvelope>,
    /// A command the user ran by hand, on a thread: the command with what it
    /// printed, or why it could not run, and how long it took in ms.
    shell_job: Option<Receiver<ShellJobDone>>,
    /// Stops the hand-run command in flight; `None` when none is running.
    shell_cancel: Option<CancelToken>,
    /// The input takes a shell command rather than a message: `$` typed into
    /// an empty input turns it on and is not kept in the text, the prompt
    /// marker becomes `$ `, and running the command, Esc, or Backspace in the
    /// empty input turns it off; in it the arrows walk the commands run
    /// before rather than the messages.
    shell_mode: bool,
    /// The question a card in the panel is asking, if any.
    pending: Option<Pending>,
    /// Command scripts the user let run for this session, by name.
    allowed_commands: HashSet<String>,
    /// A command script running on a thread, with the command as typed; its
    /// output becomes a request.
    command_run: Option<Receiver<(String, Result<String, String>)>>,
    /// What the files the agent changes looked like before each request,
    /// for `/undo`; shared with the hook that records them.
    checkpoints: Option<Arc<Mutex<CheckpointStore>>>,
    session: Option<Session>,
    /// The provider's wire-protocol type, recorded on model changes.
    provider_kind: String,
    session_dir: Option<PathBuf>,
    /// Sessions offered by the last picker, in the order they were shown.
    session_choices: Vec<SessionSummary>,
    /// This directory's other non-empty sessions, newest first, that the
    /// welcome banner of a fresh session offers to open. Read when the panel
    /// opens or switches session, not per frame; empty otherwise.
    recent_sessions: Vec<SessionSummary>,
    /// All the sessions the banner offers; `recent_sessions` is the part of
    /// them the session search matches, or all of them without a search.
    recent_all: Vec<SessionSummary>,
    /// The matched positions of each title in `recent_sessions` while the
    /// session search is on, parallel to it; empty otherwise.
    recent_hits: Vec<Vec<usize>>,
    /// The banner's session search (`Ctrl+F`), holding what the prompt box
    /// had before the query took it.
    session_search: Option<session_search::SessionSearch>,
    /// The recent session the keyboard cursor is on while the chat focus is
    /// in the banner's list, an index into `recent_sessions`.
    recent_selected: usize,
    /// Whether the last render drew the list's cursor: a click opens the
    /// session only when it lands on the one shown selected.
    recent_cursor_shown: bool,
    /// Consecutive clicks on a recent session, so a double click opens it
    /// even before the first click's selection is drawn.
    session_clicks: ClickTracker<usize>,
    /// First row of the welcome banner on screen: its fields, notices and
    /// list of sessions scroll as one document.
    banner_top: usize,
    /// Rows the banner had at the last render.
    banner_rows: usize,
    /// The banner's row of its first recent session at the last render.
    banner_list_start: usize,
    /// [`Session::open_generation`] when the list was read, to notice
    /// another panel opening or releasing a session.
    recent_generation: u64,
    /// The banner's sessions being read on a worker.
    recent_listing: Option<session_listing::Listing>,
    /// The `/resume` picker's sessions being read on a worker.
    resume_listing: Option<session_listing::Listing>,
    /// The recent session a pending delete confirmation is about.
    recent_to_delete: Option<PathBuf>,
    /// The recent session a pending rename prompt is about.
    recent_to_rename: Option<PathBuf>,
    cwd: PathBuf,
    agent: String,
    /// The agent's catalog entry (description and icon): the catalog reads
    /// the definitions from disk, so it is asked once per agent, not every
    /// frame.
    agent_entry: Option<AgentEntry>,
    catalog: Arc<dyn AgentCatalog>,
    /// Agents offered by the last picker, in the order they were shown.
    agent_choices: Vec<String>,
    /// Prompt templates offered by the last picker, in the order shown.
    prompt_choices: Vec<PromptTemplate>,
    /// The list of messages to rewind to, while it is open above the input.
    rewind_picker: Option<rewind::RewindPicker>,
    /// Tools still connecting, and those that arrived while a run was in
    /// flight and wait for the worker to be free.
    late_tools: Option<Receiver<LateTools>>,
    waiting_tools: Vec<Arc<dyn Tool>>,
    /// MCP tools whose server replaced or withdrew them, by name, still to
    /// leave the worker's registry once it is between runs.
    leaving_tools: Vec<String>,
    /// Under the banner, the transcript item that is each MCP server's line.
    mcp_lines: std::collections::HashMap<String, usize>,
    /// Servers asked to connect again, so their next set reads "reconnected"
    /// rather than "changed".
    mcp_reconnecting: BTreeSet<String>,
    /// Servers approved by a tick in the toolset list: their tools come on
    /// when they arrive, whatever the session had switched off.
    mcp_enable: BTreeSet<String>,
    /// The fingerprint of the launch last shown for each server or hook
    /// that waits for approval: `/trust <name>` approves that one and no
    /// other.
    shown_launches: std::collections::HashMap<String, String>,
    /// Whether this panel is the one whose toolset checklist stands open.
    /// Only then does a tick ask the app to refresh it: with two agent panels
    /// open, the other one has nothing to say about this one's list. It is
    /// set when the panel raises the list and cleared when the list comes back
    /// — every way of closing it, `Enter`, `Esc` and a heading button alike,
    /// comes back as `PanelCommand::ChecklistDone`.
    toolset_list_open: bool,
    /// Whether the external agent was told termide's MCP servers have all
    /// answered; once per runtime.
    mcp_settled_told: bool,
    /// What the session switched off: tool names and `skill:<name>`.
    toolset_off: BTreeSet<String>,
    /// What the running profile (its prompt and registry) was built without.
    /// Switched off but not in it means still in the model's context, so
    /// refused rather than gone.
    context_off: BTreeSet<String>,
    /// `toolset_off` less `context_off`: what the guard refuses.
    blocked: Blocked,
    /// A compaction invalidated the prompt cache: the next moment between
    /// runs rebuilds the context without what is refused.
    context_stale: bool,
    /// Every tool and skill the agent offers, for the checklist.
    offered_tools: Vec<String>,
    offered_skills: Vec<String>,
    /// Every MCP tool that arrived, with its server, switched off or not.
    mcp_arrived: Vec<(String, Arc<dyn Tool>)>,
    /// The model the session goes on with: the one picked last, which a
    /// run in flight takes from its next step.
    model: ModelSpec,
    /// The model a run in flight still runs on while a model or reasoning
    /// level picked during it waits for the next step; `None` once the run
    /// took it up ([`AgentEvent::ModelAdopted`]) or ended.
    running_model: Option<ModelSpec>,
    /// The refits handed to the agent and not yet reported taken, oldest
    /// first; see [`AgentPanel::restage_refit`].
    staged_refits: Vec<toolset::StagedRefit>,
    /// The number the last refit was handed over under.
    refit_seq: u64,
    /// The connection a run in flight still runs on while one picked
    /// during it waits for the next step; `None` once the run moved
    /// ([`AgentEvent::Reconnected`] of the last pick) or ended.
    running_connection: Option<String>,
    /// The number the last connection switch was handed over under.
    reconnect_seq: u64,
    /// The agent a run in flight still runs as while one picked during it
    /// waits for the next step; `None` once the run took it
    /// ([`AgentEvent::Refitted`]) or ended.
    running_agent: Option<String>,
    /// A connection the session restarts on once the run in flight is over:
    /// one the loop cannot move to where it stands (a CLI agent's, or the
    /// built-in loop's from one).
    deferred_connection: Option<String>,
    /// An agent the session restarts as once the run in flight is over: an
    /// external one, or the built-in loop's from one.
    deferred_agent: Option<String>,
    /// The switch the card asking when to make it is about.
    switch_ask: Option<pickers::RunSwitch>,
    /// The connection picker open was raised from a failure card: the pick
    /// tries the failed request again on it.
    retry_after_switch: bool,
    /// Set while a pick of the user's is applied: a switch that would lose
    /// the prompt cache asks first ([`pickers::CacheLoss`]) instead.
    ask_before_cache_loss: bool,
    /// The switch the card asking about the cache holds.
    cache_loss: Option<pickers::CacheLoss>,
    /// The model from the configuration: the base every session's model is
    /// built on, since the log records only an id and a context window.
    configured_model: ModelSpec,
    /// Live permission mode, shared with the hooks on the agent thread.
    mode: ModeHandle,
    /// The mode the last message outside plan mode was sent in, or the one
    /// the panel was set up in: the one carrying out a plan returns to.
    /// Modes only passed through with `Shift+Tab` do not count.
    working_mode: Mode,
    /// Models offered by the last picker, in the order they were shown.
    model_choices: Vec<ModelInfo>,
    /// The connection's models as its picker last listed them, kept for the
    /// names the chip shows (ids only are stored); cleared on a change of
    /// connection.
    model_names: Vec<ModelInfo>,
    /// The external (ACP) agent's models, filled while its picker is open.
    acp_models: Vec<BackendModel>,
    /// Whether the external agent advertised any models (so a Model chip and
    /// picker are worth showing); latched once known.
    acp_has_models: bool,
    /// The external agent's settings to ask for once its own are known: the
    /// session's picks ([`Session::agent_options`]), else the model the
    /// configuration pre-selects for it. Taken after the one-shot attempt.
    pending_acp_choices: Vec<(String, String)>,
    /// The external agent's settings as it last stated them, its model left
    /// out: what the Reasoning and Options chips show.
    acp_options: Vec<BackendOption>,
    /// The external agent's settings offered by the open Options picker.
    acp_option_list: Vec<BackendOption>,
    /// The external agent's setting whose values the open picker offers.
    acp_option_choice: Option<BackendOption>,
    /// Background `list_models` call, polled from `tick()`.
    model_fetch: Option<Receiver<Result<Vec<ModelInfo>, String>>>,
    /// A silent `list_models` call started at construction to adopt the active
    /// model's real context window; polled and cleared in `tick()`. The
    /// configured window is only a fallback until this resolves (or when the
    /// provider reports none).
    context_probe: Option<Receiver<Result<Vec<ModelInfo>, String>>>,
    /// Events produced by a command handler, delivered on the next tick.
    pending_events: Vec<PanelEvent>,

    // Kept to rebuild the agent when switching sessions.
    /// What every agent the panel spawns runs with.
    runtime_config: RuntimeConfig,
    backend: Option<BackendFactory>,
    /// The connection's CLI agent, kept apart from `backend` so a
    /// rebuilt agent profile does not drop it.
    provider_backend: Option<BackendFactory>,
    connections: Option<Arc<dyn ConnectionCatalog>>,
    /// The connection in use.
    connection: String,
    /// That connection as the settings gave it when `provider` was built: a
    /// later change of it is told from the same one by comparing against this.
    connection_settings: termide_config::Connection,
    /// A change asked for while a run was going on, kept for when it is over:
    /// a turn is never switched to another endpoint mid-flight.
    connection_refresh: bool,
    /// The connections the picker last offered, in its order.
    connection_choices: Vec<ConnectionEntry>,
    provider: Arc<dyn Provider>,
    tools: ToolRegistry,
    rules: PermissionRules,
    /// "Allow for this session" grants, held for the panel's lifetime so a
    /// rebuild of the agent (undo, a model or agent switch) keeps them. They
    /// are never written to the configuration; "allow always" goes to `rules`.
    session_rules: PermissionRules,
    system_prompt: String,
    /// Builds the `auto` mode reviewer of each agent the panel spawns.
    reviewer: ReviewerSetup,
    /// The models of the goal judge and the handoff brief of each agent the
    /// panel spawns.
    side_models: SideModels,
    /// When blocks fold now; passed to each transcript. `Ctrl+O` switches
    /// it between `Never` and the configured mode, so fresh blocks follow
    /// what it last did to the finished ones.
    fold: FoldMode,
    /// When blocks fold as configured, restored by `Ctrl+O` folding all.
    fold_setting: FoldMode,
    /// The worker still has the prompt of the other plan-ness: a mode
    /// switch during a run could not update it, `AgentEnd` retries.
    prompt_stale: bool,
    /// The system prompt last shown as a `#` block, so a new one is surfaced
    /// (before the next message) only when it actually changed.
    shown_system: String,

    transcript: Transcript,
    /// The prompt box: one multi-line [`InputBar`] field, no border or
    /// controls — the panel draws its own separator above it.
    input: InputBar,
    /// Which earlier request the input shows while browsing history with
    /// the arrow keys; `None` while typing.
    history_pos: Option<usize>,
    /// What was being typed when browsing started, restored on the way back.
    draft: String,
    /// The `/command` completion list, while the input is a lone `/word`.
    completion: Option<CompletionList>,
    /// When the open completion is an `@`-file mention, the span it replaces;
    /// `None` for a `/`-command completion, which replaces the whole input.
    completion_span: Option<MentionSpan>,
    /// Consecutive clicks on a form row, so a single click selects and a
    /// double click confirms; keyed by the row index.
    form_clicks: ClickTracker<usize>,
    /// Where the left button went down in the transcript, until it is
    /// released: a release without a drag is a click on the block there.
    press: Option<select::Cell>,
    /// Text selected in the transcript with the mouse, copied by `Ctrl+C`.
    text_selection: Option<select::TextSelection>,
    /// The regions — `(line, start, end)` in flattened-line columns — of the
    /// link under the pointer while `Ctrl` is held, lit as one.
    hovered_link: Option<Vec<transcript::LinkRegion>>,
    /// Large pastes held out of the input as a short placeholder, expanded back
    /// inline on submit, so a big block does not swamp the prompt box.
    pastes: Vec<Paste>,
    /// Serial number for the next paste placeholder.
    paste_seq: usize,
    /// Keyboard focus is in the chat, not the input: `Tab` toggles it, then
    /// the arrows pick a block and Space/Enter fold it — or, while the welcome
    /// banner lists recent sessions, pick one and Enter opens it.
    chat_focus: bool,
    /// The block the chat focus is on, an index into the transcript items.
    selected: usize,
    /// First visible transcript line.
    top: usize,
    /// Keep the view pinned to the newest line while true.
    follow: bool,
    busy: bool,
    /// A run stopped early on `/pause` with work still pending, so `/continue`
    /// can resume it.
    paused: bool,
    /// An active `/loop`: re-runs its prompt after each turn until stopped.
    loop_task: Option<LoopTask>,
    /// The judge call in flight checks the loop's stop condition, not the
    /// goal: its verdict goes to the loop that asked for it, or nowhere if
    /// that loop has ended. Belongs to the runtime: cleared with it when the
    /// panel changes session.
    loop_judging: bool,
    /// What the panel last told [`live`] of its loop, for the `jobs` tool;
    /// told again only when it changes.
    published_loop: Option<live::LoopInfo>,
    /// Whether a `/goal` was last told [`live`] to be going.
    published_goal: bool,
    /// A running `/goal`: autonomous work toward a goal with a judge; `None`
    /// when no goal is active.
    goal_task: Option<GoalTask>,
    /// The current goal work turn ended in an error, so the goal loop stops
    /// instead of judging and retrying. Reset at the start of each work turn.
    goal_errored: bool,
    /// When the current run started (`AgentStart`), for its closing line.
    run_start: Option<Instant>,
    /// The current run hit an error or was aborted, so its closing line is `✗`.
    run_failed: bool,
    /// The failure the current run's last reply reported, for what follows
    /// at the run's end. Its text needs no keeping: the failed reply itself
    /// stands in the transcript and the log.
    last_failure: Option<Failure>,
    /// What to do when a run stops on a limit or an outage.
    on_limit: LimitPolicy,
    /// A failed request waiting to be tried again.
    retry_wait: Option<failure::RetryWait>,
    /// The wait's line as the state strip last showed it, so the countdown
    /// redraws only when it changes.
    retry_wait_shown: Option<String>,
    /// The second an open failure card's text was last rebuilt from, so the
    /// countdown moves once a second and not every tick.
    failure_card_shown: Option<u64>,
    /// Tries of the current failed request so far; the wait grows with them.
    retry_attempts: u32,
    /// The last run failed and can be tried again (`/continue`).
    retry_ready: bool,
    /// The external agent was started anew for the current request already,
    /// so a second death is asked about rather than restarted again.
    restarted: bool,
    /// The agent has answered the current run in some way — text, reasoning
    /// or a tool call — so a stop interrupts work it has taken in.
    run_heard: bool,
    /// An external agent was stopped before it answered anything: an ACP
    /// adapter may still run the cancelled prompt hidden, and hold the next
    /// one behind it, so the agent is started anew once it is free.
    restart_due: bool,
    /// A run ended or a question arrived since the panel was last rendered
    /// focused; its header is highlighted while it is unfocused.
    attention: bool,
    /// The panel asked for the bell since the user last saw it, so a second
    /// wait does not ring again.
    rung: bool,
    /// The terminal window has focus, as last reported while this panel was
    /// the active one.
    host_focused: bool,
    /// The current run stopped at a `/pause` (its closing line says so).
    run_paused: bool,
    /// A `/pause` was asked for and the run has not reached a step boundary
    /// yet; shown in the state strip.
    pause_requested: bool,
    /// When the last pause was asked for, for the strip's clock.
    pause_requested_at: Instant,
    /// When a stop was asked for, while the run has not ended yet: the stop
    /// control is red and the live line ticks how long the stop takes.
    stop_requested: Option<Instant>,
    /// The answers of the background tasks stopped with the user's stop of
    /// a run: they go with the next request rather than start one.
    held_reports: Vec<UserMessage>,
    /// When the current pause began, while the run is paused: its closing
    /// line ticks the pause's length until `/continue`.
    pause_start: Option<Instant>,
    /// A `/continue` resumed the paused run, so the next `AgentStart` keeps
    /// the run's start and its clock goes on from the request.
    resuming: bool,
    /// The pause was taken up from the log: the panel or termide closed
    /// while work was under way; how `/continue` carries it on.
    restored: Option<unfinished::Restored>,
    /// The delegated tasks this session left unfinished in their own logs,
    /// as the panel found them when it took the session up. Each holds a row
    /// above the input until the user carries it on or gives it up; the panel
    /// restarts them on its own runner, so they ask through its prompter and
    /// answer back here.
    restored_delegates: Vec<unfinished::RestoredDelegate>,
    /// Set while the panel carries on a task another session delegated: its
    /// run's answer goes back to the panel holding that session, which is
    /// what the `start_session` call was made for.
    carry_back: Option<unfinished::CarryBack>,
    /// The session is another termide's, shown read-only until it lets it
    /// go; see [`held`].
    held: Option<held::HeldSession>,
    /// The unattended work the session's log records last, so a change is
    /// written once.
    logged_autorun: Autorun,
    /// The failed request the session's log records last held (`None`: none,
    /// some `Some` with nothing held), so a change is written once.
    logged_retry: Option<Option<Failure>>,
    /// A run started and its start is not in the log yet: it is written
    /// after the run's first message, so the message hangs off where the
    /// request started, as `/undo` and the rewind list expect.
    run_start_due: bool,
    /// When the current permission question (or the model's question to the
    /// user) went up, and how long the
    /// running call had already waited before it: the wait is a pause of
    /// its own, shown on the call and kept out of its duration.
    permission_wait: Option<(Instant, u32)>,
    /// When each running subagent (by its `start_session` call's id) was first seen,
    /// for the state strip's clock.
    task_clocks: HashMap<String, Instant>,
    /// The state strip's rows as last drawn: each one's screen row, what it
    /// stands for and whether it has a `✕`; a click maps back to one.
    strip_hits: Vec<(u16, strip::StripTarget, bool)>,
    /// The calls of the tasks handed over in the background, as the strip
    /// last listed them: a click on one of their rows maps back to one.
    strip_delegates: Vec<String>,
    /// The calls of the delegates parked at a limit, as the strip last listed
    /// them; their card has been asked of the user for these tries.
    strip_parked: Vec<String>,
    /// The session's terminals as last looked at, for the strip and the
    /// status bar, and when that was: they are looked at once a second.
    terminal_list: Vec<termide_agent_core::TerminalEntry>,
    terminals_polled: Option<Instant>,
    /// Which parked tasks have had their card raised, by `start_session` call and the
    /// try it was parked at: a later park asks again.
    parked_asked: Vec<(String, u32)>,
    /// The parked delegates' strip text as last drawn, so a redraw happens
    /// only when the countdown's text moves.
    parked_shown: String,
    /// The strip shows every running subagent, not the first few and a
    /// count of the rest.
    strip_tasks_open: bool,
    /// The column of the strip's `✕` buttons as last drawn.
    strip_stop_x: u16,
    /// The run controls last put on the prompt's border, in order, so a
    /// click maps back to one.
    run_buttons: Vec<RunButton>,
    /// Texts of the steering messages sent while the agent works, oldest
    /// first, shown in the state strip until the agent takes them. Kept in
    /// step with the runtime's steering count (`QueueUpdate`); each with
    /// when it was sent, for the strip's clock.
    queued_texts: VecDeque<(String, Instant)>,
    /// The delegated task running out of sight this panel follows.
    watch: Option<watch::Watch>,
    /// The panel is shown over the layout, not in it.
    in_overlay: bool,
    /// The buttons under a delegate's view over the layout as last drawn,
    /// each with its cells, so a click maps back to one.
    view_buttons: Vec<(Rect, ViewButton)>,
    /// Delegates' cards handed here by another panel, shown in their turn.
    cards_in: VecDeque<pending::Card>,
    /// Delegates' cards set aside for the panels following their tasks,
    /// each with its `start_session` call's id, until the app hands them over.
    cards_out: Vec<(String, pending::Card)>,
    /// The panel's number, which other agents address it by.
    panel_id: u64,
    /// How many messages agents passed one another, without the user, to
    /// get the panel's current run going; see [`MessageOrigin::hops`].
    agent_hops: u32,
    /// The run passed the turn to another agent (`send_message`, or a
    /// `start_session` whose answer does not come back within the call):
    /// the conversation goes on elsewhere, not with the user.
    run_handed_on: bool,
    /// The focus `/fork <focus>` asked for, until its confirmation comes.
    fork_focus: Option<String>,
    /// A fork's first request, held back while the copy is compacted on its
    /// focus; see [`AgentPanel::start_fork`].
    fork_first: Option<UserMessage>,
    /// The compaction a fork's first request waits for is under way.
    fork_compacting: bool,
    /// An external fork's focus, until its agent has started and it is known
    /// whether its own `/compact` can take it; with the moment the agent was
    /// first seen started. See [`AgentPanel::settle_fork_focus`].
    fork_focus_waiting: Option<(String, Option<Instant>)>,
    queued: (usize, usize),
    /// Tokens of the last reported context, for the status chip.
    context_tokens: u64,
    /// An external agent's context fill and window as last logged, or read
    /// from the log on opening it, so it is logged only when it changed and
    /// a reopened session shows it before the agent reports again.
    context_logged: Option<(u64, u64)>,
    /// The agent's checklist as it last reported it, shown in the state
    /// strip; see [`AgentPanel::set_checklist`].
    checklist: Vec<termide_agent_core::ChecklistItem>,
    /// What the agent is doing right now; `None` when idle.
    activity: Option<Activity>,
    /// Session token totals from `Usage`: input (prefill) and output.
    session_input: u64,
    /// Prompt tokens the cache served this session.
    session_cached: u64,
    session_output: u64,
    /// When each running tool started, to report how long it took (`🕒`).
    tool_starts: HashMap<String, Instant>,
    /// Throttles the animation redraws requested while busy.
    last_anim: Instant,

    colors: ThemeColors,
    is_light: bool,
    transcript_area: Rect,
    input_area: Rect,
    scrollbars: ScrollBars,
    /// The scrollbars drawn under wide diagrams this frame, for clicks and
    /// drags on them.
    diagram_bars: Vec<(pan::DiagramSpot, termide_core::ScrollBarGeometry)>,
    /// A diagram's scrollbar thumb being dragged: which diagram, and where
    /// in the thumb it was grabbed.
    diagram_drag: Option<(pan::DiagramKey, u16)>,
    /// Clickable rows drawn in the welcome banner, each with what a click on
    /// it does (re-pick the model or the agent, open a recent session).
    /// Rebuilt every render; empty once the session has content and the
    /// banner is gone.
    banner_hits: Vec<(Rect, BannerHit)>,
    /// The terminal's graphics, for the pictures in the transcript; asked
    /// for once the first picture is laid out (see `ask_graphics`).
    graphics: Option<Graphics>,
    graphics_asked: bool,
    /// The pictures encoded for the terminal, kept across frames.
    pictures: InlinePictures,
    /// Where each picture on screen was last framed or drawn, and since
    /// when it has stood there (see `draw_pictures`).
    picture_spots: HashMap<u64, PictureMotion>,
}

impl AgentPanel {
    #[must_use]
    /// The agent this panel runs as, the name its `start_session` calls were made by.
    pub fn agent(&self) -> &str {
        &self.agent
    }

    /// The catalog the panel's agents come from: the app carries the
    /// delegated tasks this panel left unfinished on it, so they run with the
    /// panel's own connections, rules and working directory.
    pub fn catalog(&self) -> Arc<dyn AgentCatalog> {
        Arc::clone(&self.catalog)
    }

    /// The connection the panel runs on now: a parked delegate wakes on it
    /// when it is no longer the one the delegate stopped on.
    #[must_use]
    pub fn connection_name(&self) -> &str {
        &self.connection
    }

    pub fn new(mut setup: AgentPanelSetup) -> Self {
        // Numbered from 1 in the order panels open, for other agents to
        // address it by.
        static PANELS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let panel_id = setup
            .panel_id
            .unwrap_or_else(|| PANELS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let session = setup.session.or_else(|| {
            start_session(
                setup.session_dir.as_deref(),
                &setup.cwd,
                &setup.connection,
                &setup.provider_kind,
                &setup.model,
                &setup.agent,
            )
        });
        let held = held::HeldSession::of(session.as_ref());
        let model = session_model(&setup.model, session.as_ref());
        let checkpoints = checkpoint_store(setup.session_dir.as_deref(), session.as_ref());
        let (mut agent, mut system_prompt, mut tools, mut late_tools, mut backend) = (
            setup.agent,
            setup.system_prompt,
            setup.tools,
            setup.late_tools,
            setup.backend,
        );
        let (toolset_off, resolved) = session_agent(
            setup.catalog.as_ref(),
            &agent,
            &BTreeSet::new(),
            &BTreeSet::new(),
            session.as_ref(),
        );
        // What the running profile was built without: the session's set when
        // it was rebuilt for it, nothing when the set-up one runs.
        let context_off = if resolved.is_some() {
            toolset_off.clone()
        } else {
            BTreeSet::new()
        };
        let mut offered = None;
        if let Some((name, profile)) = resolved {
            agent = name;
            system_prompt = profile.system_prompt;
            tools = profile.tools;
            late_tools = profile.late_tools;
            backend = setup.provider_backend.clone().or(profile.backend);
            offered = Some((profile.offered, profile.skills));
            if let Some(mode) = profile.mode {
                setup.rules.mode = mode;
            }
        }
        // The mode the session last ran in outlives a reopen, over the
        // agent's and the configured one.
        // The mode a plan returns to: the one the session last sent a message
        // in outside plan mode, else the one it was set up in.
        let working_mode = session
            .as_ref()
            .and_then(Session::working_mode)
            .unwrap_or(setup.rules.mode);
        if let Some(mode) = session.as_ref().and_then(Session::current_mode) {
            setup.rules.mode = mode;
        }
        // The full lists the checklist offers, the set-up profile's too.
        let (offered_tools, offered_skills) = offered.unwrap_or_else(|| {
            setup
                .catalog
                .resolve_without(&agent, &BTreeSet::new())
                .map(|profile| (profile.offered, profile.skills))
                .unwrap_or_default()
        });
        let blocked: Blocked = Arc::new(RwLock::new(
            toolset_off.difference(&context_off).cloned().collect(),
        ));
        let runtime_config = RuntimeConfig {
            compaction: setup.compaction,
            compaction_prompts: setup.compaction_prompts,
            plan_prompt: setup.plan_prompt,
            goal_prompt: setup.goal_prompt,
            handoff_prompt: setup.handoff_prompt,
            loop_prompt: setup.loop_prompt,
            refusals: setup.refusals,
            persist_rule: setup.persist_rule,
            hooks: setup.hooks,
            shell_run: setup.shell_run,
            terminals: setup.terminals,
        };
        let Spawned {
            runtime,
            permission_rx,
            question_rx,
            suggestion_rx,
            transcript,
            mode,
            external,
        } = spawn_runtime(
            &runtime_config,
            SpawnRequest {
                provider: &setup.provider,
                tools: &tools,
                model: &model,
                cwd: &setup.cwd,
                system_prompt: &system_prompt,
                rules: setup.rules.clone(),
                reviewer: &setup.reviewer,
                side_models: &setup.side_models,
                // No agent runs on another termide's session: an external one
                // would resume it beside the one running there.
                backend: backend.as_ref().filter(|_| held.is_none()),
                checkpoints: checkpoints.clone(),
                fold: setup.fold,
                session: session.as_ref(),
                blocked: &blocked,
                skills: served_skills(setup.catalog.as_ref(), &offered_skills, &context_off),
                panel: panel_id,
                fork: setup.fork_from.take(),
            },
        );
        // Learn the context window from the provider in the background and
        // adopt the active model's real `max_model_len`; the configured window
        // is only a fallback (an external agent has no such endpoint).
        let context_probe = (!external).then(|| spawn_model_list(Arc::clone(&setup.provider)));
        let pending_acp_choices = acp_choices(
            external,
            preferred_acp_model(&model),
            &setup.connection_settings.reasoning,
            session.as_ref(),
        );
        setup.catalog.set_mode(mode.get());
        let mut panel = Self {
            runtime,
            external,
            permission_rx,
            question_rx,
            suggestion_rx,
            shell_job: None,
            shell_cancel: None,
            shell_mode: false,
            pending: None,
            allowed_commands: HashSet::new(),
            command_run: None,
            checkpoints,
            session,
            session_dir: setup.session_dir,
            session_choices: Vec::new(),
            recent_sessions: Vec::new(),
            recent_all: Vec::new(),
            recent_hits: Vec::new(),
            session_search: None,
            recent_selected: 0,
            recent_cursor_shown: false,
            session_clicks: ClickTracker::new(),
            banner_top: 0,
            banner_rows: 0,
            banner_list_start: 0,
            recent_generation: 0,
            recent_listing: None,
            resume_listing: None,
            recent_to_delete: None,
            recent_to_rename: None,
            cwd: setup.cwd,
            model,
            running_model: None,
            staged_refits: Vec::new(),
            refit_seq: 0,
            running_connection: None,
            reconnect_seq: 0,
            running_agent: None,
            deferred_connection: None,
            deferred_agent: None,
            switch_ask: None,
            retry_after_switch: false,
            ask_before_cache_loss: false,
            cache_loss: None,
            configured_model: setup.model,
            agent,
            agent_entry: None,
            catalog: setup.catalog,
            agent_choices: Vec::new(),
            prompt_choices: Vec::new(),
            rewind_picker: None,
            late_tools,
            waiting_tools: Vec::new(),
            leaving_tools: Vec::new(),
            mcp_lines: std::collections::HashMap::new(),
            mcp_reconnecting: BTreeSet::new(),
            mcp_enable: BTreeSet::new(),
            shown_launches: std::collections::HashMap::new(),
            toolset_list_open: false,
            mcp_settled_told: false,
            toolset_off,
            context_off,
            blocked,
            context_stale: false,
            offered_tools,
            offered_skills,
            mcp_arrived: Vec::new(),
            mode,
            working_mode,
            model_choices: Vec::new(),
            model_names: Vec::new(),
            acp_models: Vec::new(),
            acp_has_models: false,
            pending_acp_choices,
            acp_options: Vec::new(),
            acp_option_list: Vec::new(),
            acp_option_choice: None,
            model_fetch: None,
            context_probe,
            pending_events: Vec::new(),
            runtime_config,
            backend,
            provider_backend: setup.provider_backend.clone(),
            connections: setup.connections.clone(),
            connection: setup.connection.clone(),
            connection_settings: setup.connection_settings.clone(),
            connection_refresh: false,
            connection_choices: Vec::new(),
            provider: setup.provider,
            provider_kind: setup.provider_kind,
            tools,
            rules: setup.rules,
            session_rules: PermissionRules::default(),
            system_prompt,
            reviewer: setup.reviewer,
            side_models: setup.side_models,
            fold: setup.fold,
            fold_setting: setup.fold,
            prompt_stale: false,
            shown_system: String::new(),
            transcript,
            input: InputBar::new(vec![])
                .with_multiline_field("")
                .with_placeholder(termide_i18n::t().agent_input_placeholder())
                .with_border(String::new(), String::new()),
            history_pos: None,
            draft: String::new(),
            completion: None,
            completion_span: None,
            form_clicks: ClickTracker::new(),
            press: None,
            text_selection: None,
            hovered_link: None,
            pastes: Vec::new(),
            paste_seq: 0,
            chat_focus: false,
            selected: 0,
            top: 0,
            follow: true,
            busy: false,
            paused: false,
            loop_task: None,
            loop_judging: false,
            published_loop: None,
            published_goal: false,
            goal_task: None,
            goal_errored: false,
            run_start: None,
            run_failed: false,
            last_failure: None,
            on_limit: setup.on_limit,
            retry_wait: None,
            retry_wait_shown: None,
            failure_card_shown: None,
            retry_attempts: 0,
            retry_ready: false,
            restarted: false,
            run_heard: false,
            restart_due: false,
            attention: false,
            rung: false,
            host_focused: true,
            run_paused: false,
            pause_requested: false,
            pause_requested_at: Instant::now(),
            stop_requested: None,
            pause_start: None,
            resuming: false,
            restored: None,
            restored_delegates: Vec::new(),
            held_reports: Vec::new(),
            carry_back: None,
            held,
            logged_autorun: Autorun::default(),
            logged_retry: None,
            run_start_due: false,
            permission_wait: None,
            task_clocks: HashMap::new(),
            strip_hits: Vec::new(),
            strip_delegates: Vec::new(),
            strip_parked: Vec::new(),
            terminal_list: Vec::new(),
            terminals_polled: None,
            parked_asked: Vec::new(),
            parked_shown: String::new(),
            strip_tasks_open: false,
            strip_stop_x: 0,
            run_buttons: Vec::new(),
            queued_texts: VecDeque::new(),
            watch: None,
            in_overlay: false,
            view_buttons: Vec::new(),
            cards_in: VecDeque::new(),
            cards_out: Vec::new(),
            panel_id,
            agent_hops: 0,
            run_handed_on: false,
            fork_focus: None,
            fork_first: None,
            fork_compacting: false,
            fork_focus_waiting: None,
            queued: (0, 0),
            context_tokens: 0,
            context_logged: None,
            checklist: Vec::new(),
            activity: None,
            session_input: 0,
            session_cached: 0,
            session_output: 0,
            tool_starts: HashMap::new(),
            last_anim: Instant::now(),
            colors: ThemeColors::default(),
            is_light: false,
            transcript_area: Rect::default(),
            input_area: Rect::default(),
            scrollbars: ScrollBars::default(),
            diagram_bars: Vec::new(),
            diagram_drag: None,
            banner_hits: Vec::new(),
            graphics: None,
            graphics_asked: false,
            pictures: InlinePictures::default(),
            picture_spots: HashMap::new(),
        };
        // Names defined twice and definitions with what nothing reads are
        // reported once, when the panel opens; under
        // a fresh session's banner the notices sit below it.
        panel.notice_slash_conflicts();
        panel.notice_definition_problems();
        panel.notice_held_hooks();
        panel.refresh_recent_sessions();
        panel.seed_spent();
        panel.seed_context();
        panel.seed_checklist();
        // The other termide's run may be going on right now: none is offered
        // to carry on here until this panel takes the session up.
        if panel.held.is_some() {
            panel.notice_held();
        } else {
            panel.restore_unfinished();
        }
        panel
    }

    #[must_use]
    pub fn transcript(&self) -> &Transcript {
        &self.transcript
    }

    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.busy || self.runtime.is_busy()
    }

    #[must_use]
    pub fn input_text(&self) -> String {
        self.input_area().text()
    }

    #[must_use]
    pub fn session_path(&self) -> Option<&std::path::Path> {
        self.session.as_ref().map(Session::path)
    }

    /// The session's id, which another session names when it delegated this
    /// one's task; `None` while the panel holds no session.
    #[must_use]
    pub fn session_id(&self) -> Option<String> {
        self.session
            .as_ref()
            .map(|session| session.id().to_string())
    }

    /// What was set up on a session nothing was sent in yet: the
    /// connection, the model when it is not the one the panel was configured
    /// with (a model left to the provider stays so), and what the log
    /// records as picked. Nothing once the log is worth keeping.
    fn unsent_setup(&self) -> termide_core::AgentSetupState {
        let Some(session) = self.session.as_ref().filter(|s| s.is_empty()) else {
            return termide_core::AgentSetupState::default();
        };
        termide_core::AgentSetupState {
            connection: (!self.connection.is_empty()).then(|| self.connection.clone()),
            model: (!self.model.id.is_empty() && self.model.id != self.configured_model.id)
                .then(|| self.model.id.clone()),
            thinking: session
                .current_thinking()
                .map(|level| level.label().to_string()),
            options: session.agent_options(),
        }
    }

    /// What a refusal of the runtime's says, in the user's language: its
    /// `Display` is English, for the logs.
    pub(crate) fn prompt_error_text(error: PromptError) -> String {
        let t = termide_i18n::t();
        match error {
            PromptError::Busy => t.agent_error_busy(),
            PromptError::Stopped => t.agent_error_stopped(),
            PromptError::Unsupported => t.agent_error_unsupported(),
        }
        .to_string()
    }

    pub fn notice(&mut self, text: impl Into<String>, kind: NoticeKind) {
        self.transcript.push(Item::Notice {
            text: text.into(),
            kind,
        });
    }

    /// Whether the session has no conversation yet — no request sent, so the
    /// welcome banner is still showing. A model/agent switch then updates the
    /// banner's values in place instead of pushing a notice that would replace
    /// the banner with a near-empty transcript.
    /// Whether the welcome banner is up: nothing in the transcript but what
    /// the panel reported, which the banner shows below itself.
    fn banner_shown(&self) -> bool {
        self.transcript
            .items()
            .iter()
            .all(|item| matches!(item, Item::Notice { .. }))
    }

    fn is_fresh(&self) -> bool {
        !self.transcript.items().iter().any(|item| {
            matches!(item, Item::User { .. } | Item::Assistant { .. })
                || transcript::peer_message_subject(item).is_some()
        })
    }

    /// The rules the agent runs under: the configured and "always" rules, and
    /// apart from them this session's answers, which count in modes the
    /// configured rules do not. Rebuilt into every agent the panel spawns so
    /// an answer survives a rebuild.
    fn effective_rules(&self) -> PermissionRules {
        let mut rules = self.rules.clone();
        rules.session = self.session_rules.tools.clone();
        rules
    }
}

impl Drop for AgentPanel {
    /// Closing the panel discards its session when it was never used, so an
    /// empty session leaves nothing behind in the list or on disk. A run
    /// under way leaves its running calls in the log, cut off.
    fn drop(&mut self) {
        self.log_cut_off_calls();
        self.sync_autorun();
        live::publish_loop(self.panel_id, None);
        live::publish_goal(self.panel_id, false);
        if let Some(session) = self.session.take() {
            self.release_terminals(&session);
            discard_if_empty(session);
        }
    }
}

impl AgentPanel {
    /// End the terminal sessions `session`'s agent left open: they live as
    /// long as the session is open in a panel.
    fn release_terminals(&mut self, session: &Session) {
        if let Some(terminals) = &self.runtime_config.terminals {
            terminals.release(session.id());
        }
        self.terminal_list.clear();
        self.terminals_polled = None;
    }

    /// Look at the session's terminals again, once a second at most.
    /// Whether what the strip shows of them changed.
    pub(crate) fn poll_terminals(&mut self) -> bool {
        if self
            .terminals_polled
            .is_some_and(|at| at.elapsed() < Duration::from_secs(1))
        {
            return false;
        }
        self.terminals_polled = Some(Instant::now());
        let list = match (&self.runtime_config.terminals, &self.session) {
            (Some(terminals), Some(session)) => terminals.list(session.id()),
            _ => Vec::new(),
        };
        // How long one has been open is not shown; a running command's time is.
        let shown = |list: &[termide_agent_core::TerminalEntry]| {
            list.iter()
                .map(|entry| (entry.name.clone(), entry.state.clone()))
                .collect::<Vec<_>>()
        };
        let changed = shown(&list) != shown(&self.terminal_list);
        self.terminal_list = list;
        changed
    }

    /// Close the session's terminal `name`, as the user asked from its row.
    fn close_terminal(&mut self, name: &str) {
        if let (Some(terminals), Some(session)) = (&self.runtime_config.terminals, &self.session) {
            if let Err(error) = terminals.close(session.id(), name) {
                log::warn!("cannot close terminal {name}: {error}");
            }
        }
        self.terminals_polled = None;
        self.poll_terminals();
    }
}

/// Longest text shown in a picker entry (the rollback steps) before it is cut.
const MAX_TITLE_CHARS: usize = 60;

/// A finished hand-run command: the command, what it printed or why it could
/// not run, and how long it took in ms.
pub(crate) type ShellJobDone = (String, Result<ShellOutput, String>, u32);

/// Local wall-clock time as `HH:MM:SS`, for a transcript block's byline.
pub(crate) fn now_hms() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

/// Upper-case the first character of `name`, leaving the rest as written
/// (so `reviewer` → `Reviewer`, `web-dev` → `Web-dev`).
pub(crate) fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// `text` collapsed to one line, runs of whitespace becoming one space.
fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` collapsed to one line and cut with an ellipsis.
fn truncate_title(text: &str) -> String {
    let single_line = single_line(text);
    if single_line.chars().count() <= MAX_TITLE_CHARS {
        return single_line;
    }
    let cut: String = single_line.chars().take(MAX_TITLE_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The provider's wire protocol as the status line names it.
fn provider_label(kind: &str) -> &str {
    match kind {
        "openai_compatible" => "OpenAI Compatible",
        "anthropic_compatible" => "Anthropic Compatible",
        "claude_code" => "Claude Code",
        "codex" => "Codex",
        "gemini_cli" => "Gemini CLI",
        other => other,
    }
}

/// A path for the welcome banner: the home directory shown as `~`, and, when
/// still wider than `max` columns, cut from the left so the tail (the part that
/// tells directories apart) stays visible.
fn shorten_path(path: &Path, max: usize) -> String {
    let full = path.display().to_string();
    let display = std::env::var_os("HOME")
        .map(PathBuf::from)
        .and_then(|home| path.strip_prefix(&home).ok().map(Path::to_path_buf))
        .map(|rest| {
            if rest.as_os_str().is_empty() {
                "~".to_string()
            } else {
                format!("~/{}", rest.display())
            }
        })
        .unwrap_or(full);
    let width = termide_ui::str_display_width;
    if max <= 1 || width(&display) <= max {
        return display;
    }
    // Columns, not characters: a wide character takes two.
    let mut tail = String::new();
    let mut used = 0;
    for ch in display.chars().rev() {
        let w = width(ch.encode_utf8(&mut [0; 4]));
        if used + w > max - 1 {
            break;
        }
        used += w;
        tail.insert(0, ch);
    }
    format!("…{tail}")
}

/// Token counts as the status line shows them: `32k`, `1.2M`, `2.8B`.
pub(crate) fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000_000 {
        let billions = tokens as f64 / 1_000_000_000.0;
        if billions.fract() < 0.05 {
            format!("{billions:.0}B")
        } else {
            format!("{billions:.1}B")
        }
    } else if tokens >= 1_000_000 {
        let millions = tokens as f64 / 1_000_000.0;
        if millions.fract() < 0.05 {
            format!("{millions:.0}M")
        } else {
            format!("{millions:.1}M")
        }
    } else if tokens >= 1000 {
        format!("{}k", (tokens + 500) / 1000)
    } else {
        tokens.to_string()
    }
}

/// Tokens as the status line and a subagent's block show them: `↑` the
/// prompt tokens billed in full (uncached input and cache writes), `↻` those
/// the cache served (when any), `↓` the output.
pub(crate) fn token_label(billed: u64, cached: u64, output: u64) -> String {
    let cached = if cached > 0 {
        format!(" ↻{}", format_tokens(cached))
    } else {
        String::new()
    };
    format!(
        "↑{}{cached} ↓{}",
        format_tokens(billed),
        format_tokens(output)
    )
}

impl Panel for AgentPanel {
    fn name(&self) -> &'static str {
        "agent"
    }

    /// `Agent: <name>` for a named conversation, else `Agent: <first
    /// prompt>`, else `Agent: <working directory>`. The `Agent` label is
    /// replaced by a custom agent's own name (capitalized), so parallel panels
    /// running different agents are told apart. Nothing is cut here: the
    /// header cuts the end to the panel's width, keeping the label.
    fn title(&self) -> String {
        let t = termide_i18n::t();
        let label = if self.agent == DEFAULT_AGENT {
            t.panel_agent().to_string()
        } else {
            capitalize(&self.agent)
        };
        let named = self.session.as_ref().and_then(Session::name);
        // A fork's counter goes by the label, where cutting the title from
        // its end leaves it: `Agent (2): Refactor…` keeps the copies of one
        // session apart in narrow panels.
        let (label, named) = match named.map(Session::split_fork_counter) {
            Some((base, Some(n))) => (format!("{label} ({n})"), Some(single_line(base))),
            Some((base, None)) => (label, Some(single_line(base))),
            None => (label, None),
        };
        let subject = named
            .or_else(|| {
                self.transcript.items().iter().find_map(|item| match item {
                    Item::User { text, command, .. } => {
                        Some(single_line(command.as_ref().unwrap_or(text)))
                    }
                    // A task another agent gave this panel names it too.
                    _ => transcript::peer_message_subject(item).map(|s| single_line(&s)),
                })
            })
            .unwrap_or_else(|| self.cwd.to_string_lossy().into_owned());
        format!("{label}: {subject}")
    }

    fn title_cut(&self) -> TitleCut {
        TitleCut::End
    }

    fn needs_attention(&self) -> bool {
        self.attention
    }

    fn context_menu_items(&self) -> Vec<(String, String)> {
        let t = termide_i18n::t();
        // Only actions with no home elsewhere. New/switch/delete sessions also
        // have F-keys, sessions/prompts/agents live in the AI menu, and the
        // model/agent/mode pickers are status-bar chips — none is repeated here.
        // Session info also answers F3 and `/usage`; the assembled prompt is
        // reached with `/prompt`, so neither needs another menu slot beyond this.
        // While the panel follows another agent's task the session is that
        // agent's: only what reads it is offered.
        let entries: &[(&str, &str)] = if self.is_delegate() {
            &[
                (t.agent_session_info(), SESSION_INFO_ACTION),
                (t.agent_save_chat(), SAVE_CHAT_ACTION),
            ]
        } else {
            &[
                (t.agent_session_info(), SESSION_INFO_ACTION),
                (t.agent_review_changes(), REVIEW_ACTION),
                (t.agent_rename(), RENAME_ACTION),
                (t.agent_save_chat(), SAVE_CHAT_ACTION),
                (t.agent_fork_session(), FORK_SESSION_ACTION),
                (t.agent_delete_session(), DELETE_SESSION_ACTION),
            ]
        };
        entries
            .iter()
            .map(|(label, action)| (label.to_string(), action.to_string()))
            .collect()
    }

    fn handle_status_action(&mut self, action: &str) -> Vec<PanelEvent> {
        // While another agent's task runs here, the session, its agent, model
        // and mode are that agent's: only what reads them is offered.
        if self.is_delegate()
            && !matches!(
                action,
                SAVE_CHAT_ACTION | SHOW_PROMPT_ACTION | SESSION_INFO_ACTION
            )
        {
            return Vec::new();
        }
        let t = termide_i18n::t();
        match action {
            RENAME_ACTION => vec![PanelEvent::ShowInput {
                prompt: t.agent_rename_prompt().to_string(),
                initial_value: self
                    .session
                    .as_ref()
                    .and_then(Session::name)
                    .unwrap_or_default()
                    .to_string(),
                on_submit: InputAction::Custom(RENAME_ACTION.to_string()),
            }],
            DELETE_SESSION_ACTION => self.ask_delete_session(),
            FORK_SESSION_ACTION => self.ask_fork_session(None),
            SAVE_CHAT_ACTION => self.save_chat(),
            CONNECTION_ACTION => {
                // Picked from the status bar, a connection only switches.
                self.retry_after_switch = false;
                self.connection_picker()
            }
            // An external agent on its own tools: nothing of ours to list.
            TOOLSET_ACTION if !self.has_toolset() => Vec::new(),
            TOOLSET_ACTION => {
                let groups = self.toolset_groups();
                let prompt = self.toolset_prompt(&groups);
                self.toolset_list_open = true;
                vec![PanelEvent::ShowChecklist {
                    title: t.agent_toolset_title().to_string(),
                    prompt,
                    items: self.toolset_items(),
                    groups,
                    action: TOOLSET_ACTION.to_string(),
                }]
            }
            NEW_SESSION_ACTION => {
                self.switch_session(None);
                vec![PanelEvent::NeedsRedraw]
            }
            RESUME_ACTION => {
                // Listed on a worker; the picker opens when they land.
                self.start_resume_listing();
                vec![PanelEvent::NeedsRedraw]
            }
            PROMPTS_ACTION => self.prompt_picker(),
            UNDO_ACTION => self.ask_undo(),
            REVIEW_ACTION => self.open_review(),
            // An external agent is restarted on any switch, which its tasks
            // in the background hold back: refused before the list. A run in
            // flight is asked about after the pick instead.
            AGENT_ACTION if self.external && !self.is_busy() && self.delegates_refuse_rebuild() => {
                vec![PanelEvent::NeedsRedraw]
            }
            AGENT_ACTION => vec![self.agent_picker()],
            CWD_ACTION => self.ask_change_cwd(),
            MODEL_ACTION if self.external => self.acp_model_picker(),
            MODE_ACTION if self.external && !self.runtime.capabilities().follows_mode => {
                self.notice(
                    Self::prompt_error_text(PromptError::Unsupported),
                    NoticeKind::Warn,
                );
                vec![PanelEvent::NeedsRedraw]
            }
            MODEL_ACTION => self.request_model_list(),
            MODE_ACTION => vec![self.mode_picker()],
            REASONING_ACTION => self.reasoning_action(),
            OPTIONS_ACTION => self.acp_options_action(),
            SHOW_PROMPT_ACTION => match self.write_system_prompt() {
                Ok(path) => vec![PanelEvent::ViewFile(path)],
                Err(error) => {
                    self.notice(
                        termide_i18n::t().agent_notice_cannot_write_prompt_fmt(&error.to_string()),
                        NoticeKind::Error,
                    );
                    vec![PanelEvent::NeedsRedraw]
                }
            },
            SESSION_INFO_ACTION => self.session_summary(),
            _ => vec![],
        }
    }

    fn icon(&self) -> Option<&str> {
        let entry = self
            .agent_entry
            .as_ref()
            .filter(|entry| entry.name == self.agent);
        Some(entry.map_or(AGENT_ICON, AgentEntry::glyph))
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferWide
    }

    fn prepare_render(&mut self, theme: &Theme, config: &Arc<Config>) {
        self.agent_entry();
        self.on_limit = config.ai.on_limit;
        self.colors = ThemeColors::from(theme);
        self.is_light = theme.is_light_theme();
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        self.render_panel(area, buf, ctx)
    }

    fn handle_key(&mut self, chord: KeyChord) -> Vec<PanelEvent> {
        self.on_key(chord)
    }

    /// Closing cuts off work under way: a run, or a goal or loop going. It
    /// can be carried on when the session is opened again, but the user
    /// should know it stops.
    fn needs_close_confirmation(&self) -> Option<String> {
        // The tasks it handed over in the background stop with it.
        let delegates = live::background_of(self.panel_id).len();
        if delegates > 0 {
            return Some(termide_i18n::t().agent_close_confirm_delegates_fmt(delegates));
        }
        self.work_under_way()
            .then(|| termide_i18n::t().agent_close_confirm_working().to_string())
    }

    fn captures_escape(&self) -> bool {
        // Esc never closes the panel: it stops what runs, clears the input,
        // and with nothing left to do offers a message to rewind to.
        true
    }

    fn focus_click_acts(&self) -> bool {
        // A click that brings the panel into focus would otherwise select a
        // block or open a recent session from the banner by accident.
        false
    }

    fn handle_scroll(&mut self, delta: i32, _panel_area: Rect) -> Vec<PanelEvent> {
        self.scroll_by(delta);
        vec![PanelEvent::NeedsRedraw]
    }

    fn handle_wheel(&mut self, event: MouseEvent, delta: i32, panel_area: Rect) -> Vec<PanelEvent> {
        // Shift+wheel over a diagram too wide for the panel pans it.
        if event.modifiers.contains(KeyModifiers::SHIFT) {
            if let Some(spot) = self.diagram_under(event.column, event.row) {
                return self.pan_diagram(&spot, delta as isize * pan::WHEEL_STEP as isize);
            }
        }
        self.handle_scroll(delta, panel_area)
    }

    fn handle_mouse(&mut self, event: MouseEvent, _panel_area: Rect) -> Vec<PanelEvent> {
        self.on_mouse(event)
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        self.on_tick()
    }

    fn busy(&self) -> Option<(&str, Instant)> {
        self.listing_busy()
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        // A paste would type into an input that takes nothing while another
        // agent's task runs here.
        if self.is_delegate()
            && matches!(
                cmd,
                PanelCommand::Paste | PanelCommand::PasteText { .. } | PanelCommand::Cut
            )
        {
            return CommandResult::Handled(false);
        }
        // An answer being typed to a question takes the clipboard, not the
        // prompt below it.
        if let Some(result) = self.answer_clipboard(&cmd) {
            return result;
        }
        match cmd {
            // The settings moved the connection this panel runs on: take them,
            // or wait for the run to end. Redraw only when something moved, so
            // a panel on an untouched connection stays put.
            PanelCommand::RefreshAiConnection => {
                CommandResult::NeedsRedraw(self.refresh_connection())
            }
            // The session search's query takes a paste as plain text, on one
            // line, and the list follows it.
            PanelCommand::Paste if self.session_search_on() => {
                match termide_ui::clipboard::paste().filter(|text| !text.is_empty()) {
                    Some(text) => {
                        self.search_paste(&text);
                        CommandResult::Handled(true)
                    }
                    None => CommandResult::Handled(false),
                }
            }
            PanelCommand::PasteText { text } if self.session_search_on() => {
                self.search_paste(&text);
                CommandResult::NeedsRedraw(true)
            }
            PanelCommand::Cut if self.session_search_on() => {
                let cut = !self.chat_focus && self.cut_input_selection();
                if cut {
                    self.after_search_edit();
                }
                CommandResult::Handled(cut)
            }
            PanelCommand::Paste if !self.chat_focus => match self.paste_clipboard() {
                true => {
                    self.after_edit();
                    CommandResult::Handled(true)
                }
                false => CommandResult::Handled(false),
            },
            // An empty paste is what some terminals send for a clipboard that
            // holds only a picture, which they cannot type: read it here.
            PanelCommand::PasteText { text } if text.is_empty() => {
                match termide_ui::clipboard::paste_picture() {
                    Some(picture) => {
                        self.attach_picture(picture);
                        self.after_edit();
                        CommandResult::NeedsRedraw(true)
                    }
                    None => CommandResult::Handled(false),
                }
            }
            PanelCommand::PasteText { text } => {
                self.paste(&text);
                self.after_edit();
                CommandResult::NeedsRedraw(true)
            }
            // Copy takes the chat block while the chat holds focus, and the
            // prompt's selection while the input does.
            PanelCommand::Copy => {
                if self.copy_text_selection() {
                    CommandResult::Handled(true)
                } else if self.chat_focus {
                    match self.selected_block_text() {
                        Some(text) if !text.trim().is_empty() => {
                            self.copy_text(&text);
                            CommandResult::Handled(true)
                        }
                        _ => CommandResult::Handled(false),
                    }
                } else {
                    CommandResult::Handled(self.copy_input_selection())
                }
            }
            PanelCommand::Cut if !self.chat_focus => {
                CommandResult::Handled(self.cut_input_selection())
            }
            PanelCommand::ChecklistDone { action, checked } if action == TOOLSET_ACTION => {
                self.toolset_list_open = false;
                self.apply_toolset(&checked);
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::ChecklistButton { action, id } if action == TOOLSET_ACTION => {
                // The list stays open: it is brought up to date with what the
                // button did.
                self.press_toolset_button(&id);
                if self.toolset_list_open {
                    let refresh = self.toolset_refresh();
                    self.pending_events.push(refresh);
                }
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == RESUME_ACTION => {
                CommandResult::Handled(self.resume_choice(index))
            }
            PanelCommand::SelectionMade { action, index } if action == PROMPTS_ACTION => {
                let choice = self.prompt_choices.get(index).cloned();
                self.prompt_choices.clear();
                if let Some(template) = choice {
                    self.set_input(&format!("/{} ", template.name));
                    self.after_edit();
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == AGENT_ACTION => {
                let choice = self.agent_choices.get(index).cloned();
                self.agent_choices.clear();
                let switched =
                    choice.is_some_and(|name| self.pick(|panel| panel.switch_agent(&name)));
                CommandResult::Handled(switched)
            }
            PanelCommand::SelectionMade { action, index }
                if (action == REASONING_ACTION || action == OPTION_VALUE_ACTION)
                    && self.acp_option_choice.is_some() =>
            {
                if let Some(option) = self.acp_option_choice.take() {
                    if let Some(value) = option.values.get(index).map(|v| v.id.clone()) {
                        self.set_acp_option(&option, &value);
                    }
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == OPTIONS_ACTION => {
                let choice = std::mem::take(&mut self.acp_option_list)
                    .into_iter()
                    .nth(index);
                if let Some(option) = choice {
                    let events = self.acp_option_picker(option);
                    self.pending_events.extend(events);
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == REASONING_ACTION => {
                let level = self.thinking_levels().get(index).copied();
                CommandResult::Handled(level.is_some_and(|level| self.set_thinking(level)))
            }
            PanelCommand::SelectionMade { action, index } if action == MODE_ACTION => {
                if let Some(mode) = Mode::ALL.get(index).copied() {
                    let event = self.set_mode(mode);
                    self.pending_events.push(event);
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index }
                if action == MODEL_ACTION && self.external =>
            {
                let choice = self.acp_models.get(index).cloned();
                self.acp_models.clear();
                if let Some(model) = choice {
                    self.pick(|panel| {
                        panel.select_acp_model(&model.id);
                        true
                    });
                }
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == CACHE_LOSS_ACTION => {
                self.cache_loss_answered(index == 0);
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == CONNECTION_WHEN_ACTION => {
                if let Some(switch) = self.switch_ask.take() {
                    self.defer_switch(switch, index == 1);
                }
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == CONNECTION_ACTION => {
                let retry = std::mem::take(&mut self.retry_after_switch);
                if let Some(entry) = self.connection_choices.get(index).cloned() {
                    self.pick(|panel| {
                        panel.connection_picked(&entry.name, retry);
                        true
                    });
                }
                self.connection_choices.clear();
                self.pending_events.push(PanelEvent::NeedsRedraw);
                CommandResult::Handled(true)
            }
            PanelCommand::SelectionMade { action, index } if action == MODEL_ACTION => {
                let choice = self.model_choices.get(index).cloned();
                self.model_choices.clear();
                match choice {
                    Some(model) => {
                        self.pick(|panel| panel.switch_model(&model.id, model.context_window));
                    }
                    // The entry after the list: type an id instead.
                    None => {
                        let event = self.model_input();
                        self.pending_events.push(event);
                    }
                }
                CommandResult::Handled(true)
            }
            PanelCommand::InputSubmitted { action, text } if action == MODEL_INPUT_ACTION => {
                CommandResult::Handled(self.pick(|panel| panel.switch_model(&text, None)))
            }
            PanelCommand::InputSubmitted { action, text } if action == RENAME_ACTION => {
                CommandResult::Handled(self.rename_session(&text))
            }
            PanelCommand::InputSubmitted { action, text } if action == RENAME_RECENT_ACTION => {
                let events = self.perform_rename_recent_session(&text);
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == TAKE_OVER_ACTION => {
                let events = self.take_over();
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == STOP_WATCHED_ACTION => {
                let events = self.stop_watched();
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action.starts_with(STOP_TASK_ACTION) => {
                live::stop(self.panel_id, &action[STOP_TASK_ACTION.len()..]);
                CommandResult::Handled(true)
            }
            // The user gave a parked delegate's task up: it waits no longer,
            // and the panel's agent is told it did not finish.
            PanelCommand::Confirmed { action } if action.starts_with(GIVE_UP_PARKED_ACTION) => {
                let call = &action[GIVE_UP_PARKED_ACTION.len()..];
                self.give_up_parked(call);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action.starts_with(CLOSE_TERMINAL_ACTION) => {
                self.close_terminal(&action[CLOSE_TERMINAL_ACTION.len()..]);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action.starts_with(STOP_CALL_ACTION) => {
                self.runtime
                    .stop_background_call(&action[STOP_CALL_ACTION.len()..]);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == DELETE_SESSION_ACTION => {
                self.perform_delete_session();
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == FORK_SESSION_ACTION => {
                let events = self.perform_fork_session();
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::Confirmed { action } if action == DELETE_RECENT_ACTION => {
                let events = self.perform_delete_recent_session();
                self.pending_events.extend(events);
                CommandResult::Handled(true)
            }
            PanelCommand::SetHostFocus { focused } => {
                self.host_focused = focused;
                CommandResult::None
            }
            PanelCommand::GetScrollBars => CommandResult::ScrollBars(self.scrollbars),
            PanelCommand::SetScrollOffset { axis, offset } => {
                if axis == ScrollAxis::Vertical && self.banner_shown() {
                    self.banner_top = offset.min(self.banner_max_top());
                } else if axis == ScrollAxis::Vertical {
                    self.top = offset.min(self.max_top());
                    self.follow = self.top >= self.max_top();
                }
                CommandResult::NeedsRedraw(true)
            }
            _ => CommandResult::None,
        }
    }

    fn status_segments(&self) -> Vec<StatusSegment> {
        self.segments()
    }

    fn has_running_processes(&self) -> bool {
        self.is_busy()
    }

    /// The working directory and the session log, which is all a restore
    /// needs: the model is in the log and the rest comes from the config.
    /// A log nothing was sent in is deleted as the panel closes, so it is not
    /// named — a restore would find it gone — and what was set up on it is
    /// saved instead.
    fn to_state(&self, _session_dir: &std::path::Path) -> Option<termide_core::PanelState> {
        Some(termide_core::PanelState::Agent {
            cwd: self.cwd.clone(),
            session: self
                .session
                .as_ref()
                .filter(|session| !session.is_empty())
                .map(|session| session.path().to_path_buf()),
            agent: (self.agent != DEFAULT_AGENT).then(|| self.agent.clone()),
            setup: self.unsent_setup(),
        })
    }

    fn kill_processes(&mut self) {
        self.runtime.abort();
    }

    fn get_working_directory(&self) -> Option<PathBuf> {
        Some(self.cwd.clone())
    }
}

#[cfg(test)]
mod tests;
