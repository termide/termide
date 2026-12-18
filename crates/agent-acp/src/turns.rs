//! Turns: sending a prompt or a retry, what the agent does on its own
//! between them, and closing the assistant message of each.

use super::*;

impl Shared {
    /// Start the next queued turn when the session is ready and no turn is
    /// running; report a failed connection as a failed answer.
    pub(crate) fn kick(self: &Arc<Self>) {
        if !self.busy.load(Ordering::Acquire) {
            return;
        }
        let session_id = match &*self.conn.lock().unwrap_or_else(PoisonError::into_inner) {
            Conn::Starting => return,
            Conn::Ready { session_id } => session_id.clone(),
            Conn::Failed(error) => {
                // The queue stays: the agent cannot take it, and a restart
                // drops this runtime, so the panel takes it back into the
                // prompt box with [`Backend::take_queued`].
                self.retry_pending.store(false, Ordering::Release);
                let _ = self.events.send(AgentEvent::MessageEnd(Message::Assistant(
                    AssistantMessage::failed(
                        ACP_PROVIDER,
                        &self.name,
                        StopReason::Error,
                        error.clone(),
                    ),
                )));
                let _ = self.events.send(AgentEvent::AgentEnd);
                self.busy.store(false, Ordering::Release);
                return;
            }
        };
        // Decided under the queue's lock, which `prompt` and `retry` claim a
        // turn under: a turn seen claimed has its message or retry in place.
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if self.retry_pending.swap(false, Ordering::AcqRel) {
            drop(queue);
            let prompt = self.retry_blocks();
            let this = Arc::clone(self);
            std::thread::spawn(move || this.run_retry(&session_id, prompt));
            return;
        }
        // What the user typed while the agent worked goes as one turn: it is
        // usually one thought written in pieces. A command's output or
        // another agent's message goes on its own, keeping its mark.
        let message = {
            let run = UserMessage::merged_run(queue.iter());
            UserMessage::merge(queue.drain(..run).collect())
        };
        drop(queue);
        let Some(message) = message else {
            let _ = self.events.send(AgentEvent::AgentEnd);
            self.busy.store(false, Ordering::Release);
            // A message a turn did not take back after all (see
            // [`Self::requeue`]) may have arrived meanwhile: it runs now.
            self.run_queued();
            // Output that came after the turn's answer, before it was
            // closed, is the agent going on by itself; so is a call it moved
            // to the background, which it takes up again once it ends.
            let late = self.serving_call()
                || self
                    .open_message
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_some()
                || !self
                    .calls
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .open
                    .is_empty();
            if late {
                self.begin_unsolicited();
            }
            return;
        };
        let this = Arc::clone(self);
        std::thread::spawn(move || this.run_turn(&session_id, message));
    }

    /// Claude Code runs on termide's system prompt, fixed when its session
    /// started, so plan mode never goes into it, where it would outlive the
    /// mode: a turn in plan mode the agent was not told of opens with the
    /// instructions, the first after the mode went off with `leave`, as a
    /// note kept out of the session log. Codex and Gemini CLI are switched
    /// to their own modes instead.
    pub(crate) fn plan_switch_note(&self) -> Option<String> {
        if self.flavor != AcpFlavor::ClaudeCode {
            return None;
        }
        let on = self.mode.get() == Mode::Plan;
        let now = if on { ToldPlan::On } else { ToldPlan::Off };
        let told = ToldPlan::from(self.told_plan.load(Ordering::Acquire));
        // What the agent holds, as `switch_note` takes it: instructions not
        // known to be off. A stale state tells the current one again.
        let holds_plan = match told {
            ToldPlan::On => true,
            ToldPlan::Never | ToldPlan::Off => false,
            ToldPlan::Stale => !on,
        };
        if told != ToldPlan::Never || on {
            self.told_plan.store(now as u8, Ordering::Release);
        }
        let note = self.plan.switch_note(holds_plan, on)?;
        Some(format!("<system-reminder>\n{note}\n</system-reminder>"))
    }

