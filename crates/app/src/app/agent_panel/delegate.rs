//! One delegated run, on the built-in loop or on a CLI agent.

use std::sync::Arc;

use anyhow::Result;
use termide_agent_acp::AcpRuntime;
use termide_agent_core::{
    permission_channel, Agent, AgentEvent, AutoDenyPrompter, BackendSetup, CancelToken,
    ChainedHooks, HostTools, IntentLog, Message, MessageOrigin, ModeHandle, ModelSpec, OriginKind,
    PermissionHooks, PlanGuard, RwLockExt, Session, SessionParent, StreamEvent, ToolContext,
    ToolUpdate, UserMessage,
};
use termide_agent_tools::{SubagentOutcome, SubagentTask};
use termide_config::{AgentRoute, AiSettings};

use super::cli_drive::{CliDrive, CliSubagent, CLI_SUBAGENT_POLL};
use super::connections::{applied_ai_settings, resolve_model, reviewer_setup};
use super::delegate_log::{DelegateLog, DelegateRun};
use super::panel_tasks::{noting, register_live};
use super::providers::{cli_acp_config, connection_provider};
use super::routing::{choice_of_logged, logged_route};
use super::steps::StepBudget;
use super::subagents::{
    discard_copy, run_error, subagent_mode, subagent_target, SubagentReport, SubagentTarget,
    Subagents, SUBAGENT_MAX_TURNS,
};
use super::terminals;

