//! The welcome banner's list of this directory's other sessions: what it
//! holds, the part the session search matches, its cursor and clicks; and
//! the `/resume` picker's list. The panel decides when a list is read and
//! what may be in it ([`crate::session_listing`]) and gives the keyboard to
//! the search ([`crate::session_search`]); this keeps the shown part, its
//! matches and the cursor in step.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use termide_agent_core::{Session, SessionSummary};
use termide_ui::fuzzy::{rank, Query};
use termide_ui::ClickTracker;

use crate::session_search::SessionSearch;
use crate::truncate_title;

/// How long a listing runs before the banner says it is loading: a quick
/// one lands with no line flashing up and away.
const LOADING_SHOWN_AFTER: std::time::Duration = std::time::Duration::from_millis(150);

/// A listing running on a worker.
struct Listing {
    receiver: Receiver<Vec<SessionSummary>>,
    started: Instant,
    /// What the status bar calls it.
    label: String,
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

    fn busy(&self) -> (&str, Instant) {
        (&self.label, self.started)
    }

    /// Wait for the list: for tests, which check it right after the
    /// step that started it.
    #[cfg(test)]
    fn wait(&self) -> Vec<SessionSummary> {
        self.receiver.recv().unwrap_or_default()
    }
}

/// The sessions the welcome banner of a fresh session offers to open. Read
/// when the panel opens or switches session, not per frame; empty otherwise.
#[derive(Default)]
pub(crate) struct RecentSessions {
    /// All the banner offers, newest first.
    all: Vec<SessionSummary>,
    /// The part of `all` the search matches, best first; all of it without a
    /// search.
    shown: Vec<SessionSummary>,
    /// The matched positions of each title in `shown` while the search is
    /// on, parallel to it; empty otherwise.
    hits: Vec<Vec<usize>>,
    /// The session search (`Ctrl+F`), holding what the prompt box had before
    /// the query took it.
    search: Option<SessionSearch>,
    /// The session the keyboard cursor is on, an index into `shown`.
    selected: usize,
    /// Whether the last render drew the cursor: a click opens the session
    /// only when it lands on the one shown selected.
    cursor_drawn: bool,
    /// Consecutive clicks on a session, so a double click opens it even
    /// before the first click's selection is drawn.
    clicks: ClickTracker<usize>,
    /// The banner's row of the first session at the last render.
    first_row: usize,
    /// [`Session::open_generation`] when the list was read, to notice
    /// another panel opening or releasing a session.
    generation: u64,
    /// The list being read on a worker.
    listing: Option<Listing>,
    /// The session a pending delete confirmation is about.
    to_delete: Option<PathBuf>,
    /// The session a pending rename prompt is about.
    to_rename: Option<PathBuf>,
}

impl RecentSessions {
    /// The sessions shown, in their order.
    pub(crate) fn shown(&self) -> &[SessionSummary] {
        &self.shown
    }

    /// How many there are, those the search leaves out included.
    pub(crate) fn total(&self) -> usize {
        self.all.len()
    }

    /// The matched positions in the title of the shown session at `index`,
    /// empty when there is no search.
    pub(crate) fn hit(&self, index: usize) -> &[usize] {
        self.hits.get(index).map_or(&[], Vec::as_slice)
    }

    // --- Reading the list ---

    /// Read the sessions of `dir` anew on a worker, the cursor to stay on
    /// `keep` once they land.
    pub(crate) fn read(&mut self, dir: Option<&Path>, keep: Option<PathBuf>) {
        self.generation = Session::open_generation();
        self.listing = Some(Listing::start(dir, keep));
    }

    /// Give up the list being read: there is nothing to offer.
    pub(crate) fn stop_reading(&mut self) {
        self.generation = Session::open_generation();
        self.listing = None;
    }

    /// Whether a panel opened or released a session since the list was read.
    pub(crate) fn outdated(&self) -> bool {
        Session::open_generation() != self.generation
    }

    /// The list once it landed, with the session the cursor is to stay on.
    pub(crate) fn take_landed(&mut self) -> Option<(Vec<SessionSummary>, Option<PathBuf>)> {
        let listed = self.listing.as_ref()?.take()?;
        let keep = self.listing.take().and_then(|listing| listing.keep);
        Some((listed, keep))
    }

    /// Let the banner say the list is loading once it runs long; whether
    /// that is news it shows.
    pub(crate) fn announce_loading(&mut self) -> bool {
        match &mut self.listing {
            Some(listing)
                if !listing.announced && listing.started.elapsed() >= LOADING_SHOWN_AFTER =>
            {
                listing.announced = true;
                self.all.is_empty()
            }
            _ => false,
        }
    }

    /// Whether the banner says it waits for its list: one that runs long,
    /// with none listed yet.
    pub(crate) fn loading(&self) -> bool {
        self.listing
            .as_ref()
            .is_some_and(|listing| listing.announced)
            && self.all.is_empty()
    }

    /// Offer `sessions`; whether they differ from those offered before.
    /// [`Self::filter`] is to follow, which shows them.
    pub(crate) fn offer(&mut self, sessions: Vec<SessionSummary>) -> bool {
        let changed = sessions != self.all;
        self.all = sessions;
        changed
    }

    /// Show the sessions `query` matches, best first, with the matched
    /// positions of each shown title; without a query, all of them. The
    /// title is matched as the banner shows it, so the highlight lands on
    /// what is on screen.
    pub(crate) fn filter(&mut self, query: Option<&str>) {
        let Some(query) = query else {
            self.shown = self.all.clone();
            self.hits.clear();
            return;
        };
        let mut query = Query::fuzzy(query);
        let titles: Vec<String> = self
            .all
            .iter()
            .map(|summary| truncate_title(&summary.display_label()))
            .collect();
        let order = rank(titles.iter().map(|title| query.score(title)));
        self.hits = order
            .iter()
            .map(|&index| query.positions(&titles[index]).unwrap_or_default())
            .collect();
        self.shown = order
            .into_iter()
            .map(|index| self.all[index].clone())
            .collect();
    }

