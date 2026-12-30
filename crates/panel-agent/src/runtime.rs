//! Building the agent behind the panel: the session it opens or resumes,
//! the agent profile and model it runs with, and the runtime that drives it.

use std::collections::BTreeSet;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};

use termide_agent_core::{
    permission_channel, question_channel, suggestion_channel, Agent, AgentRuntime, Backend,
    BackendSetup, CancelToken, ChainedHooks, CheckpointHooks, CheckpointStore, ChoiceCell,
    CompactionPolicy, CompactionPrompts, ForkSource, GoalPrompt, HandoffPrompt, HistoryStep, Hooks,
    HostTools, LoggedMessage, LoopPrompt, Message, Mode, ModeHandle, ModelInfo, ModelSpec,
    PermissionEnvelope, PermissionHooks, PermissionRules, PersistRule, PlanGuard, PlanPrompt,
    Provider, QuestionEnvelope, Refusals, ReviewerSetup, Session, ShellRunner, SideModels,
    SkillInfo, SuggestionEnvelope, TerminalSessions, Timing, ToolContext, ToolRegistry,
    MODEL_OPTION, THOUGHT_LEVEL_OPTION,
};

use crate::toolset::ToolsetGuard;
use crate::toolset_state::Blocked;
use crate::{
    transcript, AgentCatalog, AgentProfile, BackendFactory, FoldMode, HooksFactory, Item,
    NoticeKind, PersistFn, Transcript,
};

/// Start a background `list_models` call, returning the receiver to poll from
/// `tick()`. Used both by the model picker and the silent context-window probe.
pub(crate) fn spawn_model_list(
    provider: Arc<dyn Provider>,
) -> Receiver<Result<Vec<ModelInfo>, String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(provider.list_models());
    });
    rx
}

/// The checkpoint store of `session`, under the session directory.
pub(crate) fn checkpoint_store(
    session_dir: Option<&std::path::Path>,
    session: Option<&Session>,
) -> Option<Arc<Mutex<CheckpointStore>>> {
    let dir = session_dir?;
    let session = session?;
    Some(Arc::new(Mutex::new(CheckpointStore::for_session(
        dir,
        session.id(),
    ))))
}

/// Create a session log in `dir` and record the model it starts on, so a
/// later resume comes back on the same model.
pub(crate) fn start_session(
    dir: Option<&std::path::Path>,
    cwd: &std::path::Path,
    connection: &str,
    provider: &str,
    model: &ModelSpec,
    agent: &str,
) -> Option<Session> {
    let mut session = match Session::create_exclusive(dir?, cwd) {
        Ok(session) => session,
        Err(error) => {
            log::warn!("cannot start an agent session log: {error}");
            return None;
        }
    };
    // The connection first: a reopened session goes back to it, and the
    // model after it is that connection's.
    if !connection.is_empty() {
        if let Err(error) = session.append_connection_change(connection) {
            log::warn!("agent session write failed: {error}");
        }
    }
    if let Err(error) = session.append_model_change(provider, &model.id, Some(model.context_window))
    {
        log::warn!("agent session write failed: {error}");
    }
    if let Err(error) = session.append_agent_change(agent) {
        log::warn!("agent session write failed: {error}");
    }
    Some(session)
}

/// What `session` switched off, and the profile to run it with when that
/// differs from what is running: another agent than `current`, or another
/// set switched off than `built_without` (what the running profile was built
/// without). `None` keeps the running profile. A session that recorded no
/// set takes `inherited`.
pub(crate) fn session_agent(
    catalog: &dyn AgentCatalog,
    current: &str,
    built_without: &BTreeSet<String>,
    inherited: &BTreeSet<String>,
    session: Option<&Session>,
) -> (BTreeSet<String>, Option<(String, AgentProfile)>) {
    let off: BTreeSet<String> = session
        .and_then(Session::current_toolset)
        .map_or_else(|| inherited.clone(), |set| set.into_iter().collect());
    let recorded = session
        .and_then(Session::current_agent)
        .filter(|name| name != current);
    if recorded.is_none() && off == *built_without {
        return (off, None);
    }
    let name = recorded.unwrap_or_else(|| current.to_string());
    match catalog.resolve_without(&name, &off) {
        Some(profile) => (off, Some((name, profile))),
        None => {
            log::warn!("session ran as agent {name}, which no longer exists; using {current}");
            (off, None)
        }
    }
}