    /// What the agent was told of plan mode may be gone from its context —
    /// it compacted, or a session of its was resumed — so the next turn
    /// tells it again. A session never told of plan mode needs nothing.
    #[expect(
        deprecated,
        reason = "fetch_update's new name, try_update, is younger than the workspace's MSRV"
    )]
    pub(crate) fn plan_told_stale(&self) {
        let _ = self
            .told_plan
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |told| {
                (told != ToldPlan::Never as u8).then_some(ToldPlan::Stale as u8)
            });
    }

    /// Claude Code's prompt speaks of the tools its session started with: a
    /// change of termide's tools since — one switched off or on, an MCP
    /// server's that came or went — opens the next turn with a note of it,
    /// kept out of the session log like the plan note.
    pub(crate) fn tools_note(&self) -> Option<String> {
        let served = self
            .served_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut told = self
            .told_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let before = told.as_mut()?;
        let named = |names: Vec<&String>| {
            names
                .iter()
                .map(|name| format!("{HOST_TOOL_PREFIX}{name}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let added = named(served.difference(before).collect());
        let removed = named(before.difference(&served).collect());
        if added.is_empty() && removed.is_empty() {
            return None;
        }
        *before = served;
        let mut note = String::from("Your tools changed since your instructions were written.");
        if !added.is_empty() {
            note.push_str(&format!(" Now available: {added}."));
        }
        if !removed.is_empty() {
            note.push_str(&format!(
                " No longer available, do not call them: {removed}."
            ));
        }
        Some(format!("<system-reminder>\n{note}\n</system-reminder>"))
    }

    pub(crate) fn run_turn(self: &Arc<Self>, session_id: &str, message: UserMessage) {
        let _ = self.events.send(AgentEvent::TurnStart);
        self.intent.record_user(&message);
        let _ = self
            .events
            .send(AgentEvent::MessageEnd(Message::User(message.clone())));
        // What this turn took is no longer waiting: the panel's queue strip
        // drops it now, not when the turn ends.
        let queued = self
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        let _ = self.events.send(AgentEvent::QueueUpdate {
            steering: queued,
            follow_up: 0,
        });
        let text = message.framed_text();
        let mut prompt = Vec::new();
        // Kept out of the log, like the plan note: the log holds the
        // conversation itself.
        if let Some(recap) = self.take_recap() {
            prompt.push(json!({ "type": "text", "text": recap }));
        }
        for note in [self.plan_switch_note(), self.tools_note()]
            .into_iter()
            .flatten()
        {
            prompt.push(json!({ "type": "text", "text": note }));
        }
        prompt.push(json!({ "type": "text", "text": text }));
        prompt.extend(self.image_blocks(&message));
        self.send_turn(session_id, prompt);
    }

    /// `message`'s images as ACP image blocks, when the agent takes them.
    pub(crate) fn image_blocks(&self, message: &UserMessage) -> Vec<Value> {
        if !self.takes_images.load(Ordering::Acquire) {
            return Vec::new();
        }
        message
            .images()
            .map(|(media_type, data)| {
                json!({ "type": "image", "mimeType": media_type, "data": data })
            })
            .collect()
    }

    /// A turn that tries the last failed one again: no new message is
    /// logged, the blocks go as they are.
    pub(crate) fn run_retry(self: &Arc<Self>, session_id: &str, prompt: Vec<Value>) {
        let _ = self.events.send(AgentEvent::TurnStart);
        self.send_turn(session_id, prompt);
    }

    /// What a retry sends: the failed turn's blocks again when it called no
    /// tool, so nothing it did is done twice; otherwise a note asking the
    /// agent to go on from where it stopped — after the recap of the
    /// conversation, when a restarted agent has not been told it yet.
    pub(crate) fn retry_blocks(&self) -> Vec<Value> {
        let last = self
            .last_prompt
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(prompt) = last.filter(|_| !self.turn_acted.load(Ordering::Acquire)) {
            return prompt;
        }
        let mut blocks = Vec::new();
        if let Some(recap) = self.take_recap() {
            blocks.push(json!({ "type": "text", "text": recap }));
        }
        blocks.push(json!({ "type": "text", "text": RETRY_NOTE }));
        blocks
    }

    /// Send a turn's blocks and close the turn when the agent answers.
    pub(crate) fn send_turn(self: &Arc<Self>, session_id: &str, prompt: Vec<Value>) {
        let unrecorded = self
            .unrecorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(id) = unrecorded {
            let _ = self.events.send(AgentEvent::ExternalSession {
                agent: self.name.clone(),
                session_id: id,
            });
        }
        *self
            .last_prompt
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(prompt.clone());
        self.turn_acted.store(false, Ordering::Release);
        self.granted_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.turn_running.store(true, Ordering::Release);
        let result = self.request_classified(
            "session/prompt",
            json!({
                "sessionId": session_id,
                "prompt": prompt
            }),
            Duration::from_secs(60 * 60 * 24),
        );
        self.turn_running.store(false, Ordering::Release);
        if result.is_ok() {
            *self
                .last_prompt
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = None;
        }
        let (stop, error) = match &result {
            Ok(value) => turn_stop(value["stopReason"].as_str()),
            Err(failure) => (StopReason::Error, Some(failure.text.clone())),
        };
        let failure = result.as_ref().err().map(|failure| {
            let mut class = failure.class;
            // The reset Claude Code reported is exact; one read from the
            // text is not (a time of day without its zone).
            if matches!(
                class.kind,
                FailureKind::RateLimited | FailureKind::QuotaExhausted
            ) {
                if let Some(at) = *self
                    .limit_reset
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                {
                    class.resets_at = Some(at);
                }
            }
            class
        });
        let usage = result
            .as_ref()
            .map(|value| usage_of(value, self.flavor))
            .unwrap_or_default();
        if let Ok(value) = &result {
            for (model, beyond) in usage_beyond(value, &usage, &self.model_name()) {
                self.report_spent_on(Spender::AgentInternal, model, beyond);
            }
        }
        // A compaction the turn ended in the middle of: an adapter reporting
        // it as a made-up call never ends it then.
        self.end_compaction("cancelled", None, None);
        self.close_unfinished_calls();
        self.close_message_with(stop, error, failure, usage);
        self.flush_steered();
        let _ = self.events.send(AgentEvent::TurnEnd);
        if self.cancel.is_cancelled() {
            self.queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        }
        let queued = self
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        let _ = self.events.send(AgentEvent::QueueUpdate {
            steering: queued + self.in_flight(),
            follow_up: 0,
        });
        self.kick();
    }

    /// Note what the agent streams; output with no run on starts one of the
    /// agent's own (see [`Self::unsolicited`]).
    pub(crate) fn note_update(self: &Arc<Self>, update: &Value) {
        let kind = update["sessionUpdate"].as_str().unwrap_or("");
        if self.service
            || self.replaying.load(Ordering::Acquire)
            || !matches!(
                kind,
                "agent_message_chunk"
                    | "agent_thought_chunk"
                    | "tool_call"
                    | "tool_call_update"
                    | "plan"
            )
        {
            return;
        }
        *self
            .last_update
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
        self.last_was_text
            .store(kind == "agent_message_chunk", Ordering::Release);
        if !self.busy.load(Ordering::Acquire)
            && matches!(
                *self.conn.lock().unwrap_or_else(PoisonError::into_inner),
                Conn::Ready { .. }
            )
        {
            self.begin_unsolicited();
        }
    }

    /// The calls the agent moved to the background that the server still
    /// runs, each matched to one running call; those it no longer runs are
    /// dropped.
    pub(crate) fn background_calls(&self) -> Vec<BackgroundCall> {
        let mut running = self
            .mcp_server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(McpServer::running_calls)
            .unwrap_or_default();
        let mut calls = Vec::new();
        self.background
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|call| {
                let Some(at) = running_one(call, &running) else {
                    return false;
                };
                let elapsed = running.remove(at).elapsed;
                calls.push(BackgroundCall {
                    call: call.clone(),
                    elapsed,
                });
                true
            });
        calls.sort_by_key(|call| std::cmp::Reverse(call.elapsed));
        calls
    }

    /// Whether termide's MCP server runs a call for the agent. Claude Code
    /// closes a call it moved to the background, but the command goes on.
    pub(crate) fn serving_call(&self) -> bool {
        self.mcp_server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(McpServer::is_running)
    }

    /// Open a run for the agent working by itself, and watch for its end:
    /// the agent quiet long enough with no call open, its own or one
    /// termide's MCP server still runs for it.
    pub(crate) fn begin_unsolicited(self: &Arc<Self>) {
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        self.unsolicited.store(true, Ordering::Release);
        *self
            .last_update
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
        self.cancel.reset();
        let _ = self.events.send(AgentEvent::AgentStart);
        let this = Arc::clone(self);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(100));
            if !this.unsolicited.load(Ordering::Acquire) {
                return;
            }
            let failed = matches!(
                *this.conn.lock().unwrap_or_else(PoisonError::into_inner),
                Conn::Failed(_)
            );
            // A call termide still runs for the agent counts as its work:
            // the quiet is counted from its end, which the agent then takes up.
            let serving = this.serving_call();
            if serving {
                *this
                    .last_update
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Instant::now();
                this.last_was_text.store(false, Ordering::Release);
            }
            let quiet = Duration::from_millis(if this.last_was_text.load(Ordering::Acquire) {
                this.quiet_after_text_ms.load(Ordering::Acquire)
            } else {
                this.quiet_ms.load(Ordering::Acquire)
            });
            let open = !this
                .calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .open
                .is_empty()
                || !this
                    .announced
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_empty()
                || serving;
            let silent = this
                .last_update
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .elapsed()
                >= quiet;
            if failed || (silent && !open) {
                this.finish_unsolicited(StopReason::Stop, None);
                return;
            }
        });
    }

    /// Close the agent's own run, as a turn's end closes ours; a message
    /// that waits then goes as the next turn.
    pub(crate) fn finish_unsolicited(self: &Arc<Self>, stop: StopReason, error: Option<String>) {
        if !self.unsolicited.swap(false, Ordering::AcqRel) {
            return;
        }
        self.close_unfinished_calls();
        self.close_message(stop, error);
        self.flush_steered();
        if self.cancel.is_cancelled() {
            self.queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        }
        self.report_queue();
        self.kick();
    }

    /// Tell the panel how many messages wait.
    pub(crate) fn report_queue(&self) {
        let _ = self.events.send(AgentEvent::QueueUpdate {
            steering: self.waiting(),
            follow_up: 0,
        });
    }

    /// How many messages wait, as the panel counts them.
    pub(crate) fn waiting(&self) -> usize {
        let queued = self
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        let running = self.busy.load(Ordering::Acquire);
        // While the session is starting, the first message is the run's own;
        // once the agent is gone, every message only waits to be taken back.
        let own = !running && queued > 0 && !self.failed();
        queued.saturating_sub(usize::from(own)) + self.in_flight()
    }

    /// Whether the connection failed: the agent takes nothing more.
    pub(crate) fn failed(&self) -> bool {
        matches!(
            *self.conn.lock().unwrap_or_else(PoisonError::into_inner),
            Conn::Failed(_)
        )
    }

    /// The messages handed to the running turn and not yet logged: they
    /// still show as waiting, so a message typed during a turn stays in
    /// sight until it takes its place in the transcript.
    pub(crate) fn in_flight(&self) -> usize {
        self.steering_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
            + self
                .steered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len()
    }

    /// Finish the assistant message being streamed, or make one for an
    /// error, so the transcript and the log get a complete message.
    pub(crate) fn close_message(&self, stop: StopReason, error: Option<String>) {
        self.close_message_with(stop, error, None, Usage::default());
    }

    /// [`Self::close_message`], with the failure classified and the turn's
    /// token usage when the agent reported it.
    pub(crate) fn close_message_with(
        &self,
        stop: StopReason,
        error: Option<String>,
        failure: Option<Failure>,
        usage: Usage,
    ) {
        let text = self
            .open_message
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let thought = std::mem::take(
            &mut *self
                .open_thought
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        if text.is_none() && error.is_none() {
            return;
        }
        let mut content = Vec::new();
        if !thought.is_empty() {
            content.push(AssistantContent::thinking(thought));
        }
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            content.push(AssistantContent::Text { text });
        }
        let message = AssistantMessage {
            content,
            stop_reason: stop,
            usage,
            provider: ACP_PROVIDER.into(),
            model: self.model_name(),
            error_message: error,
            failure,
            timestamp: now_millis(),
        };
        let _ = self
            .events
            .send(AgentEvent::MessageEnd(Message::Assistant(message)));
    }

    /// Tell the panel what a side request of `by`'s spent, credited to the
    /// session's model, so the log keeps it.
    pub(crate) fn report_spent(&self, by: Spender, usage: Usage) {
        self.report_spent_on(by, self.model_name(), usage);
    }

    /// [`Self::report_spent`] on `model`.
    pub(crate) fn report_spent_on(&self, by: Spender, model: String, usage: Usage) {
        if usage.total() > 0 {
            let _ = self.events.send(AgentEvent::Spent { by, model, usage });
        }
    }

    /// The model to credit a message to: the agent's current one, or the
    /// agent's name while it has named none.
    pub(crate) fn model_name(&self) -> String {
        self.current_model
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .unwrap_or_else(|| self.name.clone())
    }
}

