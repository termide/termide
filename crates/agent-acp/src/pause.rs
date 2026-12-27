//! Stopping a run at a step boundary, for the session to go on elsewhere.
//!
//! The agent runs its own loop and has no pause to ask for. What termide
//! sees of its steps is their calls: once every call made has its result,
//! the turn is cancelled before the model's next reply amounts to anything,
//! and the log ends on the results, as the built-in loop's does at a pause.

use super::*;
use termide_agent_core::LockExt;

/// Where a stop at a step boundary stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Pause {
    /// None asked for.
    #[default]
    None,
    /// Asked for: the step under way finishes first.
    Asked,
    /// The turn was cancelled at the boundary and has not ended yet;
    /// `withdrawn` when the run is to go on after all.
    Cutting { withdrawn: bool },
    /// The run stands at the boundary, `mid_turn` when its turn was cut.
    Paused { mid_turn: bool },
}

impl Shared {
    pub(crate) fn is_paused(&self) -> bool {
        matches!(*self.pause.lock_ok(), Pause::Paused { .. })
    }

    /// Whether the turn was cancelled at a boundary and is ending: it takes
    /// no message any more.
    pub(crate) fn is_cutting(&self) -> bool {
        matches!(*self.pause.lock_ok(), Pause::Cutting { .. })
    }

    /// Forget a pause asked for or stood at: a new run starts.
    pub(crate) fn clear_pause(&self) {
        *self.pause.lock_ok() = Pause::None;
    }

    /// A call of the agent's ended: cut the run here when a pause is asked
    /// for and the step is over. It is not while another call has no result,
    /// one moved to the background included, whose work a restart would
    /// lose, nor while a message is on its way into the turn.
    pub(crate) fn pause_at_boundary(self: &Arc<Self>) {
        let asked = *self.pause.lock_ok() == Pause::Asked;
        if !asked
            || !self.calls.lock_ok().open.is_empty()
            || !self.announced.lock_ok().is_empty()
            || self.serving_call()
            || self.in_flight() > 0
        {
            return;
        }
        let Ok(session_id) = self.session_id() else {
            return;
        };
        {
            let mut pause = self.pause.lock_ok();
            if *pause != Pause::Asked {
                return;
            }
            *pause = Pause::Cutting { withdrawn: false };
        }
        let _ = self.notify("session/cancel", json!({ "sessionId": session_id }));
        // No turn of ours answers the cancel of the agent's own run.
        if self.unsolicited.swap(false, Ordering::AcqRel) {
            self.drop_partial_reply();
            self.close_unfinished_calls();
            self.settle_cut();
        }
    }

    /// Whether the turn that just ended was cut at the boundary; `finished`
    /// when it ended by itself all the same, before the cancel reached it.
    pub(crate) fn was_cut(&self, finished: bool) -> bool {
        !finished
            && !self.cancel.is_cancelled()
            && matches!(*self.pause.lock_ok(), Pause::Cutting { .. })
    }

    /// Leave out what the model wrote past the boundary: a fragment the next
    /// reply writes anew.
    pub(crate) fn drop_partial_reply(&self) {
        self.open_message.lock_ok().take();
        self.open_thought.lock_ok().clear();
        self.announced.lock_ok().clear();
    }

    /// The cut turn is closed: stand at the pause, or go on at once when it
    /// was withdrawn meanwhile.
    pub(crate) fn settle_cut(self: &Arc<Self>) {
        if *self.pause.lock_ok() == (Pause::Cutting { withdrawn: true }) {
            self.clear_pause();
            self.carry_on_pending.store(true, Ordering::Release);
            self.retry_pending.store(true, Ordering::Release);
            self.kick();
            return;
        }
        self.stand_paused(true);
    }

    /// A turn ended by itself: with a pause asked for and messages waiting,
    /// the run stops here rather than taking them. `true` when it did.
    pub(crate) fn pause_between_turns(&self) -> bool {
        {
            // The queue's lock first, as where a prompt claims a turn.
            let queue = self.queue.lock_ok();
            let mut pause = self.pause.lock_ok();
            // A cancel that came too late to cut the turn is still a pause
            // asked for.
            if *pause == (Pause::Cutting { withdrawn: false }) {
                *pause = Pause::Asked;
            } else if matches!(*pause, Pause::Cutting { .. }) {
                *pause = Pause::None;
            }
            if *pause != Pause::Asked
                || self.cancel.is_cancelled()
                || self.failed()
                || queue.is_empty()
            {
                return false;
            }
        }
        self.stand_paused(false);
        true
    }

    fn stand_paused(&self, mid_turn: bool) {
        *self.pause.lock_ok() = Pause::Paused { mid_turn };
        let _ = self.events.send(AgentEvent::Paused);
        let _ = self.events.send(AgentEvent::AgentEnd);
        self.busy.store(false, Ordering::Release);
    }

    pub(crate) fn ask_pause(&self) {
        let mut pause = self.pause.lock_ok();
        match *pause {
            Pause::None if self.busy.load(Ordering::Acquire) => *pause = Pause::Asked,
            Pause::Cutting { withdrawn: true } => *pause = Pause::Cutting { withdrawn: false },
            _ => {}
        }
    }

    pub(crate) fn withdraw_pause(&self) {
        let mut pause = self.pause.lock_ok();
        match *pause {
            Pause::Asked => *pause = Pause::None,
            Pause::Cutting { .. } => *pause = Pause::Cutting { withdrawn: true },
            Pause::None | Pause::Paused { .. } => {}
        }
    }

    /// Carry the paused run on in the same session: a cut turn is asked to
    /// go on, and the messages that waited follow.
    pub(crate) fn resume_paused(self: &Arc<Self>) -> Result<(), PromptError> {
        if self.failed() {
            return Err(PromptError::Stopped);
        }
        {
            // Claimed under the queue's lock, as a prompt is.
            let _queue = self.queue.lock_ok();
            let mut pause = self.pause.lock_ok();
            let Pause::Paused { mid_turn } = *pause else {
                return Err(PromptError::Unsupported);
            };
            if self
                .busy
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Err(PromptError::Busy);
            }
            *pause = Pause::None;
            self.carry_on_pending.store(mid_turn, Ordering::Release);
            self.retry_pending.store(mid_turn, Ordering::Release);
            self.cancel.reset();
            let _ = self.events.send(AgentEvent::AgentStart);
        }
        self.kick();
        Ok(())
    }
}

/// What an agent whose turn was cut at a step boundary is told when it goes
/// on after all.
pub(crate) const CARRY_ON_NOTE: &str = "<system-reminder>\nYour previous turn was paused between two steps. Carry on with the last request from where it stopped.\n</system-reminder>";