/// The configured model with the id and context window `session` last ran
/// on, when it recorded them: a resumed conversation continues on its own
/// model.
pub(crate) fn session_model(configured: &ModelSpec, session: Option<&Session>) -> ModelSpec {
    let mut model = match session.and_then(Session::current_model) {
        Some(recorded) if !recorded.id.is_empty() => ModelSpec {
            id: recorded.id,
            context_window: recorded.context_window.unwrap_or(configured.context_window),
            ..configured.clone()
        },
        _ => configured.clone(),
    };
    // A reasoning level picked in this session (the status-bar chip)
    // outlives a resume, overriding the configured default.
    if let Some(level) = session.and_then(Session::current_thinking) {
        model.thinking = level;
    }
    model
}

/// The model to pre-select on an external agent when the session picked
/// none: the one the configuration names — `[ai].model` of a CLI provider,
/// or `model` in the agent's `AGENT.md`. An id the agent does not offer (a
/// wire-protocol endpoint's model) is left alone when the choices apply.
pub(crate) fn preferred_acp_model(model: &ModelSpec) -> Option<String> {
    (!model.id.is_empty()).then(|| model.id.clone())
}

/// The settings to ask an external agent for once it states its own: those
/// the session picked for it, the `preferred` model first when the session
/// picked none, and the connection's `reasoning` level, under
/// [`THOUGHT_LEVEL_OPTION`], which a level the session picked wins over
/// once the agent tells which of its settings that is. Nothing for the
/// built-in loop.
pub(crate) fn acp_choices(
    external: bool,
    preferred: Option<String>,
    reasoning: &str,
    session: Option<&Session>,
) -> Vec<(String, String)> {
    if !external {
        return Vec::new();
    }
    let mut choices = session.map(Session::agent_options).unwrap_or_default();
    if let Some(model) = preferred {
        if !choices.iter().any(|(id, _)| id == MODEL_OPTION) {
            choices.insert(0, (MODEL_OPTION.to_string(), model));
        }
    }
    let reasoning = reasoning.trim();
    if !reasoning.is_empty() {
        choices.push((THOUGHT_LEVEL_OPTION.to_string(), reasoning.to_string()));
    }
    choices
}

/// What [`spawn_runtime`] hands back.
pub(crate) struct Spawned {
    pub(crate) runtime: Box<dyn Backend>,
    pub(crate) permission_rx: Receiver<PermissionEnvelope>,
    pub(crate) question_rx: Receiver<QuestionEnvelope>,
    /// Commands the `suggest_command` tool offers, awaiting the user's card.
    pub(crate) suggestion_rx: Receiver<SuggestionEnvelope>,
    pub(crate) transcript: Transcript,
    pub(crate) mode: ModeHandle,
    pub(crate) external: bool,
    pub(crate) handed: HandedDown,
}

/// What a delegate carried on after its call is held to, as the calls of the
/// panel's agent hold the ones they start: the guards of the panel's session,
/// its user to ask, and the session itself, whose user's words the reviewer
/// judges the delegate's calls by.
#[derive(Debug, Clone, Default)]
pub struct HandedDown {
    pub inherited: Option<termide_agent_core::InheritedHooks>,
    pub asker: Option<termide_agent_core::UserAsker>,
    pub session: Option<termide_agent_core::SessionView>,
}

/// The configuration every agent a panel spawns runs with, the same from one
/// spawn to the next: the `system/` texts, the compaction policy, the hooks
/// and the ways to the shell and the terminals.
pub(crate) struct RuntimeConfig {
    pub(crate) compaction: CompactionPolicy,
    pub(crate) compaction_prompts: CompactionPrompts,
    pub(crate) plan_prompt: PlanPrompt,
    /// The goal-judge texts, kept so `/goal` can start a judge call; passed to
    /// the agent so the judge prompt comes from the `system/` files.
    pub(crate) goal_prompt: GoalPrompt,
    /// The handoff-brief texts, passed to the agent for `/handoff`.
    pub(crate) handoff_prompt: HandoffPrompt,
    /// The nudge after a looped call, passed to each agent spawned.
    pub(crate) loop_prompt: LoopPrompt,
    /// The refusal texts every agent the panel spawns uses.
    pub(crate) refusals: Refusals,
    /// Where "allow always" rules go; `None` keeps them in memory only.
    pub(crate) persist_rule: Option<PersistFn>,
    /// Builds the hooks that run before the permission rules.
    pub(crate) hooks: Option<HooksFactory>,
    /// How a hand-run command and a confirmed card reach the shell; `None`
    /// refuses both.
    pub(crate) shell_run: Option<ShellRunner>,
    /// The agent sessions' terminals; the session's end with it here.
    pub(crate) terminals: Option<Arc<dyn TerminalSessions>>,
}

