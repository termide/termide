//! What a panel remembers of the MCP servers between asking something of them
//! and hearing back: which were asked to connect again, which the user
//! approved, what launch was shown for approval, and the line each has under
//! the banner.

use std::collections::{BTreeSet, HashMap};

/// See the module's description.
#[derive(Debug, Default)]
pub(crate) struct McpServers {
    /// Under the banner, the transcript item that is each server's line.
    lines: HashMap<String, usize>,
    /// Servers asked to connect again, so their next set reads "reconnected"
    /// rather than "changed".
    reconnecting: BTreeSet<String>,
    /// Servers approved by a tick in the toolset list: their tools come on
    /// when they arrive, whatever the session had switched off.
    switch_on: BTreeSet<String>,
    /// The fingerprint of the launch last shown for each server or hook
    /// that waits for approval: `/trust <name>` approves that one and no
    /// other.
    shown_launches: HashMap<String, String>,
    /// Whether the external agent was told the servers have all answered;
    /// once per runtime.
    settled_told: bool,
}

impl McpServers {
    /// `server` was asked to connect again.
    pub(crate) fn reconnecting(&mut self, server: &str) {
        self.reconnecting.insert(server.to_string());
    }

    /// `server` answered; `true` when it had been asked to connect again.
    pub(crate) fn answered(&mut self, server: &str) -> bool {
        self.reconnecting.remove(server)
    }

    /// The tools of `server` come on when they arrive.
    pub(crate) fn switch_on_arrival(&mut self, server: &str) {
        self.switch_on.insert(server.to_string());
    }

    /// The tools of `server` arrived; `true` when they are to come on.
    pub(crate) fn take_switch_on(&mut self, server: &str) -> bool {
        self.switch_on.remove(server)
    }

    /// The launch of `name` was shown, by its `fingerprint`.
    pub(crate) fn launch_shown(&mut self, name: &str, fingerprint: String) {
        self.shown_launches.insert(name.to_string(), fingerprint);
    }

    /// The fingerprint of the launch last shown for `name`; empty when none
    /// was.
    pub(crate) fn shown_launch(&self, name: &str) -> String {
        self.shown_launches.get(name).cloned().unwrap_or_default()
    }

    /// `name` was approved: nothing waits for it.
    pub(crate) fn launch_approved(&mut self, name: &str) {
        self.shown_launches.remove(name);
    }

    /// The transcript item that is `server`'s line under the banner.
    pub(crate) fn line(&self, server: &str) -> Option<usize> {
        self.lines.get(server).copied()
    }

    pub(crate) fn set_line(&mut self, server: &str, index: usize) {
        self.lines.insert(server.to_string(), index);
    }

    /// Whether the external agent still has to be told that every server
    /// answered.
    pub(crate) fn settling(&self) -> bool {
        !self.settled_told
    }

    pub(crate) fn told_settled(&mut self) {
        self.settled_told = true;
    }

    /// A new runtime and transcript took over: the agent is told anew, and
    /// the lines pointed into the transcript replaced. What was asked of the
    /// servers stands: they are not the session's.
    pub(crate) fn runtime_replaced(&mut self) {
        self.settled_told = false;
        self.lines.clear();
    }
}

#[cfg(test)]
impl McpServers {
    pub(crate) fn none_to_switch_on(&self) -> bool {
        self.switch_on.is_empty()
    }
}
