//! The engine behind `start_session`: the sessions a panel's agent starts
//! and the subagents it hands tasks to.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use termide_agent_core::{
    AgentDirs, AssistantMessage, CancelToken, CompactionPolicy, Failure, FailureKind, Message,
    Mode, PermissionRules, Refusals, ThinkingLevel, ToolCall, ToolContext, ToolUpdate, Usage,
};
use termide_agent_hooks::CommandHooks;
use termide_agent_mcp::Connections;
use termide_agent_recall::RecallTool;
use termide_agent_tools::{
    ForkedTask, SessionContext, SessionReply, SessionRequest, SessionShow, SubagentOutcome,
    SubagentTask,
};
use termide_agent_web::Web;
use termide_config::{AgentRoute, AiSettings, Connection};
use termide_panel_agent::HooksFactory;

use super::connections::{applied_ai_settings, Active, ActiveSlot};
use super::peers;

/// What a panel's agent starts sessions with: where each kind of session
/// `start_session` asks for is made.
pub(super) struct SessionStarter {
    /// The panel's delegates; none where nothing runs out of sight.
    pub(super) runner: Option<Arc<Subagents>>,
    pub(super) project_root: PathBuf,
    /// The agent that calls.
    pub(super) caller: String,
    /// Whether it is an external agent, whose session termide's loop does
    /// not run.
    pub(super) external: bool,
}