/// What one spawn of [`spawn_runtime`] runs on, beside the panel's
/// [`RuntimeConfig`].
pub(crate) struct SpawnRequest<'a> {
    pub(crate) provider: &'a Arc<dyn Provider>,
    pub(crate) tools: &'a ToolRegistry,
    pub(crate) model: &'a ModelSpec,
    pub(crate) cwd: &'a std::path::Path,
    pub(crate) system_prompt: &'a str,
    pub(crate) rules: PermissionRules,
    pub(crate) reviewer: &'a ReviewerSetup,
    pub(crate) side_models: &'a SideModels,
    pub(crate) backend: Option<&'a BackendFactory>,
    pub(crate) checkpoints: Option<Arc<Mutex<CheckpointStore>>>,
    pub(crate) fold: FoldMode,
    pub(crate) session: Option<&'a Session>,
    pub(crate) blocked: &'a Blocked,
    pub(crate) skills: Vec<SkillInfo>,
    pub(crate) panel: u64,
    pub(crate) fork: Option<ForkSource>,
}

/// Spawn the agent — the built-in loop on a worker thread, or the external
/// agent `backend` makes — with its permission channel, a transcript
/// mirroring `session`'s history and the live mode handle. An external agent
/// that cannot start is reported in the transcript and the built-in loop
/// runs instead.
pub(crate) fn spawn_runtime(config: &RuntimeConfig, request: SpawnRequest<'_>) -> Spawned {
    let RuntimeConfig {
        compaction,
        compaction_prompts,
        plan_prompt,
        goal_prompt,
        handoff_prompt,
        loop_prompt,
        refusals,
        persist_rule,
        hooks: extra_hooks,
        shell_run,
        terminals,
    } = config;
    let compaction = *compaction;
    let persist_rule = persist_rule.clone();
    let extra_hooks = extra_hooks.as_ref();
    let shell_run = shell_run.clone();
    let terminals = terminals.as_ref();
    let SpawnRequest {
        provider,
        tools,
        model,
        cwd,
        system_prompt,
        rules,
        reviewer,
        side_models,
        backend,
        checkpoints,
        fold,
        session,
        blocked,
        skills,
        panel,
        fork,
    } = request;
    let cancel = CancelToken::new();
    let (prompter, permission_rx) = permission_channel(cancel.clone());
    // The `question` tool asks through this, from the built-in loop or from
    // an external agent served termide's tools.
    let (asker, question_rx) = question_channel(cancel.clone());
    // The `suggest_command` tool offers commands through this, and waits for
    // the card; it reaches an external agent the same way.
    let (suggester, suggestion_rx) = suggestion_channel(cancel.clone());
    // An external backend gets the prompt without plan mode's instructions:
    // one that fixes it for the session is told them as notes instead.
    let backend_prompt = system_prompt.to_string();
    let system_prompt = if rules.mode == Mode::Plan {
        plan_prompt.apply(system_prompt)
    } else {
        system_prompt.to_string()
    };
    let system_prompt = system_prompt.as_str();
    // The external backend, if one is used, is handed the same rules so its
    // permission requests get the built-in agent's treatment (read-only
    // commands and matching rules pass without a prompt).
    let backend_rules = rules.clone();
    // The delegates of the panel's `start_session` calls ask its user on the same
    // channel, on cards headed with their names.
    let delegate_prompter = prompter.clone();
    // The loop's reviewer reads its model from here, which a switch of
    // connection in the middle of a run changes with the loop's own.
    let reviewer_cell = ChoiceCell::new(reviewer.model.clone());
    let mut hooks = PermissionHooks::new(rules, Box::new(prompter))
        .with_classifier(Box::new(
            reviewer
                .classifier(cancel.clone())
                .with_cell(reviewer_cell.clone()),
        ))
        .with_refusals(refusals.clone());
    let mode = hooks.mode_handle();
    if let Some(persist) = &persist_rule {
        hooks = hooks.with_persist(persist_hook(persist));
    }
    // The chain every call of termide's tools runs through, before the
    // permission decision: what the session switched off goes first, refused
    // whatever else would allow it; then plan mode's guard, so nothing — not
    // even a hook's approval — changes a file while it is on; then the
    // checkpoint recorder, so no call that runs is missed; then the command
    // hooks, which may block or approve before anyone is asked, and whose
    // rewritten arguments are what the rules then judge.
    let guards = |checkpoints: Option<Arc<Mutex<CheckpointStore>>>| {
        let mut chain: Vec<Box<dyn Hooks>> = vec![
            Box::new(ToolsetGuard {
                blocked: Arc::clone(blocked),
            }),
            Box::new(PlanGuard::new(mode.clone()).with_refusals(refusals)),
            // A change on a file another panel changed since this one read
            // it waits for a read, before anyone is asked about it.
            Box::new(termide_agent_core::ConflictGuard::new()),
            // What a language server found once an edit had answered.
            Box::new(termide_agent_core::LateResults::new()),
        ];
        if let Some(store) = checkpoints {
            chain.push(Box::new(CheckpointHooks::new(store)));
        }
        if let Some(factory) = extra_hooks {
            chain.push(factory());
        }
        chain
    };

    let inherited = {
        // A delegate is held to what the session switched off, and what it
        // changes is kept for the panel's `/undo`, as the panel's own calls.
        let blocked = Arc::clone(blocked);
        let checkpoints = checkpoints.clone();
        termide_agent_core::InheritedHooks(Arc::new(move || {
            let mut hooks: Vec<Box<dyn Hooks>> = vec![Box::new(ToolsetGuard {
                blocked: Arc::clone(&blocked),
            })];
            if let Some(store) = &checkpoints {
                hooks.push(Box::new(CheckpointHooks::new(Arc::clone(store))));
            }
            hooks
        }))
    };
    let handed = HandedDown {
        inherited: Some(inherited.clone()),
        asker: Some(asker.clone()),
        session: None,
    };

    let mut transcript = Transcript::default();
    transcript.set_fold(fold);
    if let Some(session) = session {
        push_steps(
            &mut transcript,
            &session.history_with_times(compaction_prompts),
        );
    }
    let messages: Vec<Message> = session
        .map(|s| s.context_messages_with(compaction_prompts))
        .unwrap_or_default();

    if let Some(factory) = backend {
        // The external agent gets its own prompter on a channel of its own,
        // and the same rules, so it builds permission hooks that decide its
        // requests exactly as the built-in agent's do.
        let (external_prompter, external_rx) = permission_channel(cancel.clone());
        // termide's tools, for an agent that calls them in place of its own:
        // each call runs through the built-in loop's chain, asking on the
        // same channel under the same live mode.
        let mut host_permissions =
            PermissionHooks::new(backend_rules.clone(), Box::new(external_prompter.clone()))
                .with_mode_handle(mode.clone())
                .with_classifier(Box::new(reviewer.classifier(cancel.clone())))
                .with_refusals(refusals.clone());
        if let Some(persist) = &persist_rule {
            host_permissions = host_permissions.with_persist(persist_hook(persist));
        }
        let mut host_chain = guards(checkpoints.clone());
        host_chain.push(Box::new(host_permissions));
        // The conversation goes on in the agent's own session when it
        // still holds it, else the agent is told a recap of it. One with
        // nothing said yet opens anew, on the tools and prompt of now.
        let resume = session
            .filter(|_| !messages.is_empty())
            .and_then(Session::external_session);
        let resume_none = resume.is_none();
        match factory(BackendSetup {
            cwd: cwd.to_path_buf(),
            prompter: external_prompter.clone(),
            cancel: cancel.clone(),
            rules: backend_rules,
            persist: persist_rule.as_ref().map(persist_hook),
            mode: mode.clone(),
            system_prompt: backend_prompt,
            plan: plan_prompt.clone(),
            plan_seen: session.is_some_and(|s| s.had_mode(Mode::Plan)),
            goal: goal_prompt.clone(),
            handoff: handoff_prompt.clone(),
            reviewer: reviewer.clone(),
            host_tools: Some(HostTools {
                tools: tools.clone(),
                hooks: Box::new(ChainedHooks::new(host_chain)),
                context: ToolContext {
                    asker: Some(asker.clone()),
                    prompter: Some(external_prompter),
                    inherited: Some(inherited.clone()),
                    suggester: Some(suggester.clone()),
                    shell_run: shell_run.clone(),
                    panel: Some(panel),
                    ..ToolContext::new(cwd)
                },
                skills,
                session_id: session.map(|s| s.id().to_string()),
            }),
            resume,
            // A fork's copy, which holds no session of its own yet, branches
            // off the one its source runs on.
            fork: fork.filter(|_| resume_none),
            history: messages.clone(),
        }) {
            Ok(runtime) => {
                return Spawned {
                    runtime,
                    permission_rx: external_rx,
                    question_rx,
                    suggestion_rx,
                    transcript,
                    mode,
                    external: true,
                    handed,
                };
            }
            Err(error) => transcript.push(Item::Notice {
                text: termide_i18n::t().agent_notice_external_failed_fmt(&error.to_string()),
                kind: NoticeKind::Error,
            }),
        }
    }

    let mut agent = Agent::new(
        Arc::clone(provider),
        tools.clone(),
        model.clone(),
        cwd.to_path_buf(),
    )
    .with_system_prompt(system_prompt)
    .with_compaction(compaction)
    .with_compaction_prompts(compaction_prompts.clone())
    .with_goal_prompt(goal_prompt.clone())
    .with_handoff_prompt(handoff_prompt.clone())
    .with_side_models(side_models.clone())
    .with_reviewer_cell(reviewer_cell)
    .with_loop_prompt(loop_prompt.clone())
    .with_messages(messages)
    .with_session_id(session.map(|s| s.id().to_string()))
    .with_panel(panel)
    .with_asker(asker)
    .with_prompter(delegate_prompter)
    .with_suggester(suggester)
    .with_inherited_hooks(inherited);
    if let Some(run) = shell_run {
        // A command the user confirms on the card runs through this, in the
        // middle of the call that asked.
        agent = agent.with_shell_run(run);
    }
    // The agent hears of its unfinished checklist at each model call.
    agent = agent.with_context_note(termide_agent_core::checklist::context_note());
    if let Some(terminals) = terminals {
        // The agent hears of its open terminal sessions at each model call.
        agent = agent.with_context_note(termide_agent_core::terminals::context_note(Arc::clone(
            terminals,
        )));
    }
    let mut chain = guards(checkpoints);
    chain.push(Box::new(hooks));
    let hooks: Box<dyn Hooks> = Box::new(ChainedHooks::new(chain));
    let runtime = AgentRuntime::spawn_with_cancel(agent, hooks, cancel);
    Spawned {
        runtime: Box::new(runtime),
        permission_rx,
        question_rx,
        suggestion_rx,
        transcript,
        mode,
        external: false,
        handed,
    }
}

