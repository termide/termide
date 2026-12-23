//! What a panel keeps of a fork: the focus of the one it is about to make,
//! and, in the panel opened on a copy, the first request held back until the
//! copy is compacted. The panel decides and sends; this keeps where it is.

use std::time::Instant;

use termide_agent_core::UserMessage;

/// How far the compaction a fork's first request waits for has come.
#[derive(Debug, Default)]
enum Compaction {
    /// None is wanted, or it is over.
    #[default]
    Settled,
    /// An external agent's, until it has started and it is known whether its
    /// own `/compact` can take the focus; with the moment the agent was first
    /// seen started.
    AwaitingAgent {
        focus: String,
        started: Option<Instant>,
    },
    UnderWay,
}

/// The forks a panel has to do with; see [`crate::AgentPanel::start_fork`].
#[derive(Debug, Default)]
pub(crate) struct Fork {
    /// The focus `/fork <focus>` asked for, until its confirmation comes.
    asked_focus: Option<String>,
    /// This fork's first request, held back while the copy is compacted.
    first: Option<UserMessage>,
    compaction: Compaction,
}

impl Fork {
    /// The user is asked whether to fork, the copy to be compacted on
    /// `focus`.
    pub(crate) fn ask(&mut self, focus: Option<String>) {
        self.asked_focus = focus;
    }

    /// The fork was confirmed: the focus it was asked for with.
    pub(crate) fn take_asked_focus(&mut self) -> Option<String> {
        self.asked_focus.take()
    }

    /// Hold the copy's first request, nothing being compacted yet.
    pub(crate) fn hold(&mut self, first: Option<UserMessage>) {
        self.first = first;
        self.compaction = Compaction::Settled;
    }

    /// The copy is to be compacted on `focus` by its external agent, once
    /// that has started.
    pub(crate) fn await_agent(&mut self, focus: String) {
        self.compaction = Compaction::AwaitingAgent {
            focus,
            started: None,
        };
    }

    /// The agent the focus waits for has started: the focus, and since when
    /// the agent has been seen started. `None` when nothing waits for it.
    pub(crate) fn agent_started(&mut self) -> Option<(String, Instant)> {
        let Compaction::AwaitingAgent { focus, started } = &mut self.compaction else {
            return None;
        };
        Some((focus.clone(), *started.get_or_insert_with(Instant::now)))
    }

    /// The call that compacts the copy went out.
    pub(crate) fn compacting(&mut self) {
        self.compaction = Compaction::UnderWay;
    }

    /// The copy stays whole: its agent cannot compact it.
    pub(crate) fn stays_whole(&mut self) {
        self.compaction = Compaction::Settled;
    }

    /// A compaction or a run is over, however it ended, and with it the
    /// compaction under way; one that still waits for its agent goes on
    /// waiting.
    pub(crate) fn compacted(&mut self) {
        if matches!(self.compaction, Compaction::UnderWay) {
            self.compaction = Compaction::Settled;
        }
    }

    /// The first request, once no compaction holds it back.
    pub(crate) fn release(&mut self) -> Option<UserMessage> {
        match self.compaction {
            Compaction::Settled => self.first.take(),
            Compaction::AwaitingAgent { .. } | Compaction::UnderWay => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn holds_first(&self) -> bool {
        self.first.is_some()
    }
}