/// What a retry tells an agent whose failed turn had already called tools,
/// in place of sending the request again.
pub(crate) const RETRY_NOTE: &str = "<system-reminder>\nYour previous turn ended with an error before it finished. Carry on with the last request from where it stopped.\n</system-reminder>";

/// What Claude Code was last told of plan mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum ToldPlan {
    /// Nothing: the session has not been in plan mode.
    Never,
    /// The instructions, not taken back since.
    On,
    /// `leave`, after the instructions.
    Off,
    /// Something it may no longer hold: the next turn tells it the mode.
    Stale,
}

impl From<u8> for ToldPlan {
    fn from(value: u8) -> Self {
        match value {
            1 => Self::On,
            2 => Self::Off,
            3 => Self::Stale,
            _ => Self::Never,
        }
    }
}

/// How long an agent working by itself must stay quiet after its answer
/// text, and after anything else, before its run is taken as over.
pub(crate) const UNSOLICITED_QUIET_AFTER_TEXT: Duration = Duration::from_secs(5);

pub(crate) const UNSOLICITED_QUIET: Duration = Duration::from_secs(30);

/// How a turn the agent ended with `stop_reason` closes, and the error it
/// shows. A cancelled turn reads as the built-in loop's: an aborted message.
/// A refusal or a turn the agent's own request limit cut off is no finished
/// answer: it ends as an error that says so, even with no text before it.
pub(crate) fn turn_stop(stop_reason: Option<&str>) -> (StopReason, Option<String>) {
    match stop_reason {
        Some("cancelled") => (StopReason::Aborted, Some("aborted".to_string())),
        Some("max_tokens") => (StopReason::Length, None),
        Some("refusal") => (
            StopReason::Error,
            Some("The model declined to answer (refusal).".to_string()),
        ),
        Some("max_turn_requests") => (
            StopReason::Error,
            Some(
                "The agent stopped the turn at its limit of model requests \
                 (max_turn_requests)."
                    .to_string(),
            ),
        ),
        _ => (StopReason::Stop, None),
    }
}