/// The notice a compaction leaves in the transcript, live and on reopen.
pub(crate) fn compacted_notice(tokens_before: u64, kept: usize) -> String {
    // Nothing kept verbatim, as with an external agent: the summary is all
    // that stands for the history.
    if kept == 0 {
        termide_i18n::t().agent_notice_compacted_summary_fmt(tokens_before)
    } else {
        termide_i18n::t().agent_notice_compacted_fmt(tokens_before, kept)
    }
}

/// The notice a fitting leaves in the transcript, live and on reopen.
pub(crate) fn fitted_notice(tokens_before: u64, tokens_after: u64) -> String {
    termide_i18n::t().agent_notice_fitted_fmt(tokens_before, tokens_after)
}

/// Mirror a reopened session's branch into the transcript as the live run
/// showed it: every block, those a compaction took out of the context
/// included, with the compaction's notice where it happened.
pub(crate) fn push_steps(transcript: &mut Transcript, steps: &[HistoryStep]) {
    for step in steps {
        match step {
            HistoryStep::Message(logged) => push_history(transcript, logged),
            HistoryStep::Compacted {
                tokens_before,
                kept,
            } => transcript.push(Item::Notice {
                text: compacted_notice(*tokens_before, *kept),
                kind: NoticeKind::Info,
            }),
            HistoryStep::Fitted {
                tokens_before,
                tokens_after,
            } => transcript.push(Item::Notice {
                text: fitted_notice(*tokens_before, *tokens_after),
                kind: NoticeKind::Info,
            }),
        }
    }
}