    // --- The search ---

    pub(crate) fn searching(&self) -> bool {
        self.search.is_some()
    }

    /// Start a search, keeping what the prompt box held.
    pub(crate) fn start_search(&mut self, search: SessionSearch) {
        self.search = Some(search);
    }

    /// End the search, giving back what the prompt box held; `None` when
    /// there was none.
    pub(crate) fn end_search(&mut self) -> Option<SessionSearch> {
        self.search.take()
    }

    // --- The cursor ---

    /// The cursor's place in the list, 0 in an empty one.
    pub(crate) fn selected(&self) -> usize {
        self.selected
    }

    /// The session under the cursor.
    pub(crate) fn current(&self) -> Option<&SessionSummary> {
        self.shown.get(self.selected)
    }

    pub(crate) fn select(&mut self, index: usize) {
        self.selected = index;
    }

    /// Put the cursor on the session at `path`; `false`, leaving it, when
    /// that is not shown.
    pub(crate) fn select_path(&mut self, path: Option<&Path>) -> bool {
        let found = path.and_then(|path| self.shown.iter().position(|s| s.path == path));
        self.selected = found.unwrap_or(self.selected);
        found.is_some()
    }

    /// Move the cursor by `delta` rows, clamped to the list.
    pub(crate) fn move_by(&mut self, delta: isize) {
        let last = self.shown.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(delta).min(last);
    }

    /// The banner's row of the cursor, by the last render's layout.
    pub(crate) fn cursor_row(&self) -> usize {
        self.first_row + self.selected
    }

    // --- The last render and the mouse ---

    /// The banner is drawn with its first session at `row`; the row it had
    /// before.
    pub(crate) fn place_at(&mut self, row: usize) -> usize {
        std::mem::replace(&mut self.first_row, row)
    }

    pub(crate) fn set_cursor_drawn(&mut self, drawn: bool) {
        self.cursor_drawn = drawn;
    }

    /// A click on the session at `index`: whether it opens it, being on the
    /// one shown selected or a double click; else the cursor goes there.
    pub(crate) fn click(&mut self, index: usize) -> bool {
        let on_cursor = self.cursor_drawn && self.selected == index;
        if on_cursor || self.clicks.click(index) >= 2 {
            self.clicks.reset();
            return true;
        }
        self.selected = index;
        false
    }

    // --- Deleting and renaming the session under the cursor ---

    /// The session under the cursor, to be deleted once that is confirmed.
    pub(crate) fn ask_delete(&mut self) -> Option<&SessionSummary> {
        let summary = self.shown.get(self.selected)?;
        self.to_delete = Some(summary.path.clone());
        Some(summary)
    }

    /// The session whose deletion was confirmed.
    pub(crate) fn take_to_delete(&mut self) -> Option<PathBuf> {
        self.to_delete.take()
    }

    /// The session under the cursor, to be renamed once a name is given.
    pub(crate) fn ask_rename(&mut self) -> Option<&SessionSummary> {
        let summary = self.shown.get(self.selected)?;
        self.to_rename = Some(summary.path.clone());
        Some(summary)
    }

    /// The session a name was given for.
    pub(crate) fn take_to_rename(&mut self) -> Option<PathBuf> {
        self.to_rename.take()
    }

    /// Wait for the list being read, if any.
    #[cfg(test)]
    pub(crate) fn wait_landed(&mut self) -> Option<(Vec<SessionSummary>, Option<PathBuf>)> {
        let listing = self.listing.take()?;
        Some((listing.wait(), listing.keep))
    }

    /// Forget the clicks so far, as time does.
    #[cfg(test)]
    pub(crate) fn forget_clicks(&mut self) {
        self.clicks.reset();
    }
}

/// The `/resume` picker's sessions.
#[derive(Default)]
pub(crate) struct ResumePicker {
    /// The list being read on a worker.
    listing: Option<Listing>,
    /// The sessions the open picker offers, in the order shown.
    offered: Vec<SessionSummary>,
}

impl ResumePicker {
    /// Read the sessions of `dir` on a worker.
    pub(crate) fn read(&mut self, dir: Option<&Path>) {
        self.listing = Some(Listing::start(dir, None));
    }

    /// The list once it landed.
    pub(crate) fn take_landed(&mut self) -> Option<Vec<SessionSummary>> {
        let listed = self.listing.as_ref()?.take()?;
        self.listing = None;
        Some(listed)
    }

    pub(crate) fn offer(&mut self, sessions: Vec<SessionSummary>) {
        self.offered = sessions;
    }

    /// The session picked at `index`; the picker is closed.
    pub(crate) fn pick(&mut self, index: usize) -> Option<SessionSummary> {
        std::mem::take(&mut self.offered).into_iter().nth(index)
    }

    /// Wait for the list being read, if any.
    #[cfg(test)]
    pub(crate) fn wait_landed(&mut self) -> Option<Vec<SessionSummary>> {
        self.listing.take().map(|listing| listing.wait())
    }
}

/// The listing the status bar names, the older first.
pub(crate) fn listing_busy<'a>(
    recent: &'a RecentSessions,
    resume: &'a ResumePicker,
) -> Option<(&'a str, Instant)> {
    [&recent.listing, &resume.listing]
        .into_iter()
        .flatten()
        .map(Listing::busy)
        .min_by_key(|(_, started)| *started)
}
