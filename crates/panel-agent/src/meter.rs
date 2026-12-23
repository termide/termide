//! What a session has spent and how full its context stands: the figures of
//! the status strip and the session info.

use termide_agent_core::Usage;

use crate::{token_label, Session};

/// The figures of the session a panel shows. They are the session's own: a
/// panel that takes up another starts them anew with [`Meter::of`].
#[derive(Debug, Default)]
pub(crate) struct Meter {
    /// Tokens of the last reported context.
    context: u64,
    /// An external agent's context fill and window as last logged, or read
    /// from the log on opening it, so it is logged only when it changed and
    /// a reopened session shows it before the agent reports again.
    logged_fill: Option<(u64, u64)>,
    /// Prompt tokens billed in full.
    input: u64,
    /// Prompt tokens the cache served.
    cached: u64,
    output: u64,
}

impl Meter {
    /// The figures `session`'s log leaves off at, its subagents' logs read as
    /// the session info reads them; all at nothing without a log.
    pub(crate) fn of(session: Option<&Session>) -> Self {
        let mut meter = Self::default();
        let Some(session) = session else {
            return meter;
        };
        meter.count(&session.spending_with_subagents().total());
        if let Some((used, size)) = session.context_fill() {
            meter.context = used;
            meter.logged_fill = size.map(|size| (used, size));
        }
        meter
    }

    /// Add `usage` to the totals: what the cache served apart from what is
    /// billed in full.
    pub(crate) fn count(&mut self, usage: &Usage) {
        self.input += usage.uncached();
        self.cached += usage.cache_read;
        self.output += usage.output;
    }

    /// Whether anything was spent yet.
    pub(crate) fn has_spent(&self) -> bool {
        self.input > 0 || self.cached > 0 || self.output > 0
    }

    /// The totals as the strip shows them.
    pub(crate) fn label(&self) -> String {
        token_label(self.input, self.cached, self.output)
    }

    /// Tokens in the context, 0 when not known.
    pub(crate) fn context(&self) -> u64 {
        self.context
    }

    /// Tokens in the context, when known.
    pub(crate) fn known_context(&self) -> Option<u64> {
        (self.context > 0).then_some(self.context)
    }

    pub(crate) fn set_context(&mut self, tokens: u64) {
        self.context = tokens;
    }

    /// The context is no longer what was last reported: not known until the
    /// next reply.
    pub(crate) fn forget_context(&mut self) {
        self.context = 0;
    }

    /// The external agent's fill and window the log holds.
    pub(crate) fn logged_fill(&self) -> Option<(u64, u64)> {
        self.logged_fill
    }

    /// Take `fill` as the logged one; whether it differs from the last, and
    /// so is to be written.
    pub(crate) fn note_fill(&mut self, fill: (u64, u64)) -> bool {
        self.logged_fill.replace(fill) != Some(fill)
    }

    /// Input billed in full, input the cache served, output.
    #[cfg(test)]
    pub(crate) fn totals(&self) -> (u64, u64, u64) {
        (self.input, self.cached, self.output)
    }
}