impl Subagents {
    /// Run the task; an error is one that came before anything was spent. A
    /// fork's copy that never ran goes with it.
    pub(super) fn delegate(
        &self,
        caller: &str,
        task: &SubagentTask,
        ctx: &ToolContext,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> Result<SubagentOutcome, String> {
        let ran = self.run_delegate(caller, task, ctx, cancel, on_update);
        if ran.is_err() && task.fork.is_some() {
            if let Some(copy) = ctx.resume.as_deref().filter(|copy| copy.exists()) {
                discard_copy(copy);
            }
        }
        ran
    }

    fn run_delegate(
        &self,
        caller: &str,
        task: &SubagentTask,
        ctx: &ToolContext,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> Result<SubagentOutcome, String> {
        let name = task.agent;
        let definition = self.dirs.agent(name);
        // What the delegate wants to know goes to the user its parent's
        // panel asks, headed with the delegate's name.
        let asker = ctx
            .asker
            .as_ref()
            .map(|asker| asker.for_delegate(name).for_task(task.call));
        let (tools, skills, system_prompt) = self.toolset(name, &definition, asker.is_some());
        let steps = StepBudget::new(definition.spec.max_turns.unwrap_or(SUBAGENT_MAX_TURNS));

        let active = self.active.read_ok().clone();
        let settings = applied_ai_settings(&self.settings);
        // The session's connection says who reviews, wherever the task runs.
        let reviewer = reviewer_setup(&settings, &self.dirs, &active.connection);
        // A meter of its own: what its reviewer spends counts in the task,
        // and in its log, not in the panel's own reviews.
        let reviews = reviewer.spent.clone();

        let mut rules = self.rules.clone();
        rules.mode = subagent_mode(self.mode.get(), definition.spec.mode);
        // Live, as the panel's own: a switch of the panel's mode during the
        // task reaches it, and the panel's plan mode overrides its own.
        let mode = ModeHandle::following(&self.mode, definition.spec.mode);
        let plan_guard = PlanGuard::new(mode.clone()).with_refusals(&self.refusals);
        // Stops a run that will not stop itself; the parent's cancel stops
        // it too.
        let budget = CancelToken::new();
        // What the rules do not settle goes to the user of its parent's
        // panel, on a card headed with its name; with no one there it is
        // refused with a reason the model reads.
        // Its cards end with its own run, not the panel's: a stop of the
        // panel's run reaches a task the run waits on through `cancel`, which
        // ends its budget, and leaves one handed over in the background — or
        // moved there when the user wrote — with its cards up.
        let prompter = ctx.prompter.as_ref().map(|prompter| {
            prompter
                .for_delegate(name, budget.clone())
                .for_task(task.call)
                .detached()
        });
        let asker = asker.map(|asker| asker.detached(budget.clone()));
        let asks: Box<dyn termide_agent_core::PermissionPrompter> = match &prompter {
            Some(prompter) => Box::new(prompter.clone()),
            None => Box::new(AutoDenyPrompter::new(
                self.refusals.unattended_subagent.clone(),
            )),
        };
        let permissions = PermissionHooks::new(rules.clone(), asks)
            .with_mode_handle(mode.clone())
            .with_classifier(Box::new(reviewer.classifier(budget.clone())))
            .with_refusals(self.refusals.clone());
        // The guard goes first, as in the panel's own chain: in plan mode a
        // session answer must not let a change through.
        // A delegate's reads and changes count as its parent panel's: a
        // change on a file another panel changed since waits for a read.
        // The command hooks run around its calls as around the panel's: a
        // hook that refuses a call is not got around by delegating it.
        // So do the guards of its panel's run: what the session switched off
        // stays off, and its changes are kept for the panel's `/undo`.
        let mut chain: Vec<Box<dyn termide_agent_core::Hooks>> = vec![
            Box::new(plan_guard),
            Box::new(termide_agent_core::ConflictGuard::new()),
            Box::new(termide_agent_core::LateResults::new()),
        ];
        if let Some(inherited) = &ctx.inherited {
            chain.extend(inherited.build());
        }
        if let Some(factory) = &self.hooks {
            chain.push(factory());
        }
        chain.push(Box::new(permissions));

        // The task reaches the delegate as its parent's words, never the
        // user's, and its log names where it came from.
        let parent_session = ctx.session.as_ref().and_then(|session| session.id.clone());
        let kind = if task.fork.is_some() {
            OriginKind::Fork
        } else {
            OriginKind::Task
        };
        let message = UserMessage::text(steps.task_text(task.prompt)).with_origin(MessageOrigin {
            session: parent_session.clone().unwrap_or_default(),
            agent: caller.to_string(),
            kind,
            panel: ctx.panel,
            hops: 0,
        });
        let lineage = SessionParent {
            session: parent_session,
            agent: caller.to_string(),
            call: task.call.to_string(),
            silent: !task.report,
        };

        let intent = ctx
            .session
            .as_ref()
            .map(|session| IntentLog::delegated(&session.intent))
            .unwrap_or_default();
        // A task carried on runs out of the log it already made: what it did
        // stands there, and the run goes on from where it stopped, in the
        // directory it worked in then. It holds the log as a panel does: a
        // log open in a panel, or in another termide, is not run twice.
        let resumed = match ctx.resume.as_ref() {
            Some(path) => Some(Session::open_exclusive(path).map_err(|error| {
                format!("cannot carry the task on from {}: {error}", path.display())
            })?),
            None => None,
        };
        // Its list went from memory when it stopped, and the note that
        // reminds the agent of it reads it there.
        if let Some(session) = resumed.as_ref() {
            termide_agent_core::checklist::remember(session.id(), &session.own_checklist());
        }
        // A copy of the delegating session — just made, or carried on — runs
        // on that session's model: the conversation it holds is that model's,
        // and what the provider cached of it serves the copy too.
        let forked = task.fork.is_some()
            || resumed
                .as_ref()
                .is_some_and(|session| session.header().copied.unwrap_or(0) > 0);
        if forked {
            if definition.spec.acp.is_some() {
                return Err("an external agent's session cannot run out of sight".into());
            }
            if termide_config::is_cli_provider(&active.kind) {
                return Err("a CLI agent's session cannot run out of sight".into());
            }
        }
        // An external agent runs its own program, whatever the session's
        // connection: out of sight as a Claude Code copy does, asking the
        // user of its parent's panel what its rules leave open. Carried on,
        // it goes on in its own session of the agent's, from its log.
        if let Some(config) = definition.spec.acp.clone() {
            let log = match resumed {
                Some(session) => DelegateLog::resume(session),
                None => DelegateLog::start(
                    self.session_dir.as_deref(),
                    &self.cwd,
                    lineage,
                    &DelegateRun {
                        connection: name,
                        provider: termide_agent_core::ACP_PROVIDER,
                        model: "",
                        context_window: None,
                        agent: name,
                        route: None,
                    },
                ),
            };
            let run = CliSubagent {
                name: name.to_string(),
                connection: active.connection.clone(),
                reviewer,
                config,
                model: String::new(),
                reasoning: String::new(),
                system_prompt,
                // It drives its own tools, as in a panel.
                tools,
                skills,
                hooks: steps.noted_in_results(chain),
                steps,
                rules,
                mode,
                asker,
                prompter,
                panel: ctx.panel,
                follows_panel: true,
            };
            return self.run_cli(run, message, log, &budget, cancel, caller, task, on_update);
        }

        // A task runs where its agent is routed, or where the user agreed
        // for this one, which its log keeps for when it is carried on; a
        // copy runs where its conversation did.
        let agreed = task.route.clone().or_else(|| {
            let logged = resumed.as_ref()?.header().route.as_ref()?;
            Some(choice_of_logged(logged))
        });
        let (target, route) = if forked {
            (
                SubagentTarget::Session(Some(active.model.clone())),
                AgentRoute::default(),
            )
        } else {
            let route = task_route(&settings, &definition, &active.connection, agreed.as_ref())?;
            (subagent_target(&settings, &active, &route)?, route)
        };
        let (provider, requested, context_window, connection_name, kind, reasoning_budget) =
            match target {
                SubagentTarget::Cli(connection_name, connection) => {
                    let config = cli_acp_config(&connection)
                        .ok_or_else(|| format!("{} is not a CLI agent", connection.provider))?;
                    let log = match resumed {
                        Some(session) => DelegateLog::resume(session),
                        None => DelegateLog::start(
                            self.session_dir.as_deref(),
                            &self.cwd,
                            lineage,
                            &DelegateRun {
                                connection: &connection_name,
                                provider: &connection.provider,
                                model: connection.model.trim(),
                                context_window: None,
                                agent: name,
                                route: agreed
                                    .as_ref()
                                    .map(|choice| logged_route(choice, &connection_name)),
                            },
                        ),
                    };
                    let run = CliSubagent {
                        name: format!("{connection_name}:{name}"),
                        connection: connection_name.clone(),
                        reviewer,
                        config,
                        model: connection.model.trim().to_string(),
                        reasoning: connection.reasoning.trim().to_string(),
                        system_prompt,
                        tools,
                        skills,
                        hooks: steps.noted_in_results(chain),
                        steps,
                        rules,
                        mode,
                        asker,
                        prompter,
                        panel: ctx.panel,
                        follows_panel: connection_name == active.connection,
                    };
                    return self
                        .run_cli(run, message, log, &budget, cancel, caller, task, on_update);
                }
                // On a connection of its own the subagent runs that connection's
                // model: the id its `AGENT.md` names is one of the session's
                // endpoint.
                SubagentTarget::Model(connection_name, connection) => (
                    connection_provider(&connection_name, &connection),
                    connection.model.clone(),
                    connection.effective_context_window(),
                    connection_name,
                    connection.provider.clone(),
                    connection.reasoning_budget(),
                ),
                SubagentTarget::Session(model) => (
                    Arc::clone(&active.provider),
                    model.unwrap_or_else(|| active.model.clone()),
                    active.context_window,
                    active.connection.clone(),
                    active.kind.clone(),
                    active.reasoning_budget,
                ),
            };
        // Read only for termide's own loop: a CLI agent took its route's
        // level, which may be one of its own names, as it is above.
        let thinking = match route.reasoning.as_str() {
            "" => self.reasoning,
            level => super::routing::loop_level(level)?,
        };
        let Some(id) = resolve_model(provider.as_ref(), &requested) else {
            return Err("the provider lists no model to run the subagent on".into());
        };
        let model = ModelSpec {
            provider: "agent".to_string(),
            id,
            context_window,
            max_tokens: self.max_tokens,
            thinking,
            reasoning_budget,
        };
        let cwd = resumed
            .as_ref()
            .map(|session| session.header().cwd.clone())
            .unwrap_or_else(|| self.cwd.clone());
        let mut log = match resumed {
            Some(session) => DelegateLog::resume(session),
            None => DelegateLog::start(
                self.session_dir.as_deref(),
                &self.cwd,
                lineage,
                &DelegateRun {
                    connection: &connection_name,
                    provider: &kind,
                    model: &model.id,
                    context_window: Some(model.context_window),
                    agent: name,
                    route: agreed
                        .as_ref()
                        .map(|choice| logged_route(choice, &connection_name)),
                },
            ),
        };
        let carried = log
            .0
            .as_ref()
            .map(|session| session.context_messages())
            .unwrap_or_default();
        // The reviewer judges the subagent's calls against what the user asked
        // the delegating agent; the task itself counts as that agent's words.
        let mut agent = Agent::new(provider, tools, model, cwd)
            .with_system_prompt(system_prompt)
            .with_compaction(self.compaction)
            .with_compaction_prompts(self.dirs.compaction_prompts())
            .with_delegated_intent(intent)
            .with_context_note(steps.context_note());
        if !carried.is_empty() {
            agent = agent.with_messages(carried);
        }
        if let Some(asker) = asker {
            agent = agent.with_asker(asker);
        }
        if let Some(panel) = ctx.panel {
            agent = agent.with_panel(panel);
        }
        // The subagent's terminal sessions are its own, kept under its log's
        // id and ended with its task; its parent does not reach them.
        let terminals_owner = log.0.as_ref().map(|session| session.id().to_string());
        if terminals_owner.is_some() {
            let terminals: Arc<dyn termide_agent_core::TerminalSessions> =
                terminals::agent_terminals().clone();
            agent = agent
                .with_session_id(terminals_owner.clone())
                .with_context_note(termide_agent_core::checklist::context_note())
                .with_context_note(termide_agent_core::terminals::context_note(terminals));
        }

        // Followed from its parent's panel while it runs.
        let live = register_live(ctx.panel, caller, task, &log);
        // The panel's pause holds this run at its step boundaries.
        agent = agent.with_pause_gate(live.control().gate());
        let user_stop = live.control().stop_token().clone();
        let mut noted = noting(&live, on_update);
        let on_update: &mut dyn FnMut(ToolUpdate) = &mut noted;
        let mut hooks = ChainedHooks::new(chain);
        let mut report = SubagentReport::new(steps, &connection_name, task.call);
        let mut noted = false;
        let finished = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            // The parent's stop reaches the run at once, not at its next
            // event: a long prefill or tool sends none.
            scope.spawn(|| {
                while !finished.load(std::sync::atomic::Ordering::Acquire) {
                    if cancel.is_cancelled() || user_stop.is_cancelled() {
                        budget.cancel();
                        return;
                    }
                    std::thread::sleep(CLI_SUBAGENT_POLL);
                }
            });
            let mut emit = |event: AgentEvent| match &event {
                AgentEvent::MessageEnd(message) => {
                    let first = !noted;
                    noted = true;
                    log.note(message);
                    // The run's mark goes after its first message, as a
                    // panel's does; the task's words are that message.
                    if first {
                        log.note_run_start();
                    }
                    if let Message::Assistant(message) = message {
                        report.said(message, on_update);
                    }
                }
                AgentEvent::MessageStart { .. } => {
                    if report.turn() {
                        budget.cancel();
                    }
                }
                AgentEvent::MessageUpdate(StreamEvent::Queued { ahead }) => {
                    report.waiting(Some(*ahead), on_update);
                }
                AgentEvent::MessageUpdate(StreamEvent::Admitted) => {
                    report.waiting(None, on_update);
                }
                AgentEvent::ToolExecutionStart { call } => {
                    report.called(call, &self.cwd, on_update);
                }
                AgentEvent::ToolExecutionEnd { result } => {
                    report.call_ended(result, on_update);
                }
                AgentEvent::Compacted {
                    summary,
                    kept,
                    tokens_before,
                    tokens_after,
                    call,
                } => log.note_compaction(summary, *tokens_before, *kept, *tokens_after, call),
                _ => {}
            };
            // A fork kept in full only what bears on its focus: its copy is
            // compacted on that before it takes the work up.
            if let Some(focus) = task.fork.and_then(|fork| fork.focus) {
                if let Err(error) = agent.compact(
                    termide_agent_core::CompactionReason::Manual,
                    Some(focus),
                    &budget,
                    &mut emit,
                ) {
                    log::warn!("the fork was not compacted on its focus: {error}");
                }
            }
            agent.run(message, &mut hooks, &budget, &mut emit);
            finished.store(true, std::sync::atomic::Ordering::Release);
        });
        if let Some(owner) = &terminals_owner {
            termide_agent_core::TerminalSessions::release(
                terminals::agent_terminals().as_ref(),
                owner,
            );
        }
        if report.answer.is_none() && report.error.is_none() {
            report.error = run_error(agent.messages());
        }
        let answered = report.answer.is_some();
        let session = log.path();
        let mut ended = match live.control().ended_by_user() {
            Some(why) if !cancel.is_cancelled() => report.ended_by_user(why),
            _ => report.into_outcome(cancel.is_cancelled()),
        };
        ended.spent.add(&log.note_reviews(&reviews));
        let outcome = self.after_run(
            ctx.panel,
            task,
            ended,
            &connection_name,
            connection_name == active.connection,
            session.as_deref(),
        );
        // Held at its panel's pause, or parked at a limit that will pass: the
        // reopened session asks to carry the task on. One that answered is
        // over, whatever pause or limit came after its last step.
        log.note_run_end(!answered && (live.control().is_paused() || outcome.parked));
        Ok(log.into_outcome(outcome))
    }

