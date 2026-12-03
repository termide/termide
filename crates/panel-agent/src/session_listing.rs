//! Listing this directory's sessions on a worker: reading a log not listed
//! before reads it whole, and a directory of long sessions froze the panel
//! for the time it took — when it opened, on every switch of session, and
//! for `/resume`. The banner keeps what it showed until the new list lands;
//! the status bar names the listing while it runs.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use termide_agent_core::{Session, SessionSummary};

use termide_core::{PanelEvent, SelectAction};

use crate::{truncate_title, AgentPanel, RESUME_ACTION};

/// How long a listing runs before the banner says it is loading: a quick
/// one lands with no line flashing up and away.
const LOADING_SHOWN_AFTER: std::time::Duration = std::time::Duration::from_millis(150);

/// A listing running on a worker.
pub(crate) struct Listing {
    receiver: Receiver<Vec<SessionSummary>>,
    pub(crate) started: Instant,
    /// What the status bar calls it.
    pub(crate) label: String,
    /// The banner session the cursor stays on when the list lands.
    keep: Option<PathBuf>,
    /// Whether it ran long enough for the banner to say it is loading.
    announced: bool,
}

impl Listing {
    /// List the sessions of `dir` on a worker; none without a directory.
    fn start(dir: Option<&Path>, keep: Option<PathBuf>) -> Self {
        let (tx, receiver) = std::sync::mpsc::channel();
        let dir = dir.map(Path::to_path_buf);
        std::thread::spawn(move || {
            let listed = dir
                .and_then(|dir| Session::list(&dir).ok())
                .unwrap_or_default();
            let _ = tx.send(listed);
        });
        Self {
            receiver,
            started: Instant::now(),
            label: termide_i18n::t().busy_listing_sessions().to_string(),
            keep,
            announced: false,
        }
    }

    /// The list once it landed; an empty one when the worker died.
    fn take(&self) -> Option<Vec<SessionSummary>> {
        match self.receiver.try_recv() {
            Ok(listed) => Some(listed),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Vec::new()),
        }
    }

    /// Wait for the list: for tests, which check it right after the
    /// step that started it.
    #[cfg(test)]
    fn wait(&self) -> Vec<SessionSummary> {
        self.receiver.recv().unwrap_or_default()
    }
}

impl AgentPanel {
    /// Read the banner's sessions again on a worker, the cursor staying on
    /// `keep` once they land (or on the row it is on while that is listed).
    /// A session that is no longer fresh offers none, at once.
    pub(crate) fn load_recent_sessions(&mut self, keep: Option<PathBuf>) {
        self.recent_generation = Session::open_generation();
        if self.is_fresh() {
            self.recent_listing = Some(Listing::start(self.session_dir.as_deref(), keep));
        } else {
            self.recent_listing = None;
            self.land_recent_sessions(Vec::new(), keep);
        }
    }

    /// Put the banner's sessions in place once their listing landed; until
    /// then, once it runs long, say so. Whether the banner changed.
    pub(crate) fn poll_recent_sessions(&mut self) -> bool {
        let Some(listing) = self.recent_listing.as_mut() else {
            return false;
        };
        let Some(listed) = listing.take() else {
            if listing.announced || listing.started.elapsed() < LOADING_SHOWN_AFTER {
                return false;
            }
            listing.announced = true;
            return self.recent_all.is_empty();
        };
        let loading_shown = self.recent_sessions_loading();
        let before = self.recent_all.clone();
        let selected = self.recent_selected;
        let keep = self.recent_listing.take().and_then(|listing| listing.keep);
        self.land_recent_sessions(listed, keep);
        loading_shown || before != self.recent_all || selected != self.recent_selected
    }

    /// The banner's sessions out of `listed`: while the session is fresh,
    /// the others that hold a conversation (or a name) and no panel has
    /// open; nothing once there is a conversation to show instead.
    fn land_recent_sessions(&mut self, listed: Vec<SessionSummary>, keep: Option<PathBuf>) {
        self.recent_all = if self.is_fresh() {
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
        // With nothing left to search, the search ends.
        if self.recent_all.is_empty() {
            self.end_session_search();
        }
        self.apply_session_filter();
        let last = self.recent_sessions.len().saturating_sub(1);
        self.recent_selected = keep
            .and_then(|path| self.recent_sessions.iter().position(|s| s.path == path))
            .unwrap_or(self.recent_selected.min(last));
        if self.recent_sessions.is_empty() {
            self.chat_focus = false;
        }
    }

    /// Whether the banner says it waits for its list of sessions: one that
    /// runs long, with none listed yet.
    pub(crate) fn recent_sessions_loading(&self) -> bool {
        self.recent_listing
            .as_ref()
            .is_some_and(|listing| listing.announced)
            && self.recent_all.is_empty()
    }

    /// List the sessions for the `/resume` picker on a worker; the picker
    /// opens when they land.
    pub(crate) fn start_resume_listing(&mut self) {
        self.resume_listing = Some(Listing::start(self.session_dir.as_deref(), None));
    }

    /// Open the `/resume` picker once its sessions landed.
    pub(crate) fn poll_resume_listing(&mut self) -> Vec<PanelEvent> {
        let Some(listed) = self.resume_listing.as_ref().and_then(Listing::take) else {
            return Vec::new();
        };
        self.resume_listing = None;
        self.resume_picker(listed)
    }

    /// The `/resume` picker over `listed`, the open session marked; a
    /// status message when there is none.
    fn resume_picker(&mut self, listed: Vec<SessionSummary>) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        self.session_choices = listed;
        if self.session_choices.is_empty() {
            return vec![PanelEvent::SetStatusMessage {
                message: t.agent_no_sessions().to_string(),
                is_error: false,
            }];
        }
        let current = self.session.as_ref().map(Session::path);
        let options = self
            .session_choices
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
        vec![PanelEvent::ShowSelect {
            title: t.agent_resume().to_string(),
            options,
            on_select: SelectAction::Custom(RESUME_ACTION.to_string()),
        }]
    }

    /// The listing the status bar names, the older first.
    pub(crate) fn listing_busy(&self) -> Option<(&str, Instant)> {
        [&self.recent_listing, &self.resume_listing]
            .into_iter()
            .flatten()
            .min_by_key(|listing| listing.started)
            .map(|listing| (listing.label.as_str(), listing.started))
    }

    /// Wait for the banner's sessions and put them in place.
    #[cfg(test)]
    pub(crate) fn settle_recent_sessions(&mut self) {
        if let Some(listing) = self.recent_listing.take() {
            let listed = listing.wait();
            self.land_recent_sessions(listed, listing.keep);
        }
    }

    /// Wait for the `/resume` picker's sessions and open it.
    #[cfg(test)]
    pub(crate) fn settle_resume_listing(&mut self) -> Vec<PanelEvent> {
        match self.resume_listing.take() {
            Some(listing) => {
                let listed = listing.wait();
                self.resume_picker(listed)
            }
            None => Vec::new(),
        }
    }
}
