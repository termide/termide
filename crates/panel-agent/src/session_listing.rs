//! Listing this directory's sessions on a worker: reading a log not listed
//! before reads it whole, and a directory of long sessions froze the panel
//! for the time it took — when it opened, on every switch of session, and
//! for `/resume`. The banner keeps what it showed until the new list lands;
//! the status bar names the listing while it runs.

use std::path::PathBuf;
use std::time::Instant;

use termide_agent_core::{Session, SessionSummary};

use termide_core::{PanelEvent, SelectAction};

use crate::{truncate_title, AgentPanel, RESUME_ACTION};

impl AgentPanel {
    /// Read the banner's sessions again on a worker, the cursor staying on
    /// `keep` once they land (or on the row it is on while that is listed).
    /// A session that is no longer fresh offers none, at once.
    pub(crate) fn load_recent_sessions(&mut self, keep: Option<PathBuf>) {
        if self.is_fresh() {
            self.recent.read(self.session_dir.as_deref(), keep);
        } else {
            self.recent.stop_reading();
            self.land_recent_sessions(Vec::new(), keep);
        }
    }

    /// Put the banner's sessions in place once their listing landed; until
    /// then, once it runs long, say so. Whether the banner changed.
    pub(crate) fn poll_recent_sessions(&mut self) -> bool {
        let loading_shown = self.recent.loading();
        let selected = self.recent.selected();
        let Some((listed, keep)) = self.recent.take_landed() else {
            return self.recent.announce_loading();
        };
        let changed = self.land_recent_sessions(listed, keep);
        loading_shown || changed || selected != self.recent.selected()
    }

    /// The banner's sessions out of `listed`: while the session is fresh,
    /// the others that hold a conversation (or a name) and no panel has
    /// open; nothing once there is a conversation to show instead. Whether
    /// they differ from those it offered before.
    fn land_recent_sessions(&mut self, listed: Vec<SessionSummary>, keep: Option<PathBuf>) -> bool {
        let sessions = if self.is_fresh() {
            let current = self.session.as_ref().map(Session::path);
            listed
                .into_iter()
                .filter(|summary| {
                    Some(summary.path.as_path()) != current
                        && (summary.message_count > 0 || summary.name.is_some())
                        && !Session::is_open(&summary.path)
                })
                .collect()
        } else {
            Vec::new()
        };
        let changed = self.recent.offer(sessions);
        // With nothing left to search, the search ends.
        if self.recent.total() == 0 {
            self.end_session_search();
        }
        self.apply_session_filter();
        if !self.recent.select_path(keep.as_deref()) {
            // Where it was, or the last row of a list grown shorter.
            self.recent.move_by(0);
        }
        if self.recent.shown().is_empty() {
            self.chat_focus = false;
        }
        changed
    }

    /// List the sessions for the `/resume` picker on a worker; the picker
    /// opens when they land.
    pub(crate) fn start_resume_listing(&mut self) {
        self.resume.read(self.session_dir.as_deref());
    }

    /// Open the `/resume` picker once its sessions landed.
    pub(crate) fn poll_resume_listing(&mut self) -> Vec<PanelEvent> {
        match self.resume.take_landed() {
            Some(listed) => self.resume_picker(listed),
            None => Vec::new(),
        }
    }

    /// The `/resume` picker over `listed`, the open session marked; a
    /// status message when there is none.
    fn resume_picker(&mut self, listed: Vec<SessionSummary>) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        if listed.is_empty() {
            return vec![PanelEvent::SetStatusMessage {
                message: t.agent_no_sessions().to_string(),
                is_error: false,
            }];
        }
        let current = self.session.as_ref().map(Session::path);
        let options = listed
            .iter()
            .map(|summary| {
                let mark = if current == Some(summary.path.as_path()) {
                    "● "
                } else {
                    "  "
                };
                format!(
                    "{mark}{} · {}",
                    crate::runtime::local_minute(summary.modified),
                    truncate_title(&summary.display_label())
                )
            })
            .collect();
        self.resume.offer(listed);
        vec![PanelEvent::ShowSelect {
            title: t.agent_resume().to_string(),
            options,
            on_select: SelectAction::Custom(RESUME_ACTION.to_string()),
        }]
    }

    /// The listing the status bar names, the older first.
    pub(crate) fn listing_busy(&self) -> Option<(&str, Instant)> {
        crate::recent::listing_busy(&self.recent, &self.resume)
    }

    /// Wait for the banner's sessions and put them in place.
    #[cfg(test)]
    pub(crate) fn settle_recent_sessions(&mut self) {
        if let Some((listed, keep)) = self.recent.wait_landed() {
            self.land_recent_sessions(listed, keep);
        }
    }

    /// Wait for the `/resume` picker's sessions and open it.
    #[cfg(test)]
    pub(crate) fn settle_resume_listing(&mut self) -> Vec<PanelEvent> {
        match self.resume.wait_landed() {
            Some(listed) => self.resume_picker(listed),
            None => Vec::new(),
        }
    }
}
