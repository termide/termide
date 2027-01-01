//! How a handed-over task runs: waited for, moved aside, in the
//! background, or parked at a limit.

use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use termide_agent_core::{
    apply_tool_texts, build_system_prompt, discover_context_files, now_secs, permission_channel,
    CancelToken, LimitPolicy, LockExt, PromptOptions, RwLockExt, ToolContext, ToolRegistry,
    ToolUpdate,
};
use termide_agent_tools::{
    ForkedTask, QuestionTool, SessionReply, SessionRequest, SkillTool, SubagentOutcome,
    SubagentTask,
};

use super::catalog::{base_tools, restrict_tools};
use super::cli_drive::DETACH_POLL;
use super::connections::applied_ai_settings;
use super::panel_tasks::background_report;
use super::subagents::{parked_words, wake_at, Subagents, MAX_PARK_ATTEMPTS};
use super::{live, peers};

impl Subagents {
    /// Run `task`, which the agent `caller` handed over: in the background
    /// when it does not wait, else waited for until the user moves it aside.
    pub(super) fn run_task(
        self: &Arc<Self>,
        caller: &str,
        task: &SubagentTask,
        ctx: &ToolContext,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> SubagentOutcome {
        if task.background {
            return self.start_background(caller, task, ctx).into();
        }
        self.run_detachable(caller, task, ctx, cancel, on_update)
    }

    /// Why the session cannot be forked to run out of sight, if it cannot:
    /// the copy runs on termide's loop, which runs neither an external
    /// agent's session (`external`) nor a CLI connection's.
    pub(super) fn can_fork(&self, external: bool) -> Result<(), String> {
        let refused = |what: &str| {
            Err(format!(
                "this session runs on {what}, whose conversation termide cannot run out of \
                 sight: open the fork in a panel instead (`show` `panel`, `reply` `none`)"
            ))
        };
        if external {
            return refused("an external agent");
        }
        let kind = self.active.read_ok().kind.clone();
        if termide_config::is_cli_provider(&kind) {
            return refused("a CLI agent");
        }
        Ok(())
    }

    /// The tools, the skills and the system prompt the agent `name` runs
    /// with as a subagent: no `start_session` (delegation does not nest), no
    /// `suggest_command` (nobody watches it run), and `question` only when
    /// its parent has a user to put the questions to (`asks`).
    pub(super) fn toolset(
        &self,
        name: &str,
        definition: &termide_agent_core::AgentDefinition,
        asks: bool,
    ) -> (ToolRegistry, Vec<termide_agent_core::SkillInfo>, String) {
        // An external agent is offered the same tools, as in a panel; its
        // backend serves it those its program takes. Its `tools` list is
        // ignored, with a warning.
        let external = definition.spec.acp.is_some();
        let mut tools = base_tools(&self.dirs, Some(&self.web), Some(&self.recall), true);
        if asks {
            tools.insert(Arc::new(QuestionTool));
        }
        if !external {
            restrict_tools(&mut tools, &definition.spec.tools, name);
        }
        let skills = self.dirs.model_skills();
        if !skills.is_empty() {
            tools.insert(Arc::new(SkillTool::new(skills.clone())));
        }
        apply_tool_texts(&mut tools, &self.dirs.tool_texts());
        let context_files = discover_context_files(&self.cwd, Some(&self.project_root), None);
        let mut options = PromptOptions::new(&self.cwd, &tools, &context_files);
        options.skills = &skills;
        options.soul = definition.soul.as_deref();
        let system_prompt = build_system_prompt(&options);
        // As for the panel's agent, the MCP servers' tools are neither listed
        // in the prompt nor narrowed by the agent's `tools` list.
        for tool in self.mcp.ready_tools() {
            tools.insert(tool);
        }
        (tools, skills, system_prompt)
    }

    /// Hand `task`, the agent `caller`'s, over in the background: it runs
    /// out of sight on a thread of its own, as a task a call waits for
    /// does, and its answer reaches the delegating panel as a message of the
    /// delegate's. What to tell the delegating agent, or why not.
    fn start_background(
        self: &Arc<Self>,
        caller: &str,
        task: &SubagentTask,
        ctx: &ToolContext,
    ) -> Result<String, String> {
        let Some(parent) = ctx.panel else {
            return Err(
                "a background task reports to an agent panel, and this agent runs in none; \
                 run it without `background`"
                    .into(),
            );
        };
        // Its answer starts the delegating agent anew, so it counts among the
        // messages agents pass one another.
        peers::clear_to_pass(
            ctx,
            &self.project_root,
            "hand nothing more over in the background",
        )?;
        // Its answer is for the session that handed it over, wherever that
        // is by the time it comes.
        let parent_session = ctx.session.as_ref().and_then(|session| session.id.clone());
        let this = Arc::clone(self);
        let ctx = ctx.clone();
        let (caller, agent, prompt, call) = (
            caller.to_string(),
            task.agent.to_string(),
            task.prompt.to_string(),
            task.call.to_string(),
        );
        let thread_agent = agent.clone();
        let (in_panel, report) = (task.panel, task.report);
        let focus = task.fork.map(|fork| fork.focus.map(str::to_string));
        // The connection and model the user agreed to go with the task.
        let route = task.route.clone();
        std::thread::Builder::new()
            .name(format!("background-{agent}"))
            .spawn(move || {
                let task = SubagentTask {
                    route,
                    agent: &thread_agent,
                    prompt: &prompt,
                    call: &call,
                    background: true,
                    panel: in_panel,
                    report,
                    fork: focus.as_ref().map(|focus| ForkedTask {
                        focus: focus.as_deref(),
                    }),
                };
                // Nobody waits on the call: the user stops the task, from its
                // row or a panel following it, or by closing its panel.
                let outcome = this
                    .delegate(&caller, &task, &ctx, &CancelToken::new(), &mut |_| {})
                    .unwrap_or_else(|error| Err(error).into());
                // Parked at a limit: nothing is owed yet. The answer goes back
                // when the parked task has really run to its end.
                if outcome.parked {
                    return;
                }
                let held = termide_panel_agent::live::take_quiet(parent, &call);
                // Stopped by the agent that handed it over: it knows. Asked
                // for no answer: none goes.
                if termide_panel_agent::live::take_withdrawn(parent, &call) || !report {
                    return;
                }
                let text = background_report(&prompt, &thread_agent, &outcome);
                peers::report(
                    &this.project_root,
                    parent,
                    parent_session,
                    &thread_agent,
                    text,
                    held,
                );
            })
            .map_err(|error| format!("cannot start the task: {error}"))?;
        let answer = if report {
            "Carry on: its answer comes to you later as a message of its own. Do not wait for \
             it with tools"
        } else {
            "Carry on: nothing comes back from it. Do not wait for it"
        };
        if task.fork.is_some() {
            return Ok(format!(
                "A copy of this session took the part of the work you handed over and works on \
                 it out of sight; its id is {}. {answer}, and do not do that part yourself. \
                 Should you no longer need it, stop it with `jobs`.",
                task.call
            ));
        }
        if in_panel {
            return Ok(format!(
                "{agent} took the task in a panel of its own beside yours; its id is {}. The \
                 user follows it there and goes on with its session once it is over. {answer}, \
                 and do not hand the same task over again.",
                task.call
            ));
        }
        Ok(format!(
            "{agent} took the task and works on it out of sight; its id is {}. {answer}, and do \
             not hand the same task over again. Should you no longer need it, stop it with \
             `jobs`.",
            task.call
        ))
    }

    /// Carry an unfinished delegated task on: run `agent` again out of its
    /// own session log, out of sight, under the `start_session` call `call`, asking
    /// through the panel `parent` and answering it when done, and held to what
    /// that panel hands its delegates (`handed`). False when the
    /// log cannot be read: the task then stays where it is, in the lists.
    pub(super) fn restart_background(
        self: &Arc<Self>,
        parent: u64,
        caller: &str,
        delegate: &termide_core::DelegateRestart,
        handed: termide_panel_agent::HandedDown,
    ) -> bool {
        let termide_core::DelegateRestart {
            agent,
            session,
            call,
            task,
        } = delegate;
        // A panel took the session up meanwhile: it carries the task on there.
        if termide_agent_core::Session::is_open(session) {
            log::warn!(
                "the delegate's session {} is open in a panel: not carried on twice",
                session.display()
            );
            return false;
        }
        let Ok(log) = termide_agent_core::Session::open(session) else {
            log::warn!(
                "cannot take up the delegate's session {}: no run",
                session.display()
            );
            return false;
        };
        // The task's own words, asked again of where its run stopped.
        let carried = carried_words(task);
        let parent_session = log
            .header()
            .parent
            .as_ref()
            .and_then(|parent| parent.session.clone());
        // Started with `reply` `none`: it answers no one carried on either.
        let report = !log
            .header()
            .parent
            .as_ref()
            .is_some_and(|parent| parent.silent);
        let this = Arc::clone(self);
        let cwd = log.header().cwd.clone();
        let (caller, agent, carried, call, session, original) = (
            caller.to_string(),
            agent.to_string(),
            carried,
            call.to_string(),
            session.clone(),
            task.clone(),
        );
        let thread_agent = agent.clone();
        std::thread::Builder::new()
            .name(format!("carried-{thread_agent}"))
            .spawn(move || {
                // The agent that handed it over stopped it before this try
                // got going: nothing is run, nothing answered.
                if termide_panel_agent::live::take_withdrawn(parent, &call) {
                    return;
                }
                // Nobody waits on the call, as for any task handed over in the
                // background: its cards stay up until the user answers them.
                let (prompter, rx) = permission_channel(CancelToken::new());
                live::carry_cards(this.project_root.clone(), parent, rx);
                let ctx = ToolContext {
                    prompter: Some(prompter),
                    panel: Some(parent),
                    resume: Some(session),
                    asker: handed.asker,
                    inherited: handed.inherited,
                    session: handed.session,
                    ..ToolContext::new(cwd)
                };
                let task = SubagentTask {
                    // The one its log names, if the user agreed to one.
                    route: None,
                    agent: &thread_agent,
                    prompt: &carried,
                    call: &call,
                    background: true,
                    panel: false,
                    report,
                    fork: None,
                };
                let outcome = this
                    .delegate(&caller, &task, &ctx, &CancelToken::new(), &mut |_| {})
                    .unwrap_or_else(|error| Err(error).into());
                // Parked at a limit again: the tick parks it afresh with a
                // longer wait, and the answer stays owed to this panel.
                if outcome.parked {
                    return;
                }
                // The report names the task as it was handed over, not the
                // words that carried it on.
                let held = termide_panel_agent::live::take_quiet(parent, &call);
                if termide_panel_agent::live::take_withdrawn(parent, &call) || !report {
                    return;
                }
                let text = background_report(&original, &thread_agent, &outcome);
                peers::report(
                    &this.project_root,
                    parent,
                    parent_session,
                    &thread_agent,
                    text,
                    held,
                );
            })
            .map_err(|error| log::warn!("cannot carry the task on: {error}"))
            .is_ok()
    }

    /// Carry on the task `id` the session of `ctx` handed over, finished or
    /// stopped, at its step limit or otherwise: its own agent runs again out of its own
    /// log, with all it did, told what remains (`request`'s prompt). It runs
    /// under its first call's id, which its log is found by, so a second stop
    /// is carried on by the same id.
    pub(super) fn carry_on(
        self: &Arc<Self>,
        caller: &str,
        id: &str,
        request: &SessionRequest,
        ctx: &ToolContext,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> SubagentOutcome {
        let parent = ctx
            .session
            .as_ref()
            .and_then(|session| session.id.as_deref());
        if ctx
            .panel
            .is_some_and(|panel| termide_panel_agent::live::is_parked(panel, id))
        {
            return Err(peers::parked_task_words(id)).into();
        }
        let (agent, session) = match self.stopped_task(id, parent) {
            Ok(found) => found,
            Err(error) => return Err(error).into(),
        };
        let background = request.reply != SessionReply::Wait;
        if background && ctx.panel.is_none() {
            return Err(
                "a task that does not wait reports to an agent panel, and this agent runs in \
                 none; use `reply` `wait`"
                    .to_string(),
            )
            .into();
        }
        let prompt = carried_words(request.prompt);
        let ctx = ToolContext {
            resume: Some(session),
            ..ctx.clone()
        };
        let task = SubagentTask {
            // The one its log names, if the user agreed to one.
            route: None,
            agent: &agent,
            prompt: &prompt,
            call: id,
            background,
            panel: false,
            report: request.reply != SessionReply::None,
            fork: None,
        };
        self.run_task(caller, &task, &ctx, cancel, on_update)
    }

    /// The agent and the log of the task `id` that the session `parent`
    /// handed over, or why it cannot be carried on: the logs of the panel's
    /// sessions are where a delegate's run is kept, so the task is found
    /// there even after termide restarted.
    pub(super) fn stopped_task(
        &self,
        id: &str,
        parent: Option<&str>,
    ) -> Result<(String, std::path::PathBuf), String> {
        let no_log = || {
            format!(
                "no task {id} of this session left a log to carry on from: hand the remaining \
                 work over afresh, or do it yourself"
            )
        };
        let dir = self.session_dir.as_deref().ok_or_else(no_log)?;
        let summaries = termide_agent_core::Session::list(dir).map_err(|_| no_log())?;
        let (agent, path) = summaries
            .into_iter()
            .find_map(|summary| {
                let lineage = summary.parent?;
                let ours = lineage.call == id
                    && parent.is_none_or(|parent| lineage.session.as_deref() == Some(parent));
                // The delegate's own name, as its log has it: the lineage
                // names the agent that delegated.
                ours.then(|| (summary.agent.unwrap_or(lineage.agent), summary.path))
            })
            .ok_or_else(no_log)?;
        if termide_agent_core::Session::is_open(&path) {
            return Err(format!(
                "task {id} is running, or open in a panel: it is in hand there, not carried on \
                 twice"
            ));
        }
        Ok((agent, path))
    }

    /// Run `task`, which the agent `caller` handed over.
    pub(super) fn run(
        &self,
        caller: &str,
        task: &SubagentTask,
        ctx: &ToolContext,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> SubagentOutcome {
        self.delegate(caller, task, ctx, cancel, on_update)
            .unwrap_or_else(|error| Err(error).into())
    }

    /// Run `task`, which the agent `caller` handed over and waits for, so
    /// that it can move to the background midway: when the user writes to
    /// the panel meanwhile (see [`termide_panel_agent::live::ask_aside`]), the call returns at
    /// once, saying where the task went, and the task runs on out of sight,
    /// answering as one handed over in the background does. The agent then
    /// reads the user's message, and may stop the task with `jobs`.
    pub(super) fn run_detachable(
        self: &Arc<Self>,
        caller: &str,
        task: &SubagentTask,
        ctx: &ToolContext,
        cancel: &CancelToken,
        on_update: &mut dyn FnMut(ToolUpdate),
    ) -> SubagentOutcome {
        let Some(parent) = ctx.panel else {
            return self.run(caller, task, ctx, cancel, on_update);
        };
        // The run's stop reaches the task only while the run waits on it.
        let own = CancelToken::new();
        let attached = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (updates_tx, updates) = std::sync::mpsc::channel::<ToolUpdate>();
        let (done_tx, done) = std::sync::mpsc::channel::<SubagentOutcome>();
        // Taken by the call that lets go of the task: the outcome then has no
        // one to go to, and is reported as a background task's.
        let waiting = Arc::new(std::sync::Mutex::new(Some(done_tx)));
        let parent_session = ctx.session.as_ref().and_then(|session| session.id.clone());
        let (this, ctx_owned, thread_own) = (Arc::clone(self), ctx.clone(), own.clone());
        let thread_attached = Arc::clone(&attached);
        let thread_waiting = Arc::clone(&waiting);
        let (thread_caller, agent, prompt, call) = (
            caller.to_string(),
            task.agent.to_string(),
            task.prompt.to_string(),
            task.call.to_string(),
        );
        let focus = task.fork.map(|fork| fork.focus.map(str::to_string));
        // The connection and model the user agreed to go with the task.
        let route = task.route.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("task-{agent}"))
            .spawn(move || {
                let task = SubagentTask {
                    route,
                    agent: &agent,
                    prompt: &prompt,
                    call: &call,
                    background: false,
                    panel: false,
                    report: true,
                    fork: focus.as_ref().map(|focus| ForkedTask {
                        focus: focus.as_deref(),
                    }),
                };
                let outcome = this
                    .delegate(
                        &thread_caller,
                        &task,
                        &ctx_owned,
                        &thread_own,
                        &mut |update| {
                            if thread_attached.load(std::sync::atomic::Ordering::Acquire) {
                                let _ = updates_tx.send(update);
                            }
                        },
                    )
                    .unwrap_or_else(|error| Err(error).into());
                let waiter = thread_waiting.lock_ok().take();
                if let Some(waiter) = waiter {
                    let _ = waiter.send(outcome);
                    return;
                }
                // Moved aside: answered as a task handed over in the
                // background is, once it has really run to its end.
                if outcome.parked {
                    return;
                }
                let held = termide_panel_agent::live::take_quiet(parent, &call);
                if termide_panel_agent::live::take_withdrawn(parent, &call) {
                    return;
                }
                let text = background_report(&prompt, &agent, &outcome);
                peers::report(
                    &this.project_root,
                    parent,
                    parent_session,
                    &agent,
                    text,
                    held,
                );
            });
        if let Err(error) = spawned {
            return Err(format!("cannot start the task: {error}")).into();
        }
        loop {
            for update in updates.try_iter() {
                on_update(update);
            }
            match done.recv_timeout(DETACH_POLL) {
                Ok(outcome) => {
                    for update in updates.try_iter() {
                        on_update(update);
                    }
                    termide_panel_agent::live::take_aside(parent, task.call);
                    return outcome;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("the task's thread ended without an answer".to_string()).into();
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            if cancel.is_cancelled() {
                own.cancel();
                continue;
            }
            if !termide_panel_agent::live::take_aside(parent, task.call) {
                continue;
            }
            // Its answer starts the agent anew, so it counts among the
            // messages agents pass one another: past their limit, the task
            // stays waited for.
            if peers::may_hand_over(&self.project_root, parent).is_err() {
                continue;
            }
            // Mark it as in the background before the call lets go, so a
            // stop of the panel's run from here on keeps its answer for the
            // next request rather than dropping it.
            termide_panel_agent::live::move_to_background(parent, task.call);
            // It ended just before the call let go: its answer is the call's.
            if let Some(outcome) = let_go(&waiting, &done) {
                for update in updates.try_iter() {
                    on_update(update);
                }
                return outcome;
            }
            attached.store(false, std::sync::atomic::Ordering::Release);
            let who = if task.fork.is_some() {
                "the copy of this session"
            } else {
                task.agent
            };
            return Ok(format!(
                "The user wrote while {who} worked on the task, so it goes on out of sight and \
                 you can read what they wrote; its id is {}. Its answer comes to you later as a \
                 message of its own: do not wait for it with tools, and do not hand the same \
                 task over again. Should you no longer need it, stop it with `jobs`.",
                task.call
            ))
            .into();
        }
    }

    /// `[ai] on_limit` as it stands now: a change in the settings reaches a
    /// delegated task's next limit without the panel being reopened.
    fn on_limit(&self) -> LimitPolicy {
        applied_ai_settings(&self.settings).on_limit
    }

    /// What a delegated run's end means for the task, by `[ai] on_limit` as
    /// it stands now.
    pub(super) fn after_run(
        &self,
        panel: Option<u64>,
        task: &SubagentTask,
        outcome: SubagentOutcome,
        connection: &str,
        follows_panel: bool,
        session: Option<&Path>,
    ) -> SubagentOutcome {
        park_or_answer(
            self.on_limit(),
            panel,
            task,
            outcome,
            connection,
            follows_panel,
            session,
        )
    }
}

/// What a task carried on is told before its own words.
const CARRY_ON: &str = "Carry this task on from where you stopped. What you did before is in \
                        your log; do not start it over.\n\n";

/// `task` asked again of a run that stopped.
fn carried_words(task: &str) -> String {
    format!("{CARRY_ON}{task}")
}

/// Stop waiting for a task's outcome: from here on it is reported as a
/// background task's. The outcome, when the task's thread took the sender
/// first: it is being sent then, if it is not in the channel yet, and would
/// be lost with the receiver.
pub(super) fn let_go(
    waiting: &std::sync::Mutex<Option<std::sync::mpsc::Sender<SubagentOutcome>>>,
    done: &std::sync::mpsc::Receiver<SubagentOutcome>,
) -> Option<SubagentOutcome> {
    let taken = waiting.lock_ok().take();
    match taken {
        Some(_) => None,
        None => done.recv().ok(),
    }
}

/// What a delegated run's end means for the task. A limit that passes on its
/// own is not its answer: the task is parked, and goes again when its wait is
/// over — at the reset it named, or, when it ran on the panel's connection
/// (`follows_panel`), at once when the panel moves to another one, which is how
/// a spent subscription is got past. An answer, a stop
/// and a failure waiting does not cure end the task, and the park it was in
/// with them.
pub(super) fn park_or_answer(
    policy: LimitPolicy,
    panel: Option<u64>,
    task: &SubagentTask,
    mut outcome: SubagentOutcome,
    connection: &str,
    follows_panel: bool,
    session: Option<&Path>,
) -> SubagentOutcome {
    let parking = panel.filter(|_| {
        outcome.answer.is_err()
            && policy != LimitPolicy::Stop
            && outcome.failure.is_some_and(|failure| failure.kind.passes())
    });
    let Some(panel) = parking else {
        if let Some(panel) = panel {
            termide_panel_agent::live::unpark(panel, task.call);
        }
        return outcome;
    };
    let failure = outcome.failure.unwrap_or_default();
    let now = now_secs();
    let attempts = termide_panel_agent::live::parked_of(panel)
        .into_iter()
        .find(|parked| parked.call == task.call)
        .map_or(1, |parked| parked.attempts + 1);
    // A task parked too many times is not going to answer: the limit's own
    // words go back to the delegating agent, with what can be done.
    if attempts > MAX_PARK_ATTEMPTS {
        termide_panel_agent::live::unpark(panel, task.call);
        return outcome;
    }
    let wake = wake_at(&failure, attempts - 1, now);
    termide_panel_agent::live::park(
        panel,
        termide_panel_agent::live::Parked {
            call: task.call.to_string(),
            agent: task.agent.to_string(),
            // As it was handed over: a try that carried it on asked it in
            // more words, and would add them again at each limit.
            task: task
                .prompt
                .strip_prefix(CARRY_ON)
                .unwrap_or(task.prompt)
                .to_string(),
            session: session.map(Path::to_path_buf).or(outcome.session.clone()),
            failure,
            wake_at: wake,
            connection: connection.to_string(),
            follows_panel,
            attempts,
            since: now,
            asked: false,
            launching: false,
        },
    );
    outcome.parked = true;
    outcome.answer = Ok(parked_words(task.agent, &failure, connection, wake));
    outcome
}
