//! Runtime events: how each [`AgentEvent`] lands in the transcript, the
//! session log and the live activity indicators.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::PoisonError;
use std::time::{Duration, Instant};

use termide_agent_core::{
    AgentEvent, Message, Spender, StopReason, StreamEvent, Timing, ToolCall, ToolResultMessage,
    ToolUpdate, Usage,
};
use termide_core::PanelEvent;
use termide_ui::ChoiceForm;

use crate::pending::Pending;
use crate::runtime::{compacted_notice, fitted_notice};
use crate::{millis, now_hms, transcript, Activity, AgentPanel, Item, NoticeKind, Phase};

/// A finished run shorter than this rings no bell: the user is most likely
/// still there, and a bell on every quick answer would be noise.
const LONG_RUN: Duration = Duration::from_secs(10);

impl AgentPanel {
    /// Wait for the user: highlight the header and, when `ring`, ask the app
    /// for the bell, once until the user has seen the panel. The app drops
    /// the request when the panel is in front of the user.
    pub(crate) fn raise_attention(&mut self, ring: bool) {
        self.attention = true;
        if ring && !self.rung {
            self.rung = true;
            self.pending_events.push(PanelEvent::RequestAttention);
        }
    }

    /// Note streamed output: enter the generating phase on the first token,
    /// then count characters for the live token estimate and speed.
    pub(crate) fn note_generation(&mut self, chars: usize) {
        let activity = self
            .activity
            .get_or_insert_with(|| Activity::new(Phase::Generating));
        activity.first_token.get_or_insert_with(Instant::now);
        if activity.phase != Phase::Generating {
            activity.enter(Phase::Generating);
        }
        activity.gen_chars += chars;
    }

    /// Switch the current activity to `phase` (starting one if idle).
    pub(crate) fn set_phase(&mut self, phase: Phase) {
        match &mut self.activity {
            Some(activity) => activity.enter(phase),
            None => self.activity = Some(Activity::new(phase)),
        }
    }

    /// A `/compact` between runs leaves no activity behind; one inside a run
    /// is replaced by the next message's.
    fn end_compaction(&mut self) {
        if !self.busy {
            self.activity = None;
        }
    }

    /// The judge's call is over: its live line goes, unless a run took the
    /// line over meanwhile.
    pub(crate) fn end_judging(&mut self) {
        if self.activity.is_some_and(|a| a.phase == Phase::Judge) {
            self.activity = None;
        }
    }