/// Mirror a session's message into transcript items when a session is
/// reopened. The log's timestamp restores when each block was written; its
/// recorded timing, with the turn's own token usage, restores the `⏫`/`✍️`
/// cost and a tool's `🕒` duration, as the live run showed them.
pub(crate) fn push_history(transcript: &mut Transcript, logged: &LoggedMessage) {
    let at = hms_from_millis(logged.timestamp);
    match &logged.message {
        // A command the user ran is the shell call block it was; a template
        // or skill expansion heads with its `/name`.
        Message::User(user) => {
            let duration_ms = match logged.timing {
                Some(Timing::Tool { duration_ms, .. }) => Some(duration_ms),
                _ => None,
            };
            transcript.push(transcript::user_item(user, at, duration_ms));
        }
        Message::Assistant(assistant) => {
            let cost = match logged.timing {
                Some(Timing::Turn { prefill_ms, gen_ms }) => Some(transcript::Cost {
                    prefill_ms,
                    gen_ms,
                    input: assistant.usage.input,
                    output: assistant.usage.output,
                }),
                _ => None,
            };
            // Reasoning is restored as its own block above the tools and answer.
            // When it is present it carries the turn's cost, and the answer is
            // left with its time alone, matching a live turn.
            let thinking = assistant.thinking_text();
            let has_thinking = !thinking.trim().is_empty();
            if has_thinking {
                transcript.push(Item::Thinking {
                    text: thinking,
                    streaming: false,
                    at: at.clone(),
                    cost,
                });
            }
            for call in assistant.tool_calls() {
                transcript.push(Item::Tool {
                    call: call.clone(),
                    result: None,
                    live: None,
                    at: at.clone(),
                    duration_ms: None,
                    waited_ms: None,
                    waiting: false,
                });
            }
            // The answer keeps its wall-clock time; skip an empty answer block
            // when the reasoning already stands for the turn (a tool-only turn),
            // so no phantom block is left behind.
            let answer = assistant.plain_text();
            let error = transcript::shown_error(assistant);
            if !answer.trim().is_empty() || !has_thinking || error.is_some() {
                transcript.push(Item::Assistant {
                    text: answer,
                    streaming: false,
                    error,
                    at,
                    cost: if has_thinking { None } else { cost },
                    run_ms: None,
                });
            }
        }
        Message::ToolResult(result) => {
            let id = result.tool_call_id.clone();
            let (elapsed, wait) = match logged.timing {
                Some(Timing::Tool {
                    duration_ms,
                    waited_ms,
                }) => (Some(duration_ms), waited_ms),
                _ => (None, None),
            };
            transcript.with_tool(&id, |item| {
                if let Item::Tool {
                    result: slot,
                    at: tool_at,
                    duration_ms,
                    waited_ms,
                    ..
                } = item
                {
                    *slot = Some(result.clone());
                    *tool_at = at;
                    *duration_ms = elapsed;
                    *waited_ms = wait;
                }
            });
        }
    }
}

