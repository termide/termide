//! Steering a running turn and the queue of prompts behind it.

use super::*;

impl Shared {
    /// Hand `message`, which waits in the queue, to the turn the agent is
    /// running. Taken, it is logged as the built-in loop logs a steering
    /// message; refused — the turn ended meanwhile, or the agent asks for a
    /// prompt — it waits for the next turn as before. A message the user or
    /// the turn's end took from the queue first is left alone.
    pub(crate) fn steer_now(self: &Arc<Self>, message: UserMessage) {
        {
            let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(index) = queue.iter().position(|queued| *queued == message) else {
                return;
            };
            if !self.turn_running.load(Ordering::Acquire) {
                return;
            }
            queue.remove(index);
        }
        let Ok(session_id) = self.session_id() else {
            self.requeue(message);
            return;
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut prompt = vec![json!({ "type": "text", "text": message.framed_text() })];
        prompt.extend(self.image_blocks(&message));
        self.steering_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, message);
        let request = json!({
            "jsonrpc": "2.0", "id": id, "method": "_session/steering",
            "params": {
                "sessionId": session_id,
                "prompt": prompt,
                "_meta": { "steering": { "idleBehavior": "promptRequired" } },
            },
        });
        if self.write(&request).is_err() {
            let message = self
                .steering_out
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            if let Some(message) = message {
                self.requeue(message);
            }
        }
    }

    /// The agent's answer to a `_session/steering` request, `reply` being
    /// its result or error.
    pub(crate) fn steering_answered(self: &Arc<Self>, message: UserMessage, reply: &Value) {
        match reply["result"]["outcome"].as_str() {
            // `startedNewTurn`: an agent that ignores the idle behaviour
            // asked for began a turn of its own with it.
            Some("injected" | "startedNewTurn") => {
                self.steered
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(message);
                self.report_queue();
                self.flush_steered();
            }
            _ => {
                log::debug!("acp {}: steering refused: {reply}", self.name);
                self.requeue(message);
            }
        }
    }

    /// Log the messages the running turn took, once it has no call open:
    /// the text streamed before them closes first.
    pub(crate) fn flush_steered(&self) {
        let open = !self
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .open
            .is_empty();
        if open {
            return;
        }
        let steered =
            std::mem::take(&mut *self.steered.lock().unwrap_or_else(PoisonError::into_inner));
        if steered.is_empty() {
            return;
        }
        self.close_message(StopReason::Stop, None);
        for message in steered {
            self.intent.record_user(&message);
            let _ = self
                .events
                .send(AgentEvent::MessageEnd(Message::User(message)));
        }
        self.report_queue();
    }

    /// The agent writes again while messages it took wait to be logged: it
    /// has gone on from the calls still open. Claude Code drops a call it
    /// was streaming when a message comes in, and never answers it; left
    /// open, it held the message out of the transcript until the turn's
    /// end, logged after the answer it got.
    pub(crate) fn steered_on(&self) {
        let waiting = !self
            .steered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty();
        if !waiting {
            return;
        }
        self.close_open_calls("The agent went on without this call.");
        self.flush_steered();
    }

    /// Put back a message the running turn did not take, first in line, and
    /// start a turn for it when none is running.
    pub(crate) fn requeue(self: &Arc<Self>, message: UserMessage) {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(0, message);
        self.report_queue();
        self.run_queued();
    }

    /// Start a turn for what waits in the queue, when no run is on.
    pub(crate) fn run_queued(self: &Arc<Self>) {
        let waiting = !self
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty();
        if waiting
            && self
                .busy
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            self.cancel.reset();
            let _ = self.events.send(AgentEvent::AgentStart);
            self.kick();
        }
    }

    /// Hand the running turn the messages that waited for its compaction.
    pub(crate) fn steer_held(self: &Arc<Self>) {
        if !self.steering.load(Ordering::Acquire) || !self.turn_running.load(Ordering::Acquire) {
            return;
        }
        let held = self
            .queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for message in held {
            self.steer_now(message);
        }
    }
}