    /// Apply one runtime event to the transcript and the session log.
    pub(crate) fn apply(&mut self, event: AgentEvent) {
        if matches!(
            event,
            AgentEvent::MessageStart { .. }
                | AgentEvent::MessageUpdate(_)
                | AgentEvent::ToolExecutionStart { .. }
                | AgentEvent::ToolCallUpdate { .. }
        ) {
            self.run_heard = true;
        }
        match event {
            AgentEvent::AgentStart => {
                self.pending_events.push(PanelEvent::AgentRun {
                    panel: self.panel_id,
                    finished: None,
                });
                self.busy = true;
                // A new request over a pause takes the pause's place, and the
                // delegates it held go on with the new run.
                if std::mem::take(&mut self.paused) {
                    crate::live::resume_all(self.panel_id);
                }
                // A resumed run keeps its start, so its clock counts from the
                // request; anything else (a new prompt over a pause) starts
                // afresh.
                self.end_pause();
                if !std::mem::take(&mut self.resuming) || self.run_start.is_none() {
                    self.run_start = Some(Instant::now());
                    self.run_failed = false;
                    self.run_handed_on = false;
                }
                self.last_failure = None;
                self.run_heard = false;
                self.run_paused = false;
                // A pause taken up from the log ends with any run that starts.
                self.restored = None;
                self.run_start_due = true;
            }
            AgentEvent::Paused => {
                // The run's closing line records the pause; the state strip
                // shows it until `/continue`.
                self.paused = true;
                self.run_paused = true;
                self.pause_requested = false;
            }
            AgentEvent::AgentEnd => {
                self.pending_events.push(PanelEvent::AgentRun {
                    panel: self.panel_id,
                    finished: Some(!self.run_failed && self.last_failure.is_none()),
                });
                self.busy = false;
                self.activity = None;
                // A switch the run did not reach is the next run's from its
                // start: nothing waits any longer.
                self.running_model = None;
                self.running_connection = None;
                self.running_agent = None;
                // An external agent's own `/compact` is a run of its own.
                self.fork_compacted();
                // A settings change asked for during the run is taken now that
                // the turn is over: the run kept the endpoint it started on.
                if self.connection_refresh {
                    self.refresh_connection();
                }
                self.log_run_end();
                // A failure is acted on unless the user stopped the run.
                let failure = self
                    .last_failure
                    .take()
                    .filter(|_| self.stop_requested.is_none());
                // A stop was the user's own doing, so they are there.
                let long = self
                    .run_start
                    .is_some_and(|start| start.elapsed() >= LONG_RUN);
                let ring = long && self.stop_requested.is_none();
                if self.run_paused {
                    // The run waits at a pause: its line ticks the pause's
                    // length (no time of day), and the run's own clock stays
                    // for `/continue`.
                    self.pause_start = Some(Instant::now());
                    self.transcript.end_run(0, "", !self.run_failed, true);
                } else if let Some(start) = self.run_start.take() {
                    self.transcript.end_run(
                        millis(start.elapsed()),
                        &now_hms(),
                        !self.run_failed,
                        false,
                    );
                }
                // A run that ended on its own before reaching the pause asked
                // for — its turn finished with nothing left to do — leaves no
                // pause to continue from: the delegates held for it go on.
                if !self.run_paused {
                    crate::live::resume_all(self.panel_id);
                }
                self.pause_requested = false;
                if self.external && self.stop_requested.is_some() && !self.run_heard {
                    self.restart_due = true;
                }
                self.stop_requested = None;
                self.set_queued(self.runtime.queue_lens());
                // An external agent that died takes nothing more, and its
                // restart drops what waited for it.
                if self.runtime.has_stopped() {
                    self.return_queued();
                }
                if let Some(store) = &self.checkpoints {
                    store
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .end_run();
                }
                self.end_review();
                if self.prompt_stale {
                    self.sync_system_prompt();
                }
                // A failed request is tried again, waited on or asked about;
                // one that went through ends the tries.
                let held = match failure {
                    Some(failure) => {
                        self.retry_ready = true;
                        self.on_run_failed(failure)
                    }
                    None => {
                        if !self.run_failed {
                            self.retry_attempts = 0;
                            self.restarted = false;
                            self.retry_ready = false;
                            // The request went: no failure waits on the user,
                            // and the log is told so — otherwise a session
                            // reopened later asks about a limit that has long
                            // been answered, on another connection even.
                            self.sync_retry();
                        }
                        false
                    }
                };
                // A delegated task this session carried on is over: its answer
                // goes back to the panel that delegated it, which is what the
                // `start_session` call was made for. A run that stops at a pause, or on
                // a failure that is retried, waited on or asked about, is not
                // over: the answer is owed at its real end.
                if !self.run_paused && !held {
                    self.report_carried_back();
                }
                self.offer_plan();
                // A loop schedules its next iteration once the run ends, unless
                // it was paused (then it waits for `/continue`), a card is up
                // or a failed request waits to be tried again. A loop with a
                // stop condition has the judge check it first.
                if !self.paused && self.pending.is_none() && self.retry_wait.is_none() {
                    match self.loop_task.as_mut() {
                        Some(task) if task.until.is_some() => {
                            task.judge_at = Some(Instant::now());
                        }
                        Some(_) => self.schedule_loop_run(),
                        None => {}
                    }
                }
                // A goal judges the finished work turn next, unless it was
                // paused or a card is up; a turn that errored stops the goal
                // rather than looping on the failure — unless the failed
                // request is still in hand, waited on or asked about.
                if self.goal_task.is_some() && self.goal_errored && !held {
                    self.goal_task = None;
                    self.notice(
                        termide_i18n::t().agent_notice_goal_stopped_failed(),
                        NoticeKind::Warn,
                    );
                } else if !self.paused
                    && self.pending.is_none()
                    && self.retry_wait.is_none()
                    && !self.goal_errored
                {
                    if let Some(task) = self.goal_task.as_mut() {
                        task.judge_at = Some(Instant::now());
                        // A work turn of the goal (not the run it was set
                        // during) counts toward the idle-turn check.
                        if task.first_turn.is_none() {
                            task.idle_turns = if task.used_tools {
                                0
                            } else {
                                task.idle_turns + 1
                            };
                        }
                    }
                }
                // A goal or loop that carries on by itself waits for no one:
                // only its end (or a pause, a card, a failure) calls the user.
                let goes_on = self
                    .goal_task
                    .as_ref()
                    .is_some_and(|t| t.judge_at.is_some())
                    || self
                        .loop_task
                        .as_ref()
                        .is_some_and(|t| t.next_at.is_some() || t.judge_at.is_some());
                // Nor does a run another agent's message started that passed
                // the turn on to an agent: the exchange goes on between them,
                // and the user is not the one it waits for. A run of theirs
                // that hands nothing on (the series is over, say) still does.
                let between_agents = self.agent_hops > 0 && self.run_handed_on;
                if !goes_on && !between_agents {
                    self.raise_attention(ring);
                }
            }
            AgentEvent::TurnStart => {}
            AgentEvent::TurnEnd => self.log_context_fill(),
            // The agent took a failed reply out of its context to try the
            // request again: the log records it, so a reopened session
            // replays the same context. The reply stays on show.
            AgentEvent::ReplyDropped => {
                if let Some(session) = &mut self.session {
                    if let Err(error) = session.append_reply_dropped() {
                        log::warn!("agent session write failed: {error}");
                    }
                }
            }
            AgentEvent::MessageStart { prompt_tokens } => {
                // The reasoning and answer blocks are created lazily on their
                // first delta, so the reasoning lands above the answer and a
                // prefill with neither shows only the live footer.
                self.activity = Some(Activity {
                    prompt_tokens,
                    ..Activity::new(Phase::Prefill)
                });
            }
            AgentEvent::MessageUpdate(StreamEvent::TextDelta(delta)) => {
                self.note_generation(delta.chars().count());
                self.transcript.stream_answer(&delta);
            }
            AgentEvent::MessageUpdate(StreamEvent::ThinkingDelta(delta)) => {
                self.note_generation(delta.chars().count());
                self.transcript.stream_thinking(&delta);
            }
            AgentEvent::MessageUpdate(StreamEvent::PrefillProgress {
                processed,
                total,
                cached,
            }) => {
                if let Some(activity) = self.activity.as_mut().filter(|a| a.phase == Phase::Prefill)
                {
                    activity.prefill = Some((processed, total, cached));
                }
            }
            AgentEvent::MessageUpdate(
                event @ (StreamEvent::Queued { .. } | StreamEvent::Admitted),
            ) => {
                if let Some(activity) = self.activity.as_mut().filter(|a| a.phase == Phase::Prefill)
                {
                    activity.note_queue(&event);
                }
            }
            AgentEvent::MessageUpdate(StreamEvent::Retry {
                attempt,
                max_attempts,
                delay_ms,
                error,
            })
            | AgentEvent::CompactionUpdate(StreamEvent::Retry {
                attempt,
                max_attempts,
                delay_ms,
                error,
            }) => self.notice(
                termide_i18n::t().agent_notice_retry_fmt(
                    attempt as usize,
                    max_attempts as usize,
                    delay_ms,
                    &error.to_string(),
                ),
                NoticeKind::Warn,
            ),
            AgentEvent::MessageUpdate(_) => {}
            AgentEvent::MessageEnd(message) => {
                // How long the message took, logged with it so a reopened
                // session shows the same figures.
                let timing = match &message {
                    Message::User(user) => {
                        // A command the user ran while the agent worked was
                        // steered in, and shows as the shell call block it
                        // would have shown had the agent been idle. Another
                        // agent's message is a step, not the user's plate.
                        self.transcript
                            .push(transcript::user_item(user, now_hms(), None));
                        None
                    }
                    // An external agent's calls show as they run; the
                    // message of them, sent once one has run, is for the log
                    // alone, and must not close what streams meanwhile.
                    Message::Assistant(assistant)
                        if self.external && assistant.tool_calls().next().is_some() =>
                    {
                        None
                    }
                    Message::Assistant(assistant) => {
                        // An external agent's usage is what its whole turn
                        // spent, not how full its context is: that comes
                        // with its `usage_update`.
                        if assistant.usage.total() > 0
                            && assistant.provider != termide_agent_core::ACP_PROVIDER
                        {
                            self.context_tokens = assistant.usage.total();
                        }
                        // What the cache served is counted apart from what is
                        // billed in full.
                        self.count_spent(&assistant.usage);
                        // A call that failed before its first token (no network,
                        // say) went through no prefill or generation: it has
                        // no cost to show, only its time and failure. Nor has
                        // an external agent's message: its first text arrives
                        // with the message's start and it reports no tokens, so
                        // prefill, generation and speed would all be made up.
                        let cost = self
                            .activity
                            .as_ref()
                            .filter(|_| !self.external)
                            .filter(|a| a.first_token.is_some() || assistant.usage.total() > 0)
                            .map(|a| a.cost(assistant.usage.input, assistant.usage.output));
                        let at = now_hms();
                        let error = assistant.error_message.clone();
                        // A goal work turn that errored must not be judged and
                        // retried on the failure; note it for `AgentEnd`.
                        // A goal still waiting for its first turn did not run.
                        if error.is_some()
                            && self
                                .goal_task
                                .as_ref()
                                .is_some_and(|task| task.first_turn.is_none())
                        {
                            self.goal_errored = true;
                        }
                        if error.is_some()
                            || matches!(
                                assistant.stop_reason,
                                StopReason::Error | StopReason::Aborted
                            )
                        {
                            self.run_failed = true;
                        }
                        // What a failure was, for the run's end; a refusal
                        // carries no error and is no failure to retry.
                        self.last_failure = assistant.classify_failure();
                        // The answer always carries the wall-clock time; a
                        // reasoning block, if any, carries the prefill/generation
                        // indicators (else the answer does). A tool-only turn
                        // (reasoning, no answer text) leaves no answer block.
                        let had_thinking = self.transcript.finish_thinking(&at, cost);
                        let answer_cost = if had_thinking { None } else { cost };
                        self.transcript.finish_assistant(
                            assistant.plain_text(),
                            transcript::shown_error(assistant),
                            answer_cost,
                            at,
                            had_thinking,
                        );
                        cost.map(|cost| Timing::Turn {
                            prefill_ms: cost.prefill_ms,
                            gen_ms: cost.gen_ms,
                        })
                    }
                    // The call's end came first and timed it.
                    Message::ToolResult(result) => self
                        .transcript
                        .tool_duration(&result.tool_call_id)
                        .map(|duration_ms| Timing::Tool {
                            duration_ms,
                            waited_ms: self.transcript.tool_wait(&result.tool_call_id),
                        }),
                };
                if let Some(session) = &mut self.session {
                    if let Err(error) = session.append_timed_message(&message, timing) {
                        log::warn!("agent session write failed: {error}");
                    }
                }
                self.log_run_start();
            }
            AgentEvent::ToolExecutionStart { call } => {
                if let Some(task) = self.goal_task.as_mut() {
                    task.used_tools = true;
                }
                if hands_on(&call) {
                    self.run_handed_on = true;
                }
                self.set_phase(Phase::Tool);
                self.tool_starts.insert(call.id.clone(), Instant::now());
                self.transcript.push(Item::Tool {
                    call,
                    result: None,
                    live: None,
                    at: String::new(),
                    duration_ms: None,
                    waited_ms: None,
                    waiting: false,
                });
            }
            AgentEvent::ToolCallUpdate { call: fuller } => {
                self.transcript.with_tool(&fuller.id.clone(), |item| {
                    if let Item::Tool { call, .. } = item {
                        *call = fuller;
                    }
                });
            }
            AgentEvent::ToolExecutionUpdate {
                tool_call_id,
                update: ToolUpdate::Output(output),
            } => {
                self.transcript.with_tool(&tool_call_id, |item| {
                    if let Item::Tool { live, .. } = item {
                        *live = Some(output);
                    }
                });
            }
            AgentEvent::ToolExecutionEnd { result } => {
                // A subagent's tokens join the session's totals, as its log
                // tells them when that is more than the result says, so they
                // agree with the breakdown; its context was its own, so the
                // context fill stays as it is.
                self.count_spent(&termide_agent_core::Spending::of_result(&result));
                if let Some(path) = changed_file(&result) {
                    self.pending_events
                        .push(PanelEvent::FileChangedOnDisk(path));
                }
                if let Some(items) = termide_agent_core::checklist::of_result(&result) {
                    self.set_checklist(items);
                }
                let id = result.tool_call_id.clone();
                let finished = now_hms();
                // A wait on a permission answer is the call's pause, not its
                // run time.
                self.end_permission_wait();
                // A card still up stays: the calls of one step run side by
                // side, so the one that ended may be another than the one
                // waiting on it. A card no one waits for any more is marked
                // withdrawn and comes down in `tick`.
                let waited = self.transcript.tool_wait(&id).unwrap_or(0);
                let elapsed = self
                    .tool_starts
                    .remove(&id)
                    .map(|start| millis(start.elapsed()).saturating_sub(waited));
                self.transcript.with_tool(&id, |item| {
                    if let Item::Tool {
                        result: slot,
                        live,
                        at,
                        duration_ms,
                        ..
                    } = item
                    {
                        *slot = Some(result);
                        *live = None;
                        *at = finished;
                        *duration_ms = elapsed;
                    }
                });
            }
            AgentEvent::QueueUpdate {
                steering,
                follow_up,
            } => self.set_queued((steering, follow_up)),
            AgentEvent::CompactionStart { prompt_tokens, .. } => {
                // The summary call shows the same prefill and generation lines
                // as a model message, under its own phase.
                self.activity = Some(Activity {
                    prompt_tokens: Some(prompt_tokens),
                    ..Activity::new(Phase::Compact)
                });
                self.notice(
                    termide_i18n::t().agent_notice_compacting(),
                    NoticeKind::Info,
                )
            }
            AgentEvent::CompactionUpdate(event) | AgentEvent::GoalJudgeUpdate(event) => {
                // The summary call and the judge's both show their progress.
                if let Some(activity) = self
                    .activity
                    .as_mut()
                    .filter(|a| matches!(a.phase, Phase::Compact | Phase::Judge))
                {
                    match event {
                        StreamEvent::TextDelta(delta) | StreamEvent::ThinkingDelta(delta) => {
                            activity.first_token.get_or_insert_with(Instant::now);
                            activity.gen_chars += delta.chars().count();
                        }
                        StreamEvent::PrefillProgress {
                            processed,
                            total,
                            cached,
                        } => activity.prefill = Some((processed, total, cached)),
                        StreamEvent::Queued { .. } | StreamEvent::Admitted => {
                            activity.note_queue(&event);
                        }
                        _ => {}
                    }
                }
            }
            AgentEvent::Compacted {
                summary,
                kept,
                tokens_before,
                tokens_after,
                call,
            } => {
                // An agent that says nothing of the context it compacted, in a
                // session it has not yet reported on (a fork's copy branched
                // a moment ago), compacted what the log last stood at.
                let tokens_before = match tokens_before {
                    0 => self.context_tokens,
                    tokens => tokens,
                };
                // The next reply's usage would correct the figure only once
                // the next turn finishes.
                self.context_tokens = tokens_after;
                self.end_compaction();
                self.fork_compacted();
                // The summary's tokens count with the session's; the log
                // keeps them with the compaction.
                self.count_spent(&call.usage);
                self.notice(compacted_notice(tokens_before, kept), NoticeKind::Info);
                // An external agent may compact without saying how: the log
                // then keeps the history whole rather than an empty summary.
                if let Some(session) = self.session.as_mut().filter(|_| !summary.is_empty()) {
                    if let Err(error) = session.append_compaction_with(
                        &summary,
                        tokens_before,
                        kept,
                        Some(tokens_after),
                        Some(call),
                    ) {
                        log::warn!("agent session write failed: {error}");
                    }
                }
                // The conversation is re-read anyway: what is refused can leave
                // the context almost for free once the run is between turns.
                if self.toolset_off != self.context_off {
                    self.context_stale = true;
                }
            }
            AgentEvent::CompactionFailed {
                error,
                tokens_before,
                call,
                reply,
            } => {
                self.end_compaction();
                // A fork's first request goes on the copy left whole.
                self.fork_compacted();
                if let Some(call) = &call {
                    self.count_spent(&call.usage);
                }
                self.notice(
                    termide_i18n::t().agent_notice_compaction_failed_fmt(&error.to_string()),
                    NoticeKind::Warn,
                );
                // A refused summary call goes into the log, so what the
                // model answered can be looked at afterwards; nothing to
                // keep when no call was made.
                if let (Some(call), Some(session)) = (call, &mut self.session) {
                    if let Err(error) =
                        session.append_compaction_failed(&error, tokens_before, call, &reply)
                    {
                        log::warn!("agent session write failed: {error}");
                    }
                }
            }
            AgentEvent::Fitted {
                budget,
                keep_tail,
                steps,
                tokens_before,
                tokens_after,
                ..
            } => {
                self.context_tokens = tokens_after;
                self.notice(fitted_notice(tokens_before, tokens_after), NoticeKind::Info);
                if let Some(session) = &mut self.session {
                    if let Err(error) =
                        session.append_fitted(budget, keep_tail, steps, tokens_before)
                    {
                        log::warn!("agent session write failed: {error}");
                    }
                }
                if self.toolset_off != self.context_off {
                    self.context_stale = true;
                }
            }
            AgentEvent::Spent { by, model, usage } => self.log_spent(by, &model, usage),
            AgentEvent::Checklist { items } => self.set_checklist(items),
            AgentEvent::ExternalSession { agent, session_id } => {
                if let Some(session) = &mut self.session {
                    if let Err(error) = session.append_external_session(&agent, &session_id) {
                        log::warn!("agent session write failed: {error}");
                    }
                }
            }
            // The judge's answer goes into the log whatever came of it, so a
            // goal that ended, went on or paused can be told apart afterwards.
            AgentEvent::GoalJudged {
                outcome,
                reason,
                reply,
            } => {
                self.end_judging();
                // A loop's stop condition was checked, not the goal.
                if std::mem::take(&mut self.loop_judging) {
                    self.on_loop_verdict(outcome, &reason);
                } else {
                    self.log_goal_verdict(Ok((outcome, &reason)), &reply);
                    self.on_goal_verdict(outcome, &reason);
                }
            }
            AgentEvent::GoalJudgeFailed { error, reply } => {
                self.end_judging();
                if std::mem::take(&mut self.loop_judging) {
                    self.on_loop_judge_failed(&error);
                } else {
                    self.log_goal_verdict(Err(&error), &reply);
                    self.on_goal_judge_failed(&error);
                }
            }
            AgentEvent::Handoff { brief } => match brief {
                Ok(text) => {
                    // Offer the brief, with what to do with it; the text is kept
                    // on the card until the choice is made.
                    let t = termide_i18n::t();
                    let form = ChoiceForm::new(
                        t.agent_handoff_ready_title(),
                        vec![
                            t.agent_handoff_save().to_string(),
                            t.agent_handoff_new_session().to_string(),
                        ],
                    )
                    .with_detail(text.clone())
                    .with_cancel(t.agent_handoff_dismiss());
                    self.pending = Some(Pending::Handoff { form, brief: text });
                    self.raise_attention(true);
                }
                Err(error) => self.notice(
                    termide_i18n::t().agent_notice_handoff_failed_fmt(&error.to_string()),
                    NoticeKind::Warn,
                ),
            },
            AgentEvent::ThinkingLoop { report, retrying } => {
                let t = termide_i18n::t();
                if retrying {
                    self.notice(
                        t.agent_notice_thinking_loop_retry_fmt(report.repeats),
                        NoticeKind::Warn,
                    );
                } else {
                    // A goal must not judge and resend a turn that looped
                    // twice: the user decides what comes next, and is called.
                    if self.goal_task.take().is_some() {
                        self.end_judging();
                        self.notice(t.agent_notice_goal_stopped(), NoticeKind::Info);
                    }
                    let thoughts = report
                        .thoughts
                        .iter()
                        .map(|thought| format!("• {thought}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.notice(
                        t.agent_notice_thinking_loop_stopped_fmt(&thoughts),
                        NoticeKind::Warn,
                    );
                }
            }
            AgentEvent::EmptyCutOff { retrying } => {
                let t = termide_i18n::t();
                if retrying {
                    self.notice(t.agent_notice_empty_cut_off_retry(), NoticeKind::Warn);
                } else {
                    // As after a second loop: the user decides what comes next.
                    if self.goal_task.take().is_some() {
                        self.end_judging();
                        self.notice(t.agent_notice_goal_stopped(), NoticeKind::Info);
                    }
                    self.notice(t.agent_notice_empty_cut_off_stopped(), NoticeKind::Warn);
                }
            }
            AgentEvent::ModelAdopted { .. } => self.running_model = None,
            AgentEvent::Refitted { id } => self.refitted(id),
            AgentEvent::Reconnected { id } => {
                if id == self.reconnect_seq {
                    self.running_connection = None;
                }
            }
            AgentEvent::MalformedToolCall => self.notice(
                termide_i18n::t().agent_notice_malformed_call_retry(),
                NoticeKind::Warn,
            ),
            AgentEvent::ReasoningBudget { retrying, .. } => {
                let t = termide_i18n::t();
                if retrying {
                    self.notice(t.agent_notice_reasoning_budget_retry(), NoticeKind::Warn);
                } else {
                    if self.goal_task.take().is_some() {
                        self.end_judging();
                        self.notice(t.agent_notice_goal_stopped(), NoticeKind::Info);
                    }
                    self.notice(t.agent_notice_reasoning_budget_stopped(), NoticeKind::Warn);
                }
            }
        }
    }

    /// Start an external agent anew once a stop before its first reply has
    /// ended (see `restart_due`), on the same session; `true` when it did.
    fn restart_after_early_stop(&mut self) -> bool {
        if !self.restart_due || self.is_busy() {
            return false;
        }
        self.restart_due = false;
        // What the stop took back from the queue stays in the prompt box.
        self.restart_on_session();
        self.notice(
            termide_i18n::t().agent_notice_restarted_after_stop(),
            NoticeKind::Info,
        );
        true
    }

    /// The body of [`Panel::tick`]: drain the runtime's events, poll the
    /// cards, pickers and probes, and run a due `/loop` or `/goal` step.
    pub(crate) fn on_tick(&mut self) -> Vec<PanelEvent> {
        let mut changed = false;
        // A pause's line ticks its length, redrawn once a second; so does a
        // call's wait on a permission question, until the question is gone.
        if let Some(start) = self.pause_start {
            changed |= self.transcript.set_pause_length(millis(start.elapsed()));
        }
        if self.context_stale && !self.is_busy() {
            self.refresh_context();
            changed = true;
        }
        changed |= self.follow_open_sessions();
        changed |= self.poll_recent_sessions();
        changed |= self.check_held();
        changed |= self.poll_parked();
        changed |= self.poll_terminals();
        changed |= self.drop_withdrawn_card();
        changed |= self.ask_graphics();
        changed |= self.pictures_settled();
        if let Some((start, before)) = self.permission_wait {
            if matches!(
                self.pending,
                Some(
                    Pending::Permission { .. }
                        | Pending::Question { .. }
                        | Pending::Suggestion { .. }
                )
            ) {
                changed |= self
                    .transcript
                    .set_tool_wait(before.saturating_add(millis(start.elapsed())), true);
            } else {
                self.end_permission_wait();
                changed = true;
            }
        }
        for event in self.runtime.drain() {
            self.apply(event);
            changed = true;
        }
        self.settle_fork_focus();
        changed |= self.release_fork_first();
        changed |= self.apply_deferred_switches();
        changed |= self.restart_after_early_stop();
        changed |= self.take_reviewer_spent();
        let mut events = self.poll_permissions();
        events.append(&mut self.poll_questions());
        events.append(&mut self.poll_suggestions());
        events.append(&mut self.pending_events);
        events.append(&mut self.poll_resume_listing());
        let tools_changed = self.poll_late_tools();
        changed |= tools_changed;
        // A toolset checklist this panel raised and that still stands open
        // keeps up: what arrived while the user was reading it shows there
        // too, not only in the session.
        if tools_changed && self.toolset_list_open {
            events.push(self.toolset_refresh());
        }
        changed |= self.poll_command();
        changed |= self.poll_shell_job();
        let fetched = self.model_fetch.as_ref().map(Receiver::try_recv);
        match fetched {
            Some(Ok(result)) => {
                self.model_fetch = None;
                events.push(self.model_picker(result));
            }
            Some(Err(mpsc::TryRecvError::Disconnected)) => {
                self.model_fetch = None;
                events.push(self.model_picker(Err(
                    termide_i18n::t().agent_model_request_dropped().to_string(),
                )));
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }
        // The silent context-window probe: adopt the active model's real
        // window when it arrives, and stay quiet on failure.
        match self.context_probe.as_ref().map(Receiver::try_recv) {
            Some(Ok(Ok(models))) => {
                self.context_probe = None;
                changed |= self.adopt_listed_models(&models);
            }
            Some(Ok(Err(_)) | Err(mpsc::TryRecvError::Disconnected)) => {
                self.context_probe = None;
            }
            Some(Err(mpsc::TryRecvError::Empty)) | None => {}
        }
        // An external agent's model becomes known once its handshake finishes
        // (its adapter starts asynchronously): adopt the current model for the
        // banner and the Model chip, and note whether it offers a choice.
        if self.external {
            let models_known = !self.runtime.available_models().is_empty();
            if !self.acp_has_models && models_known {
                self.acp_has_models = true;
                changed = true;
            }
            // The user's picks the agent settled, told before the settings
            // are taken anew so a setting is named as it was picked.
            changed |= self.take_choice_outcomes();
            // The agent's settings may change on their own (a model it falls
            // back to, the efforts a new model offers).
            let options = self.runtime.config_options();
            if options != self.acp_options {
                self.acp_options = options;
                changed = true;
            }
            // Ask once for the session's settings, now the agent has stated
            // its own.
            if !self.pending_acp_choices.is_empty()
                && (models_known || !self.acp_options.is_empty())
            {
                self.apply_acp_choices();
                changed = true;
            }
            if let Some(id) = self.runtime.current_model() {
                if id != self.model.id {
                    self.model.id = id;
                    changed = true;
                }
            }
            // The context's fill and size, as the agent reports them.
            if let Some((used, size)) = self.runtime.context_usage() {
                if (used, size) != (self.context_tokens, self.model.context_window) {
                    self.context_tokens = used;
                    self.model.context_window = size;
                    changed = true;
                }
            }
        }
        // The panel's agent stopped the loop through `jobs`: before anything
        // could start its next run.
        if crate::live::take_loop_stop(self.panel_id) {
            self.stop_loop_by_agent();
            changed = true;
        }
        // A loop whose wait has elapsed starts its next iteration once the
        // panel is free (no run in flight, no card waiting for an answer).
        // The wall clock decides as well, so a sleep does not put it off.
        let due = self.loop_task.as_ref().is_some_and(|t| {
            t.next_at.is_some_and(|at| at <= Instant::now())
                || (t.next_at.is_some()
                    && t.due_ms
                        .is_some_and(|due| due <= termide_agent_core::now_millis()))
        });
        if due && !self.is_busy() && self.pending.is_none() {
            events.extend(self.loop_step());
            changed = true;
        }
        // A failed request whose wait is over is tried again.
        changed |= self.poll_retry_wait();
        // A failure card left open keeps up with the clock: its countdown
        // moves, and a reset that has gone by takes its "wait until" row away.
        changed |= self.refresh_failure_card();
        // A goal whose work turn has finished runs the judge once the panel is
        // free and no judge call is already in flight.
        let judge_due = self
            .goal_task
            .as_ref()
            .is_some_and(|t| !t.judging && t.judge_at.is_some_and(|at| at <= Instant::now()));
        if judge_due && !self.loop_judging && !self.is_busy() && self.pending.is_none() {
            events.extend(self.run_goal_judge());
            changed = true;
        }
        // A loop with a stop condition has its finished run checked the
        // same way, one judge call at a time.
        let goal_judging = self.goal_task.as_ref().is_some_and(|t| t.judging);
        let loop_judge_due = self
            .loop_task
            .as_ref()
            .is_some_and(|t| t.judge_at.is_some_and(|at| at <= Instant::now()));
        if loop_judge_due
            && !self.loop_judging
            && !goal_judging
            && !self.is_busy()
            && self.pending.is_none()
        {
            events.extend(self.run_loop_judge());
            changed = true;
        }
        self.publish_loop();
        // While the agent works, keep the ticking timer and the block's
        // spinner moving without waiting for an event (throttled to ~10 fps).
        // A `/compact` between runs leaves the runtime idle but still works;
        // an external agent still starting spins in place of its model.
        let starting = self.external && self.runtime.is_starting();
        if (self.is_busy() || self.activity.is_some() || starting)
            && self.last_anim.elapsed() >= Duration::from_millis(100)
        {
            self.last_anim = Instant::now();
            changed = true;
        }
        // A loop waiting out its interval counts down in the state strip.
        if self.loop_task.as_ref().is_some_and(|t| t.next_at.is_some())
            && self.last_anim.elapsed() >= Duration::from_secs(1)
        {
            self.last_anim = Instant::now();
            changed = true;
        }
        changed |= self.settle_restored();
        changed |= self.settle_watch();
        // The tasks handed over to show in panels of their own get them.
        for (call, session) in crate::live::take_wanted(self.panel_id) {
            events.push(PanelEvent::ShowDelegate {
                panel: self.panel_id,
                call,
                session,
            });
        }
        // A goal or loop started, stepped or stopped is written to the log,
        // so a session reopened later offers to carry it on — between runs,
        // so nothing comes between a request's start and its message.
        if !self.is_busy() {
            self.sync_autorun();
        }
        if changed || !events.is_empty() {
            events.push(PanelEvent::NeedsRedraw);
        }
        events
    }
}

/// Whether `call` passes the turn to another agent: a `send_message`, or a
/// `start_session` whose answer comes later or not at all (`reply` other
/// than `wait`; a session shown in a panel answers later by default). An
/// external agent reports termide's tools as `mcp__<server>__<tool>`.
fn hands_on(call: &ToolCall) -> bool {
    let name = call.name.rsplit("__").next().unwrap_or(&call.name);
    let arg = |key: &str| call.arguments.get(key).and_then(serde_json::Value::as_str);
    match name {
        "send_message" => true,
        "start_session" => match arg("reply") {
            Some(reply) => reply != "wait",
            None => arg("show") == Some("panel"),
        },
        _ => false,
    }
}

/// The file a successful `edit` or `write` changed, from the result details,
/// so open editors can follow it without waiting for the watcher.
pub(crate) fn changed_file(result: &ToolResultMessage) -> Option<PathBuf> {
    if result.is_error || !matches!(result.tool_name.as_str(), "edit" | "write") {
        return None;
    }
    result
        .details
        .as_ref()?
        .get("path")?
        .as_str()
        .map(PathBuf::from)
}

impl AgentPanel {
    /// Add to the session's totals what the `auto` mode reviewers spent
    /// since the last look — the panel's own, its external agent's and the
    /// one of the tools it serves; a subagent's counts in its task instead.
    /// The context fill stays: a review is a call of its own. `true` when
    /// there was anything.
    pub(crate) fn take_reviewer_spent(&mut self) -> bool {
        let spent = self.reviewer.spent.take_by_model();
        if spent.is_empty() {
            return false;
        }
        for (model, usage) in spent {
            self.log_spent(Spender::Reviewer, &model, usage);
        }
        true
    }

    /// Count what a side call of `by`'s spent on `model` with the session's
    /// totals, and log it so a reopened session counts it again.
    fn log_spent(&mut self, by: Spender, model: &str, usage: Usage) {
        if usage.total() == 0 {
            return;
        }
        self.count_spent(&usage);
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_spent(by, model, usage) {
                log::warn!("agent session write failed: {error}");
            }
        }
    }

    /// Add `usage` to the session's totals: what the cache served apart
    /// from what is billed in full.
    pub(crate) fn count_spent(&mut self, usage: &Usage) {
        self.session_input += usage.uncached();
        self.session_cached += usage.cache_read;
        self.session_output += usage.output;
    }

    /// Log an external agent's context fill as it stands, when it changed
    /// since it was last logged: a reopened session shows it from there.
    pub(crate) fn log_context_fill(&mut self) {
        if !self.external {
            return;
        }
        let Some(fill) = self.runtime.context_usage() else {
            return;
        };
        if self.context_logged == Some(fill) {
            return;
        }
        self.context_logged = Some(fill);
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_context_fill(fill.0, fill.1) {
                log::warn!("agent session write failed: {error}");
            }
        }
    }