/// Format an epoch-millis timestamp as the local `YYYY-MM-DD HH:MM`, how a
/// list of sessions dates each one by its last change. The AI menu's session
/// rows use it too, so both lists read the same date.
pub fn local_minute(ms: u64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(ms as i64) {
        chrono::offset::LocalResult::Single(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        _ => termide_agent_core::civil_date(ms),
    }
}

/// Format an epoch-millis timestamp as the local `HH:MM:SS`, matching
/// [`now_hms`] so restored blocks read the same as live ones.
pub(crate) fn hms_from_millis(ms: u64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(ms as i64) {
        chrono::offset::LocalResult::Single(dt) => dt.format("%H:%M:%S").to_string(),
        _ => String::new(),
    }
}

/// The permission hooks' handle on the panel's `persist`.
fn persist_hook(persist: &PersistFn) -> PersistRule {
    let persist = Arc::clone(persist);
    Box::new(move |tool, pattern, decision, scope| persist(tool, pattern, decision, scope))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The connection's level goes after the model, under the marker the
    /// ACP runtime resolves; an empty one asks nothing, the built-in loop nothing.
    #[test]
    fn the_connections_reasoning_level_is_asked_of_an_external_agent() {
        let pair = |id: &str, value: &str| (id.to_string(), value.to_string());
        assert_eq!(
            acp_choices(true, Some("opus".into()), " high ", None),
            [
                pair(MODEL_OPTION, "opus"),
                pair(THOUGHT_LEVEL_OPTION, "high")
            ]
        );
        assert_eq!(acp_choices(true, None, "", None), []);
        assert_eq!(acp_choices(false, Some("opus".into()), "high", None), []);
    }
}