impl SessionStarter {
    pub(super) fn start(
        &self,
        request: &SessionRequest,
        ctx: &ToolContext,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> SubagentOutcome {
        let caller = self.caller.as_str();
        if let Some(id) = request.carry_on {
            let Some(runner) = &self.runner else {
                return Err("no session can run out of sight here".to_string()).into();
            };
            return runner.carry_on(caller, id, request, ctx, cancel, on_update);
        }
        if request.context == SessionContext::Fork {
            if let Some(agent) = request.agent.filter(|agent| *agent != caller) {
                return Err(format!(
                    "a fork runs on this session's own agent, {caller}, not {agent}: leave \
                     `agent` out, or start a fresh session of {agent} with `context` `none`"
                ))
                .into();
            }
        }
        if !request.delegated() {
            return peers::fork_in_panel(ctx, &self.project_root, caller, request).into();
        }
        let Some(runner) = &self.runner else {
            return Err("no session can run out of sight here".to_string()).into();
        };
        let background = request.reply != SessionReply::Wait;
        let report = request.reply != SessionReply::None;
        if request.context == SessionContext::Fresh {
            let Some(agent) = request.agent else {
                return Err("a fresh session needs `agent`".to_string()).into();
            };
            // Off its agent's route only as the user agrees.
            let settings = applied_ai_settings(&runner.settings);
            let from = super::routing::Delegator::of(
                &runner
                    .active
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            let route = match super::routing::agree_route(
                &settings,
                &runner.dirs,
                &from,
                agent,
                &request.route,
                ctx,
            ) {
                Ok(route) => route,
                Err(error) => return Err(error).into(),
            };
            let task = SubagentTask {
                route,
                agent,
                prompt: request.prompt,
                call: request.call,
                background,
                panel: request.show == SessionShow::Panel,
                report,
                fork: None,
            };
            return runner.run_task(caller, &task, ctx, cancel, on_update);
        }
        if let Err(error) = runner.can_fork(self.external) {
            return Err(error).into();
        }
        if background && ctx.panel.is_none() {
            return Err(
                "a fork that does not wait reports to an agent panel, and this agent runs in \
                 none; use `reply` `wait`"
                    .to_string(),
            )
            .into();
        }
        let copy = match peers::copy_for_delegate(ctx, &self.project_root, caller, request) {
            Ok(copy) => copy,
            Err(error) => return Err(error).into(),
        };
        let ctx = ToolContext {
            resume: Some(copy.clone()),
            ..ctx.clone()
        };
        let task = SubagentTask {
            route: None,
            agent: caller,
            prompt: request.prompt,
            call: request.call,
            background,
            panel: false,
            report,
            fork: Some(ForkedTask {
                focus: request.focus,
            }),
        };
        let outcome = runner.run_task(caller, &task, &ctx, cancel, on_update);
        // Refused before it ran: the copy no one runs goes.
        if outcome.answer.is_err() && outcome.session.is_none() && copy.exists() {
            discard_copy(&copy);
        }
        outcome
    }
}

/// Remove the copy at `copy` made for a fork that did not run.
pub(super) fn discard_copy(copy: &Path) {
    if let Err(error) = std::fs::remove_file(copy) {
        log::warn!(
            "cannot remove the unused session copy {}: {error}",
            copy.display()
        );
    }
}

pub(super) struct Subagents {
    pub(super) active: ActiveSlot,
    /// The `[ai]` settings the panel was built with, until others are
    /// applied: where the session's connection sends its subagents.
    pub(super) settings: AiSettings,
    pub(super) dirs: AgentDirs,
    pub(super) web: Arc<Web>,
    pub(super) recall: Arc<RecallTool>,
    /// The panel's MCP servers: a subagent gets the tools of those connected
    /// when its task starts.
    pub(super) mcp: Arc<Connections>,
    pub(super) cwd: PathBuf,
    pub(super) project_root: PathBuf,
    /// Where a delegated task's session log goes: the panel's sessions;
    /// `None` keeps no log.
    pub(super) session_dir: Option<PathBuf>,
    pub(super) rules: PermissionRules,
    /// The session's live permission mode, which a delegated task runs in
    /// unless its definition names its own.
    pub(super) mode: termide_agent_core::ModeHandle,
    pub(super) max_tokens: Option<u64>,
    pub(super) reasoning: ThinkingLevel,
    pub(super) compaction: CompactionPolicy,
    /// What the subagent's model reads when a call is refused.
    pub(super) refusals: Refusals,
    /// The approved command hooks (`hooks.toml`), run around a delegate's
    /// calls as around the panel's own; `None` when none is configured.
    pub(super) hooks: Option<HooksFactory>,
}

/// The command hooks of `hooks.toml` the user approved, as a factory each
/// run builds its own from; `None` when none is configured. Read at every
/// run, so a hook approved meanwhile runs from the next one on, and a
/// project's not approved never does.
pub(super) fn command_hooks(
    dirs: &AgentDirs,
    approvals: &termide_agent_core::approvals::Approvals,
    cwd: &Path,
) -> Option<HooksFactory> {
    if dirs.hooks().is_empty() {
        return None;
    }
    let hook_cwd = cwd.to_path_buf();
    let dirs = dirs.clone();
    let approvals = approvals.clone();
    Some(Arc::new(move || {
        let (run, _) = approvals.split_hooks(dirs.hooks());
        Box::new(CommandHooks::new(run, hook_cwd.clone())) as Box<dyn termide_agent_core::Hooks>
    }) as HooksFactory)
}

/// The mode a subagent runs in: its own, else the delegating agent's. Plan
/// mode lets a delegation through only because the subagent cannot change
/// anything either, so it overrides the agent's own mode.
pub(super) fn subagent_mode(parent: Mode, own: Option<Mode>) -> Mode {
    match parent {
        Mode::Plan => Mode::Plan,
        parent => own.unwrap_or(parent),
    }
}

/// A subagent is stopped after this many model calls, unless its `AGENT.md`
/// names another number (`max_turns`): a check-in, not the end of the task —
/// its session keeps what it did, and the delegating agent may carry it on
/// (`start_session` `continue`).
pub(super) const SUBAGENT_MAX_TURNS: usize = 100;

/// How many times one delegated task is parked at a limit before it is given
/// up. The waits double between tries, so six of them already cover most of a
/// day; past that the limit is the task's answer, and the user hears it with
/// the reset named.
pub(super) const MAX_PARK_ATTEMPTS: u32 = 6;

/// Where a task delegated from a session runs.
#[derive(Debug, PartialEq)]
pub(super) enum SubagentTarget {
    /// termide's loop on the session's own model connection, under the model
    /// named in place of the session's, when one is.
    Session(Option<String>),
    /// termide's loop on another model connection, by name.
    Model(String, Connection),
    /// A session of its own of Claude Code on this connection, by name,
    /// calling termide's tools.
    Cli(String, Connection),
}

/// Where a task delegated from a session on `active` runs, `route` being
/// what [`AiSettings::route_of`] made of the agent's route: the connection
/// it names, under its model and reasoning level in place of the
/// connection's own, else the session's own — for a Claude Code session a
/// copy of Claude Code. Codex and Gemini CLI keep tools of their own and
/// run none: a session on one with nothing else named has nowhere to run
/// them, which the error says.
pub(super) fn subagent_target(
    settings: &AiSettings,
    active: &Active,
    route: &AgentRoute,
) -> Result<SubagentTarget, String> {
    let session = active.connection.as_str();
    let named = route.connection.as_str();
    let model = (!route.model.is_empty()).then(|| route.model.clone());
    // The route's model and reasoning level in place of the connection's own.
    let with_route = |connection: &Connection| Connection {
        model: model.clone().unwrap_or_else(|| connection.model.clone()),
        reasoning: if route.reasoning.is_empty() {
            connection.reasoning.clone()
        } else {
            route.reasoning.clone()
        },
        ..connection.clone()
    };
    if !named.is_empty() && named != session {
        // [`AiSettings::route_of`] let through only a connection that exists
        // and runs subagents.
        let Some(connection) = settings.connections.get(named) else {
            return Err(format!("no connection named {named}"));
        };
        if !connection.is_cli() {
            return Ok(SubagentTarget::Model(
                named.to_string(),
                with_route(connection),
            ));
        }
        if connection.runs_subagents() {
            return Ok(SubagentTarget::Cli(
                named.to_string(),
                with_route(connection),
            ));
        }
        return Err(format!(
            "the connection {named} is a CLI agent on tools of its own, which cannot run subagents"
        ));
    }
    if !termide_config::is_cli_provider(&active.kind) {
        return Ok(SubagentTarget::Session(model));
    }
    let own = settings
        .connections
        .get(session)
        .cloned()
        .unwrap_or_else(|| Connection {
            provider: active.kind.clone(),
            ..Connection::default()
        });
    if own.runs_subagents() {
        return Ok(SubagentTarget::Cli(session.to_string(), with_route(&own)));
    }
    Err(format!(
        "the connection {session} is a CLI agent on tools of its own, which cannot run \
         subagents; a model connection or a Claude Code one chosen under Subagents on its \
         settings page runs them"
    ))
}

/// Why a run ended without an answer, when its last reply says.
pub(super) fn run_error(messages: &[Message]) -> Option<String> {
    messages
        .iter()
        .rev()
        .find_map(|message| match message {
            Message::Assistant(assistant) => Some(assistant.error_message.clone()),
            _ => None,
        })
        .flatten()
}

/// A piece of a subagent's progress as the delegating call shows it.
enum Step {
    /// Something it said.
    Said(String),
    /// A tool it called, by the call's id: `· read src/main.rs`, marked `✗`
    /// once it fails.
    Call {
        id: String,
        line: String,
        failed: bool,
    },
}

/// The widest a subagent's call line gets before it is cut.
const SUBAGENT_CALL_CHARS: usize = 100;

/// A subagent's progress as the delegating call shows it: what it has said
/// and the tools it called so far, and its answer — the last text it said.
pub(super) struct SubagentReport {
    steps: Vec<Step>,
    pub(super) answer: Option<String>,
    pub(super) error: Option<String>,
    /// What stopped it, when its last reply says: a limit and the moment it
    /// resets, rather than the limit's text alone.
    failure: Option<Failure>,
    turns: usize,
    /// The model calls it may take before it is cut off.
    max_turns: usize,
    /// What its model calls spent so far.
    spent: Usage,
    /// The connection its model calls went to, named in what the delegating
    /// agent is told when the task stops: another is what gets past a limit.
    connection: String,
    /// The `start_session` call that handed the task over: the id the
    /// delegating agent carries it on by once it stops at its step limit.
    call: String,
}

impl SubagentReport {
    pub(super) fn new(max_turns: usize, connection: &str, call: &str) -> Self {
        Self {
            steps: Vec::new(),
            answer: None,
            error: None,
            failure: None,
            turns: 0,
            max_turns,
            spent: Usage::default(),
            connection: connection.to_string(),
            call: call.to_string(),
        }
    }

    /// Count one model call of the subagent's; `true` once it has taken
    /// more than it may.
    pub(super) fn turn(&mut self) -> bool {
        self.turns += 1;
        self.turns > self.max_turns
    }

    /// Note a finished message of the subagent's.
    pub(super) fn said(
        &mut self,
        message: &AssistantMessage,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) {
        self.spent.add(&message.usage);
        let text = message.plain_text();
        let text = text.trim();
        if text.is_empty() {
            self.error = message.error_message.clone();
            self.failure = message.classify_failure();
            return;
        }
        self.error = None;
        self.failure = None;
        self.steps.push(Step::Said(text.to_string()));
        self.answer = Some(text.to_string());
        on_update(ToolUpdate::Output(self.progress()));
    }

    /// Note a tool the subagent calls, in the directory `cwd`.
    pub(super) fn called(
        &mut self,
        call: &ToolCall,
        cwd: &Path,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) {
        let subject = termide_agent_core::subject_of(call, &ToolContext::new(cwd.to_path_buf()));
        let subject = subject.lines().next().unwrap_or("").trim();
        let mut line = if subject.is_empty() {
            format!("· {}", call.name)
        } else {
            format!("· {} {subject}", call.name)
        };
        if line.chars().count() > SUBAGENT_CALL_CHARS {
            line = line
                .chars()
                .take(SUBAGENT_CALL_CHARS - 1)
                .collect::<String>()
                + "…";
        }
        self.steps.push(Step::Call {
            id: call.id.clone(),
            line,
            failed: false,
        });
        on_update(ToolUpdate::Output(self.progress()));
    }

    /// Note how a call of the subagent's ended: a failed one is marked.
    pub(super) fn call_ended(
        &mut self,
        result: &termide_agent_core::ToolResultMessage,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) {
        if !result.is_error {
            return;
        }
        let mut marked = false;
        for step in &mut self.steps {
            if let Step::Call { id, failed, .. } = step {
                if *id == result.tool_call_id {
                    *failed = true;
                    marked = true;
                }
            }
        }
        if marked {
            on_update(ToolUpdate::Output(self.progress()));
        }
    }

    /// Its progress as text: what it said apart by blank lines, its calls
    /// one line each.
    fn progress(&self) -> String {
        let mut text = String::new();
        let mut after_call = false;
        for step in &self.steps {
            let (piece, call) = match step {
                Step::Said(said) => (said.clone(), false),
                Step::Call { line, failed, .. } => (
                    if *failed {
                        format!("{line} ✗")
                    } else {
                        line.clone()
                    },
                    true,
                ),
            };
            if !text.is_empty() {
                text.push_str(if call && after_call { "\n" } else { "\n\n" });
            }
            text.push_str(&piece);
            after_call = call;
        }
        text
    }

    /// Show, under what the subagent said, that its request waits for a
    /// free slot of its connection (`ahead` others before it), or no longer.
    pub(super) fn waiting(&self, ahead: Option<usize>, on_update: &mut dyn FnMut(ToolUpdate)) {
        let t = termide_i18n::t();
        let line = match ahead {
            None => None,
            Some(0) => Some(t.agent_queued().to_string()),
            Some(ahead) => Some(t.agent_queued_ahead_fmt(ahead)),
        };
        let progress = self.progress();
        let shown = match (line, progress.is_empty()) {
            (None, _) => progress,
            (Some(line), true) => format!("⏳ {line}"),
            (Some(line), false) => format!("{progress}\n\n⏳ {line}"),
        };
        on_update(ToolUpdate::Output(shown));
    }

    /// The delegating call's result.
    pub(super) fn into_outcome(mut self, stopped: bool) -> SubagentOutcome {
        let spent = self.spent;
        let failure = self.failure;
        let cut = (self.turns > self.max_turns).then(|| self.stopped_words());
        let answer = match (self.answer.take(), cut) {
            (Some(text), Some(cut)) => Ok(format!("{text}\n\n({cut})")),
            (Some(text), None) => Ok(text),
            (None, _) if stopped => Err("the subagent was stopped".into()),
            (None, Some(cut)) => Err(cut),
            (None, None) => Err(self.give_up(
                self.error
                    .as_deref()
                    .map_or_else(
                        || "the subagent produced no answer".to_string(),
                        |error| format!("the subagent failed: {error}"),
                    )
                    .as_str(),
            )),
        };
        SubagentOutcome {
            answer,
            spent,
            session: None,
            parked: false,
            failure: (!stopped).then_some(failure).flatten(),
        }
    }

    /// The delegating call's result when the user ended the task in its
    /// panel: what the delegate said so far with `why`, else `why` as the
    /// error.
    pub(super) fn ended_by_user(self, why: &str) -> SubagentOutcome {
        let answer = match self.answer {
            Some(text) => Ok(format!("{text}\n\n({why})")),
            None => Err(why.to_string()),
        };
        SubagentOutcome {
            answer,
            spent: self.spent,
            session: None,
            parked: false,
            failure: None,
        }
    }

    /// What the delegating agent reads when the task stopped at its step
    /// limit: not done, and not lost either — its session holds what it did,
    /// and `continue` carries it on there.
    fn stopped_words(&self) -> String {
        format!(
            "the subagent stopped after {} steps, before it finished; its session keeps all it \
             did. To carry it on from there, call `start_session` with `continue` set to {} and \
             a `prompt` saying what remains — or finish the work yourself",
            self.max_turns, self.call
        )
    }

    /// What the delegating agent reads when the task ends without an answer:
    /// the failure's own words, then where it stopped and what can still be
    /// done. A limit's text alone is worth nothing there — the agent repeats
    /// it to the user and stops — so the connection it stopped on and the
    /// moment its limit resets go with it: another connection, or the same one
    /// after that moment, is what gets the task done.
    fn give_up(&self, why: &str) -> String {
        let Some(failure) = self.failure else {
            return why.to_string();
        };
        let mut text = format!("{why} (connection {conn}", conn = self.connection);
        if let Some(at) = failure.resets_at {
            text.push_str(&format!(", resets {}", termide_panel_agent::clock(at)));
        }
        text.push_str(if failure.kind.passes() {
            "; the task was not carried on — re-issue it, or switch the connection"
        } else {
            "; repeating it as it is changes nothing"
        });
        text.push(')');
        text
    }
}

/// The moment a parked task goes again: the reset its limit named, or a
/// backoff that grows with the tries it has made.
pub(super) fn wake_at(failure: &Failure, attempts: u32, now: u64) -> u64 {
    failure
        .retry_delay(attempts, now)
        .map_or(now, |delay| now + delay.as_secs())
}

/// What the delegating agent is told when its delegate's task is parked at a
/// limit: not a failure, and not an answer either — the task waits, and its
/// answer arrives later as a message of its own.
pub(super) fn parked_words(agent: &str, failure: &Failure, connection: &str, wake: u64) -> String {
    let limit = match failure.kind {
        FailureKind::QuotaExhausted => "usage limit",
        FailureKind::RateLimited => "rate limit",
        _ => "temporary failure",
    };
    let waits = match failure.resets_at {
        Some(at) => format!("until {limit} resets {}", termide_panel_agent::clock(at)),
        None => format!(
            "and goes again after a wait that grows ({})",
            termide_panel_agent::clock(wake)
        ),
    };
    format!(
        "{agent} stopped on a {limit} of connection \"{connection}\" and is parked {waits}; \
         it goes again by itself then, at once if you switch the connection or ask its row to. \
         Its answer will reach you as a message of its own. Do not re-issue this task."
    )
}