    /// Take `items` as the agent's checklist, logged when it changed, so a
    /// reopened session shows it as it stood.
    pub(crate) fn set_checklist(&mut self, items: Vec<termide_agent_core::ChecklistItem>) {
        if items == self.checklist {
            return;
        }
        if let Some(session) = &mut self.session {
            if let Err(error) = session.append_checklist(&items) {
                log::warn!("agent session write failed: {error}");
            }
            // The agent's reminder reads the same list.
            termide_agent_core::checklist::remember(session.id(), &items);
        }
        self.checklist = items;
    }

    /// Start the checklist at what the log says it last was.
    pub(crate) fn seed_checklist(&mut self) {
        self.checklist = self
            .session
            .as_ref()
            .map(crate::Session::checklist)
            .unwrap_or_default();
        if let Some(session) = &self.session {
            termide_agent_core::checklist::remember(session.id(), &self.checklist);
        }
    }

    /// Start the context's fill at how full the log says it last stood, an
    /// external agent's window with it; nothing known, at nothing.
    pub(crate) fn seed_context(&mut self) {
        let fill = self.session.as_ref().and_then(crate::Session::context_fill);
        self.context_tokens = fill.map_or(0, |(used, _)| used);
        self.context_logged = None;
        if let Some((used, Some(size))) = fill {
            self.context_logged = Some((used, size));
            if size > 0 {
                self.model.context_window = size;
            }
        }
    }

    /// Start the session's totals at what its log says it spent, its
    /// subagents' logs read as the session info reads them.
    pub(crate) fn seed_spent(&mut self) {
        let total = self
            .session
            .as_ref()
            .map(|session| session.spending_with_subagents().total())
            .unwrap_or_default();
        self.session_input = total.uncached();
        self.session_cached = total.cache_read;
        self.session_output = total.output;
    }
}