    /// Run `run` as a session of its own of its CLI agent, which calls the
    /// subagent's tools through its hooks: the agent's model when the
    /// connection names one, nobody to ask — the agent's own permission
    /// requests are refused with the reason a subagent's calls get — and the
    /// process gone once the task is.
    #[expect(
        clippy::too_many_arguments,
        reason = "the run state is handed down from run_delegate"
    )]
    fn run_cli(
        &self,
        run: CliSubagent,
        message: UserMessage,
        mut log: DelegateLog,
        budget: &CancelToken,
        cancel: &CancelToken,
        caller: &str,
        task: &SubagentTask,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> Result<SubagentOutcome, String> {
        // Followed from its parent's panel while it runs.
        let live = register_live(run.panel, caller, task, &log);
        let mut noted = noting(&live, on_update);
        let on_update: &mut dyn FnMut(ToolUpdate) = &mut noted;
        let config = run.config;
        let reviews = run.reviewer.spent.clone();
        // The agent's own requests go where its parent's panel asks; with
        // no one there they come here, and are refused.
        let (prompter, permission_rx) = match run.prompter {
            Some(prompter) => (prompter, None),
            None => {
                let (prompter, rx) = permission_channel(budget.clone());
                (prompter, Some(rx))
            }
        };
        // Carried on, the task goes on in the agent's own session when it
        // still holds it, else the agent is told a recap of the log.
        let (resume, history) = log.external_resume();
        let cwd = log.cwd().unwrap_or_else(|| self.cwd.clone());
        let setup = BackendSetup {
            cwd: cwd.clone(),
            prompter,
            cancel: budget.clone(),
            mode: run.mode.clone(),
            rules: run.rules,
            persist: None,
            system_prompt: run.system_prompt,
            plan: self.dirs.plan_prompt(),
            plan_seen: false,
            goal: self.dirs.goal_prompt(),
            handoff: self.dirs.handoff_prompt(),
            reviewer: run.reviewer,
            host_tools: Some(HostTools {
                tools: run.tools,
                hooks: Box::new(run.hooks),
                context: ToolContext {
                    asker: run.asker,
                    panel: run.panel,
                    ..ToolContext::new(cwd.clone())
                },
                skills: run.skills,
                session_id: None,
            }),
            resume,
            fork: None,
            history,
        };
        let runtime = AcpRuntime::start(&run.name, &config, setup)?;
        // The task's run is recorded in its own log, as a panel's is: cut
        // off by termide quitting, the session reads as unfinished and offers
        // to carry on when it is opened again.
        log.note_run_start();
        let drive = CliDrive {
            control: live.control(),
            name: &run.name,
            connection: &run.connection,
            model: &run.model,
            reasoning: &run.reasoning,
            permission_rx: permission_rx.as_ref(),
            refusal: &self.refusals.unattended_subagent,
            steps: run.steps,
            call: task.call,
            cwd: &cwd,
            budget,
            cancel,
            held_at_end: std::cell::Cell::new(false),
        };
        let session = log.path();
        let panel = run.panel;
        let (connection, follows_panel) = (run.connection.clone(), run.follows_panel);
        // The process goes with the runtime, once the task is over.
        let outcome = drive.run(
            &runtime,
            &|| runtime.is_starting(),
            message,
            &mut log,
            on_update,
        );
        let outcome = match outcome {
            Ok(mut outcome) => {
                outcome.spent.add(&log.note_reviews(&reviews));
                Ok(self.after_run(
                    panel,
                    task,
                    outcome,
                    &connection,
                    follows_panel,
                    session.as_deref(),
                ))
            }
            Err(error) => {
                if let Some(panel) = panel {
                    termide_panel_agent::live::unpark(panel, task.call);
                }
                Err(error)
            }
        };
        // Parked at a limit that will pass, or held at its panel's pause when
        // the panel closed: the task stands unfinished, and a reopen of its
        // session offers to carry it on.
        let unfinished =
            drive.held_at_end.get() || outcome.as_ref().is_ok_and(|outcome| outcome.parked);
        log.note_run_end(unfinished);
        outcome.map(|outcome| log.into_outcome(outcome))
    }
}

/// Where a task delegated to `definition`'s agent from a session on
/// connection `session` runs: the agent's route, under what the user agreed
/// for this task when the call asked for another.
pub(super) fn task_route(
    settings: &AiSettings,
    definition: &termide_agent_core::AgentDefinition,
    session: &str,
    agreed: Option<&termide_agent_tools::RouteChoice>,
) -> Result<AgentRoute, String> {
    let routed = settings.route_of(&definition.name, &defined_route(definition), session)?;
    let Some(choice) = agreed else {
        return Ok(routed);
    };
    let chosen = super::routing::route_of_choice(choice);
    if !chosen.connection.is_empty() {
        settings
            .check_subagent_connection(&chosen.connection)
            .map_err(|why| format!("the route chosen for {} goes to {why}", definition.name))?;
    }
    Ok(chosen.over(&routed))
}

/// The route an agent's `AGENT.md` gives it.
pub(super) fn defined_route(definition: &termide_agent_core::AgentDefinition) -> AgentRoute {
    let spec = &definition.spec;
    AgentRoute {
        connection: spec.connection.clone().unwrap_or_default(),
        model: spec.model.clone().unwrap_or_default(),
        reasoning: spec.reasoning.clone().unwrap_or_default(),
    }
}
