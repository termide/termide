//! Database viewer panel for termide.
//!
//! A read-only, git-status-shaped panel: a table selector on top and a 2D
//! pseudographic grid below. Connections come from bookmarks (the `path` field
//! holds a DB URL). Queries run on `termide-db`'s background runtime; the panel
//! polls the result receivers from `tick()`, so the UI never blocks.
//!
//! Scope of this first cut: connect → list tables → browse a table with a
//! cell cursor, sliding-window pagination, single-column sort, and copy.
//! Filtering, the row-detail modal, schema selectors and the in-app password
//! prompt are layered on next (see `ROADMAP.md.tmp`).

mod actions;
mod dropdown;
mod filter;
mod format;
mod render;

use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use termide_config::Config;
use termide_core::{
    CommandResult, CredentialAttempt, HotkeyTable, KeyChord, Panel, PanelCommand, PanelEvent,
    RenderContext, ScrollAxis, SecretText, ThemeColors, WidthPreference,
};
use termide_db::{
    ColumnInfo, Condition, DbBackend, DbConnection, DbError, Page, PageRequest, SortDir,
};
use termide_modal::{ActionButton, ActiveModal, InfoActionModal};
use termide_state::PendingAction;
use termide_ui::GridState;

use crate::dropdown::Dropdown;

/// Default sliding-window size (rows held in memory per page fetch).
/// Fetch-window size before the first render tells us the real viewport height.
const DEFAULT_PAGE_ROWS: u64 = 40;

/// Which zone has focus inside the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    DbSelector,
    TableSelector,
    Grid,
}

/// Connection lifecycle. Connecting happens on a throwaway thread (the
/// `DbConnection::connect` call blocks), so the UI stays responsive.
enum ConnState {
    Connecting(Receiver<Result<DbConnection, DbError>>),
    Connected(DbConnection),
    Failed(String),
}

/// Password handling for the panel's login; see `termide_core::credentials`.
#[derive(Debug, Default)]
struct DbLogin {
    /// A password from the vault or the user. Kept apart from `url` so it
    /// never reaches the saved layout.
    password: Option<SecretText>,
    /// Which password the connection in flight uses.
    attempt: Option<CredentialAttempt>,
    /// The refusal message while waiting for a password; shown if the user
    /// declines to give one.
    waiting: Option<String>,
    /// Credential events for the next tick.
    events: Vec<PanelEvent>,
}

/// The database viewer panel.
pub struct DbPanel {
    /// Full connection URL (may carry a password — never rendered verbatim).
    url: String,
    login: DbLogin,
    /// Display label (bookmark description or sanitized URL).
    label: String,
    backend: DbBackend,
    conn: ConnState,

    // --- catalog ---
    /// Whether the connection URL omitted a database (→ offer a DB selector).
    needs_db_pick: bool,
    databases: Vec<String>,
    selected_db: Option<String>,
    tables: Vec<String>,
    selected_table: Option<String>,
    columns: Vec<ColumnInfo>,
    /// Primary-key columns of the selected table, in key order. Empty means the
    /// table has no key, so its rows cannot be addressed and editing is
    /// refused — see [`CellEdit`].
    primary_key: Vec<String>,

    // --- current page (sliding window) ---
    page: Page,
    total_rows: Option<i64>,
    offset: u64,

    /// Grid cursor (row within the loaded page), scroll, scrollbars and the
    /// layout of the last render.
    grid: GridState,
    /// After a page-up load, place the cursor on the last row of the new page.
    pending_bottom: bool,

    // --- query state ---
    filters: Vec<Condition>,
    order_by: Vec<(String, SortDir)>,
    /// Sliding-window size = the grid's visible row count (set during render),
    /// so one fetched window is exactly one screen — paging, not scrolling.
    page_rows: u64,

    // --- focus / selector ---
    section: Section,
    db_dd: Dropdown,
    table_dd: Dropdown,

    // --- async receivers (polled in tick) ---
    databases_rx: Option<Receiver<Result<Vec<String>, DbError>>>,
    tables_rx: Option<Receiver<Result<Vec<String>, DbError>>>,
    columns_rx: Option<Receiver<Result<Vec<ColumnInfo>, DbError>>>,
    primary_key_rx: Option<Receiver<Result<Vec<String>, DbError>>>,
    update_rx: Option<Receiver<Result<u64, DbError>>>,
    count_rx: Option<Receiver<Result<i64, DbError>>>,
    page_rx: Option<Receiver<Result<Page, DbError>>>,
    loading: bool,
    /// Last query error (e.g. a bad filter). Non-fatal — shown in the status
    /// bar while the previous page stays visible.
    query_error: Option<String>,

    // --- input ---
    hotkeys: HotkeyTable,
    /// The config the hotkeys were last built from.
    last_config: termide_core::SeenArc<Config>,

    // --- render cache ---
    cached_theme: ThemeColors,
    last_area: Rect,
    /// Y of the selector row at the last render.
    selector_y: u16,
    /// X where the table-selector chip starts (the DB chip, if any, is left
    /// of it) at the last render.
    table_selector_x: u16,

    /// In-place cell edit in progress, if any.
    edit: Option<CellEdit>,
    /// Message about the last edit, drained by `tick` into a status update.
    edit_status: Option<(String, bool)>,
    /// Good news about the last edit ("Saved"), shown after the status
    /// summary until the next key, so it is seen rather than flashed.
    notice: Option<String>,
    /// Cell updates waiting for the one in flight, sent one at a time: a
    /// failure stops the rest of its row instead of half-writing it.
    writes: std::collections::VecDeque<CellWrite>,
    /// The update `update_rx` answers.
    writing: Option<CellWrite>,
    /// The row the open row editor was opened for.
    row_target: Option<RowTarget>,
    /// Counts the connections made, so an update meant for an earlier one
    /// (another database) is not sent over the next.
    connection: u64,
    /// The page still shows the table selected before this one.
    page_stale: bool,

    /// Pending modal request, polled by the app via `take_modal_request`.
    modal_request: Option<(PendingAction, ActiveModal)>,
}

/// A row an edit addresses, wherever the panel has moved to since: its
/// table, its primary key and the connection it was read over.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RowTarget {
    connection: u64,
    table: String,
    key: Vec<(String, termide_db::DbValue)>,
}

/// One cell to write.
#[derive(Debug, Clone)]
pub(crate) struct CellWrite {
    pub(crate) target: RowTarget,
    pub(crate) column: String,
    pub(crate) value: termide_db::DbValue,
}

/// An in-place cell edit: the text being typed — edited like any other text
/// field, cursor and selection included — and which cell it belongs to.
///
/// NULL is deliberately not representable here — a cell editor is a text field,
/// and clearing it writes an empty value. Setting NULL is the row editor's job,
/// where a column that accepts NULL gets an explicit checkbox.
#[derive(Debug, Clone)]
pub(crate) struct CellEdit {
    /// Row index within the loaded page, so a reload can invalidate the edit.
    pub(crate) row: usize,
    pub(crate) col: usize,
    /// Text as typed so far, with its cursor and selection.
    pub(crate) input: termide_ui::TextInput,
    /// Text the edit started from, to tell "saved" from "nothing changed".
    pub(crate) original: String,
    /// True while the UPDATE is in flight: the cell stays open but read-only so
    /// a second Enter cannot queue a second write.
    pub(crate) saving: bool,
}

impl CellEdit {
    /// Whether the text differs from what the cell held when editing started.
    pub(crate) fn is_dirty(&self) -> bool {
        self.input.text() != self.original
    }
}

impl DbPanel {
    /// Open a panel for `url`. `label` is the bookmark description (falls back to
    /// a sanitized URL). Connection starts immediately in the background.
    pub fn new(url: impl Into<String>, label: impl Into<String>) -> Self {
        let url = url.into().trim().to_string();
        let label_in = label.into();
        let backend = DbBackend::from_url(&url).unwrap_or(DbBackend::Sqlite);
        let label = if label_in.is_empty() {
            sanitize_url(&url)
        } else {
            label_in
        };
        let selected_db = url_database(&url);
        let needs_db_pick = backend != DbBackend::Sqlite && selected_db.is_none();
        let conn = spawn_connect(url.clone());
        Self {
            url,
            login: DbLogin::default(),
            label,
            backend,
            conn: ConnState::Connecting(conn),
            needs_db_pick,
            databases: Vec::new(),
            selected_db,
            tables: Vec::new(),
            selected_table: None,
            columns: Vec::new(),
            primary_key: Vec::new(),
            page: Page::default(),
            total_rows: None,
            offset: 0,
            grid: GridState::default(),
            pending_bottom: false,
            filters: Vec::new(),
            order_by: Vec::new(),
            page_rows: DEFAULT_PAGE_ROWS,
            section: Section::TableSelector,
            db_dd: Dropdown::default(),
            table_dd: Dropdown::default(),
            databases_rx: None,
            tables_rx: None,
            columns_rx: None,
            primary_key_rx: None,
            update_rx: None,
            count_rx: None,
            page_rx: None,
            loading: true,
            query_error: None,
            hotkeys: HotkeyTable::default(),
            last_config: termide_core::SeenArc::default(),
            cached_theme: ThemeColors::default(),
            last_area: Rect::default(),
            selector_y: 0,
            table_selector_x: 0,
            edit: None,
            edit_status: None,
            notice: None,
            writes: std::collections::VecDeque::new(),
            writing: None,
            row_target: None,
            connection: 0,
            page_stale: false,
            modal_request: None,
        }
    }

    /// The connection URL (used for layout persistence / reconnect).
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Enter the failed state and offer recovery (reconnect / close). The
    /// connection never retries on its own, so the dialog is shown exactly
    /// once per failure (at the transition into `Failed`).
    fn fail(&mut self, msg: String) {
        self.conn = ConnState::Failed(msg);
        self.show_connection_error_modal();
    }

    /// Recovery dialog for a lost / failed DB connection: Reconnect or Close
    /// panel. The button id is routed back through
    /// `PendingAction::DbConnectionError`.
    fn show_connection_error_modal(&mut self) {
        let t = termide_i18n::t();
        let msg = match &self.conn {
            ConnState::Failed(e) => e.clone(),
            _ => String::new(),
        };
        let modal = InfoActionModal::new(
            t.connection_error_title(),
            vec![(String::new(), msg)],
            vec![
                ActionButton::new(t.db_reconnect(), "reconnect"),
                ActionButton::new(t.db_close_panel(), "close"),
            ],
        );
        self.modal_request = Some((
            PendingAction::DbConnectionError,
            ActiveModal::InfoAction(Box::new(modal)),
        ));
    }

    /// Re-establish the connection to the current URL with a fresh handle,
    /// dropping any stale async receivers. Driven by the recovery dialog.
    pub fn reconnect(&mut self) {
        self.connection += 1;
        self.conn = ConnState::Connecting(spawn_connect(self.connect_url(&self.url)));
        self.query_error = None;
        self.databases_rx = None;
        self.tables_rx = None;
        self.columns_rx = None;
        self.count_rx = None;
        self.page_rx = None;
    }

    /// The URL a login is known by: the panel's URL without a password.
    fn login_url(&self) -> String {
        strip_password(&self.url)
    }

    /// `url` with the password from the vault or the user, if any.
    fn connect_url(&self, url: &str) -> String {
        match &self.login.password {
            Some(pw) => url_with_password(url, pw.expose()),
            None => url.to_string(),
        }
    }

    /// Retry the refused login with `password`; false when this panel is not
    /// waiting for `url`.
    fn provide_password(
        &mut self,
        url: &str,
        password: &SecretText,
        source: CredentialAttempt,
    ) -> bool {
        if self.login.waiting.is_none() || url != self.login_url() {
            return false;
        }
        self.login.waiting = None;
        self.login.password = Some(password.clone());
        self.login.attempt = Some(source);
        self.loading = true;
        self.reconnect();
        true
    }

    /// The user declined to give a password: report the refusal.
    fn cancel_password(&mut self, url: &str) -> bool {
        if self.login.waiting.is_none() || url != self.login_url() {
            return false;
        }
        if let Some(msg) = self.login.waiting.take() {
            self.fail(msg);
        }
        true
    }

    /// Take a pending modal request (polled by the app each frame).
    pub fn take_modal_request(&mut self) -> Option<(PendingAction, ActiveModal)> {
        self.modal_request.take()
    }

    /// Build the shared-status-bar summary for the current view.
    fn status_text(&self) -> String {
        let t = termide_i18n::t();
        match &self.conn {
            ConnState::Connecting(_) => t.db_status_connecting_fmt(&self.label),
            ConnState::Failed(e) => t.db_status_failed_fmt(&self.label, e),
            ConnState::Connected(_) => {
                if self.needs_db_pick && self.selected_db.is_none() {
                    return format!(
                        "{} · {} · {}",
                        self.label,
                        self.backend.label(),
                        t.db_select_database()
                    );
                }
                let Some(table) = &self.selected_table else {
                    return format!(
                        "{} · {} · {}",
                        self.label,
                        self.backend.label(),
                        t.db_select_table()
                    );
                };
                let n = self.page.rows.len() as u64;
                let range = if n == 0 {
                    t.db_rows_empty().to_string()
                } else {
                    t.db_rows_range_fmt(self.offset + 1, self.offset + n)
                };
                let total = match self.total_rows {
                    Some(tot) => t.db_total_fmt(tot),
                    None => t.db_total_unknown().to_string(),
                };
                let sort = match self.order_by.first() {
                    Some((c, d)) => {
                        let arrow = if *d == SortDir::Asc { "↑" } else { "↓" };
                        t.db_sort_fmt(c, arrow)
                    }
                    None => String::new(),
                };
                let filter = if self.filters.is_empty() {
                    String::new()
                } else {
                    t.db_filter_count_fmt(self.filters.len())
                };
                format!(
                    "{} · {} · {}{}{}{}",
                    self.label, table, range, total, sort, filter
                )
            }
        }
    }

    /// The status summary with what follows it: the last edit's notice, or
    /// a non-fatal query error (a bad filter) as a warning.
    fn status_segments_impl(&self) -> Vec<termide_core::StatusSegment> {
        use termide_core::{SegmentKind, StatusSegment};
        let mut segments = vec![StatusSegment::new(
            format!(" {}", self.status_text()),
            SegmentKind::Value,
        )];
        if let Some(e) = &self.query_error {
            segments.push(StatusSegment::new(format!(" · ⚠ {e}"), SegmentKind::Warn));
        } else if let Some(notice) = &self.notice {
            segments.push(StatusSegment::new(
                format!(" · ✓ {notice}"),
                SegmentKind::Success,
            ));
        }
        segments
    }

    /// The summary lives in the panel's status segments, redrawn with it;
    /// only a failure is reported as a message of its own.
    fn status_event(&self) -> Option<PanelEvent> {
        let failed = matches!(self.conn, ConnState::Failed(_)) || self.query_error.is_some();
        failed.then(|| PanelEvent::SetStatusMessage {
            message: match &self.query_error {
                Some(e) => format!("{} · ⚠ {e}", self.status_text()),
                None => self.status_text(),
            },
            is_error: true,
        })
    }

    /// Switch to a different database: reconnect with the chosen DB in the URL,
    /// then list its tables. No-op if it's already the selected DB.
    fn select_database(&mut self, db: String) {
        if self.selected_db.as_deref() == Some(db.as_str()) {
            self.section = Section::TableSelector;
            return;
        }
        let new_url = url_with_database(&self.url, &db);
        self.selected_db = Some(db);
        self.connection += 1;
        self.conn = ConnState::Connecting(spawn_connect(self.connect_url(&new_url)));
        // Reset catalog/grid state for the new database.
        self.tables.clear();
        self.selected_table = None;
        self.columns.clear();
        self.page = Page::default();
        self.total_rows = None;
        self.offset = 0;
        self.grid.cursor_row = 0;
        self.grid.cursor_col = 0;
        self.filters.clear();
        self.order_by.clear();
        self.section = Section::TableSelector;
        self.loading = true;
    }

    /// (Re)issue columns + count + page queries for the selected table.
    fn reload_table(&mut self) {
        // Row indices and the key belong to the old table; an edit in progress
        // would address the wrong row.
        self.edit = None;
        self.page_stale = true;
        self.primary_key.clear();
        self.offset = 0;
        self.grid.reset();
        self.total_rows = None;
        self.filters.clear();
        self.order_by.clear();
        self.reload_all();
    }

    /// Re-issue all three queries (columns, count, page) for the current
    /// table/filter/sort/offset.
    fn reload_all(&mut self) {
        let Some(table) = self.selected_table.clone() else {
            return;
        };
        let order_by = self.order_by.clone();
        let filters = self.filters.clone();
        let offset = self.offset;
        let limit = self.page_rows;
        let rxs = if let ConnState::Connected(conn) = &self.conn {
            Some((
                conn.columns(table.clone()),
                conn.primary_key(table.clone()),
                conn.count(table.clone(), filters.clone()),
                conn.page(PageRequest {
                    table,
                    filters,
                    order_by,
                    limit,
                    offset,
                }),
            ))
        } else {
            None
        };
        if let Some((c, k, n, p)) = rxs {
            self.columns_rx = Some(c);
            self.primary_key_rx = Some(k);
            self.count_rx = Some(n);
            self.page_rx = Some(p);
            self.loading = true;
        }
    }

    /// Queue `writes` behind the updates already on their way.
    pub(crate) fn queue_writes(&mut self, writes: impl IntoIterator<Item = CellWrite>) {
        self.writes.extend(writes);
        self.send_next_write();
    }

    /// Send the next queued update, if none is in flight.
    fn send_next_write(&mut self) {
        while self.writing.is_none() {
            let Some(write) = self.writes.pop_front() else {
                return;
            };
            match &self.conn {
                ConnState::Connected(conn) if write.target.connection == self.connection => {
                    self.update_rx = Some(conn.update_cell(
                        write.target.table.clone(),
                        write.target.key.clone(),
                        write.column.clone(),
                        write.value.clone(),
                    ));
                    self.writing = Some(write);
                }
                _ => self.fail_write(
                    &write,
                    termide_i18n::t().db_edit_failed_fmt(&DbError::Closed.to_string()),
                ),
            }
        }
    }

    /// Apply the outcome of the update in flight and send the next one.
    ///
    /// One changed row is the success case, and the new value is written into
    /// the loaded page rather than refetching it — the server confirmed exactly
    /// this row. Zero rows means the row is not there any more (deleted, or its
    /// key changed), which the user is told about instead of being left with a
    /// grid that disagrees with the database.
    fn finish_write(&mut self, result: Result<u64, DbError>) {
        let Some(write) = self.writing.take() else {
            return;
        };
        let t = termide_i18n::t();
        match result {
            Ok(1) => {
                self.show_written(&write);
                // Reported once for the whole row.
                if !self.writes.iter().any(|w| w.target == write.target) {
                    self.query_error = None;
                    self.edit_status = Some((t.db_edit_saved().to_string(), false));
                }
            }
            Ok(_) => self.fail_write(&write, t.db_edit_row_gone().to_string()),
            Err(e) => self.fail_write(&write, t.db_edit_failed_fmt(&e.to_string())),
        }
        if self.writes.is_empty() && self.edit.as_ref().is_some_and(|edit| edit.saving) {
            self.edit = None;
        }
        self.send_next_write();
    }

    /// Put a written value into the grid, when the page shown has its row:
    /// the panel may have moved to other rows or another table meanwhile.
    fn show_written(&mut self, write: &CellWrite) {
        let target = &write.target;
        if self.page_stale
            || target.connection != self.connection
            || self.selected_table.as_ref() != Some(&target.table)
        {
            return;
        }
        let columns = &self.page.columns;
        let position = |name: &str| columns.iter().position(|c| c == name);
        let Some(col) = position(&write.column) else {
            return;
        };
        let key: Option<Vec<_>> = target
            .key
            .iter()
            .map(|(name, value)| Some((position(name)?, value)))
            .collect();
        let Some(key) = key else {
            return;
        };
        let row = self
            .page
            .rows
            .iter_mut()
            .find(|row| key.iter().all(|(col, value)| row.get(*col) == Some(*value)));
        if let Some(cell) = row.and_then(|row| row.get_mut(col)) {
            *cell = write.value.clone();
        }
    }

    /// Report a failed update and drop the rest of its row's.
    fn fail_write(&mut self, write: &CellWrite, message: String) {
        self.writes.retain(|w| w.target != write.target);
        self.edit_status = Some((message, true));
    }

    /// Refresh the catalog and current view. While still choosing a database
    /// (URL omitted one), refresh the database list instead of listing tables
    /// from the bootstrap connection.
    fn refresh_catalog(&mut self) {
        if self.needs_db_pick && self.selected_db.is_none() {
            let rx = if let ConnState::Connected(conn) = &self.conn {
                Some(conn.list_databases())
            } else {
                None
            };
            if let Some(rx) = rx {
                self.databases_rx = Some(rx);
            }
            return;
        }
        let rx = if let ConnState::Connected(conn) = &self.conn {
            Some(conn.list_tables())
        } else {
            None
        };
        if let Some(rx) = rx {
            self.tables_rx = Some(rx);
        }
        self.reload_all();
    }

    /// Re-issue only the page query (window move / sort change), keeping the
    /// known column list and total count.
    /// Jump to an absolute scroll position reported by one of the panel's
    /// scrollbars (mouse thumb drag).
    ///
    /// The fetched window is one screen tall, so an absolute row is a
    /// page-aligned window plus a row inside it — a drag past the current
    /// window pages the query the same way `grid_down`/`grid_up` do.
    fn scroll_to(&mut self, axis: ScrollAxis, offset: usize) -> CommandResult {
        match axis {
            ScrollAxis::Horizontal => {
                self.grid.col_scroll = offset;
                CommandResult::NeedsRedraw(true)
            }
            ScrollAxis::Vertical => {
                if self.loading_page() {
                    return CommandResult::NeedsRedraw(false);
                }
                let page = self.page_rows.max(1);
                let window = (offset as u64 / page) * page;
                let rel = offset.saturating_sub(window as usize);
                if window == self.offset {
                    self.grid.cursor_row = rel.min(self.page.rows.len().saturating_sub(1));
                } else {
                    self.offset = window;
                    // `clamp_cursor` trims this once the window lands, the
                    // same as any other page load.
                    self.grid.cursor_row = rel;
                    self.reload_page();
                }
                CommandResult::NeedsRedraw(true)
            }
        }
    }

    fn reload_page(&mut self) {
        let Some(table) = self.selected_table.clone() else {
            return;
        };
        let order_by = self.order_by.clone();
        let filters = self.filters.clone();
        let offset = self.offset;
        let limit = self.page_rows;
        let rx = if let ConnState::Connected(conn) = &self.conn {
            Some(conn.page(PageRequest {
                table,
                filters,
                order_by,
                limit,
                offset,
            }))
        } else {
            None
        };
        if let Some(p) = rx {
            self.page_rx = Some(p);
            self.loading = true;
        }
    }

    /// Poll all in-flight receivers; returns true if anything changed.
    fn poll_async(&mut self) -> bool {
        let mut changed = false;

        // Connection establishment.
        if let ConnState::Connecting(rx) = &self.conn {
            if let Ok(result) = rx.try_recv() {
                match result {
                    Ok(conn) => {
                        if matches!(
                            self.login.attempt.take(),
                            Some(CredentialAttempt::Stored | CredentialAttempt::Typed)
                        ) {
                            self.login.events.push(PanelEvent::CredentialsAccepted {
                                url: self.login_url(),
                            });
                        }
                        self.conn = ConnState::Connected(conn);
                        if let ConnState::Connected(c) = &self.conn {
                            if self.needs_db_pick && self.selected_db.is_none() {
                                // No database in the URL: enumerate and let the
                                // user pick before listing tables.
                                self.databases_rx = Some(c.list_databases());
                                self.section = Section::DbSelector;
                            } else {
                                self.tables_rx = Some(c.list_tables());
                            }
                        }
                    }
                    Err(e) if e.is_auth() => {
                        // Ask for a password (the vault's or the user's)
                        // instead of reporting the refusal.
                        let msg = termide_i18n::t().db_auth_failed_fmt(&e.to_string());
                        let attempt = self
                            .login
                            .attempt
                            .take()
                            .unwrap_or(CredentialAttempt::Initial);
                        self.conn = ConnState::Failed(msg.clone());
                        self.login.waiting = Some(msg);
                        self.login.events.push(PanelEvent::CredentialsRequired {
                            url: self.login_url(),
                            attempt,
                            key: None,
                        });
                        self.loading = false;
                    }
                    Err(e) => {
                        self.fail(e.to_string());
                        self.loading = false;
                    }
                }
                changed = true;
            }
        }

        if let Some(rx) = &self.databases_rx {
            if let Ok(result) = rx.try_recv() {
                self.databases_rx = None;
                match result {
                    Ok(dbs) => {
                        self.databases = dbs;
                        // Auto-select the first database so data shows right
                        // away; the user can switch via the selector chip.
                        if self.selected_db.is_none() {
                            if let Some(first) = self.databases.first().cloned() {
                                self.select_database(first);
                            }
                        }
                    }
                    Err(e) => self.fail(e.to_string()),
                }
                changed = true;
            }
        }

        if let Some(rx) = &self.tables_rx {
            if let Ok(result) = rx.try_recv() {
                self.tables_rx = None;
                match result {
                    Ok(tables) => {
                        self.tables = tables;
                        let still_present = self
                            .selected_table
                            .as_ref()
                            .is_some_and(|t| self.tables.iter().any(|n| n == t));
                        if !still_present {
                            // Initial load, or the selected table vanished:
                            // (re-)select the first table and load it.
                            self.selected_table = self.tables.first().cloned();
                            if self.selected_table.is_some() {
                                self.section = Section::Grid;
                                self.reload_table();
                            } else {
                                self.loading = false;
                            }
                        }
                    }
                    Err(e) => self.fail(e.to_string()),
                }
                changed = true;
            }
        }

        if let Some(rx) = &self.columns_rx {
            if let Ok(result) = rx.try_recv() {
                self.columns_rx = None;
                if let Ok(cols) = result {
                    self.columns = cols;
                }
                changed = true;
            }
        }

        if let Some(rx) = &self.primary_key_rx {
            if let Ok(result) = rx.try_recv() {
                self.primary_key_rx = None;
                // A catalog query that fails leaves the table un-editable
                // rather than guessing a key.
                self.primary_key = result.unwrap_or_default();
                changed = true;
            }
        }

        if let Some(rx) = &self.update_rx {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                // Its connection was dropped before the update was served.
                Err(TryRecvError::Disconnected) => Some(Err(DbError::Closed)),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                self.update_rx = None;
                self.finish_write(result);
                changed = true;
            }
        }

        if let Some(rx) = &self.count_rx {
            if let Ok(result) = rx.try_recv() {
                self.count_rx = None;
                if let Ok(n) = result {
                    self.total_rows = Some(n);
                }
                changed = true;
            }
        }

        if let Some(rx) = &self.page_rx {
            if let Ok(result) = rx.try_recv() {
                self.page_rx = None;
                self.loading = false;
                match result {
                    Ok(page) => {
                        self.page = page;
                        self.page_stale = false;
                        self.query_error = None;
                        if self.pending_bottom {
                            self.grid.cursor_row = self.page.rows.len().saturating_sub(1);
                            self.pending_bottom = false;
                        }
                        self.clamp_cursor();
                    }
                    // A failed query (e.g. a bad filter) is non-fatal: keep the
                    // connection and the previous page, surface the error.
                    Err(e) => self.query_error = Some(e.to_string()),
                }
                changed = true;
            }
        }

        changed
    }

    fn clamp_cursor(&mut self) {
        let cols = self.col_count();
        self.grid.clamp(self.page.rows.len(), cols);
    }

    /// Number of columns to render (from catalog, falling back to page columns).
    fn col_count(&self) -> usize {
        if !self.columns.is_empty() {
            self.columns.len()
        } else {
            self.page.columns.len()
        }
    }

    fn column_names(&self) -> Vec<String> {
        if !self.columns.is_empty() {
            self.columns.iter().map(|c| c.name.clone()).collect()
        } else {
            self.page.columns.clone()
        }
    }

    fn is_connected(&self) -> bool {
        matches!(self.conn, ConnState::Connected(_))
    }
}

/// Build the configurable hotkey table for the DB panel.
fn build_db_hotkey_table(config: &Config) -> HotkeyTable {
    let mut t = HotkeyTable::new();
    let kb = &config.database.keybindings;
    t.insert("sort", &kb.sort);
    t.insert("filter", &kb.filter);
    t.insert("clear_filter", &kb.clear_filter);
    t.insert("detail", &kb.detail);
    t.insert("copy_row", &kb.copy_row);
    t.insert("refresh", &kb.refresh);
    t
}

/// Spawn a thread that connects and ships the handle (or error) back.
fn spawn_connect(url: String) -> Receiver<Result<DbConnection, DbError>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("termide-db-connect".into())
        .spawn(move || {
            let _ = tx.send(DbConnection::connect(&url));
        })
        .ok();
    rx
}

/// `url` without its password; unchanged when it has none or cannot carry one.
fn strip_password(url: &str) -> String {
    if let Ok(mut u) = url::Url::parse(url) {
        if u.password().is_some() && u.set_password(None).is_ok() {
            return u.into();
        }
    }
    url.to_string()
}

/// `url` with `password` (percent-encoded); unchanged when it cannot carry one.
fn url_with_password(url: &str, password: &str) -> String {
    if let Ok(mut u) = url::Url::parse(url) {
        if u.has_host() && u.set_password(Some(password)).is_ok() {
            return u.into();
        }
    }
    url.to_string()
}

/// Strip a password from a URL for display (`scheme://user:***@host/…`).
fn sanitize_url(url: &str) -> String {
    // Find "://", then the authority up to the next '/'.
    let Some(scheme_end) = url.find("://") else {
        return url.to_string();
    };
    let after = scheme_end + 3;
    let rest = &url[after..];
    let authority_end = rest.find('/').unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if let Some(at) = authority.rfind('@') {
        let userinfo = &authority[..at];
        if let Some(colon) = userinfo.find(':') {
            let user = &userinfo[..colon];
            return format!(
                "{}://{}:***@{}{}",
                &url[..scheme_end],
                user,
                &authority[at + 1..],
                &rest[authority_end..]
            );
        }
    }
    url.to_string()
}

/// Extract the database name from a connection URL's path, if any.
fn url_database(url: &str) -> Option<String> {
    let after = url.split("://").nth(1)?;
    let slash = after.find('/')?;
    let path = &after[slash + 1..];
    let db = path.split(['?', '#']).next().unwrap_or("");
    if db.is_empty() {
        None
    } else {
        Some(db.to_string())
    }
}

/// Replace (or insert) the database in a connection URL, preserving the query.
fn url_with_database(url: &str, db: &str) -> String {
    let Some(sep) = url.find("://") else {
        return url.to_string();
    };
    let scheme = &url[..sep];
    let after = &url[sep + 3..];
    let auth_end = after.find(['/', '?']).unwrap_or(after.len());
    let authority = &after[..auth_end];
    let rest = &after[auth_end..];
    let query = match rest.find('?') {
        Some(q) => &rest[q..],
        None => "",
    };
    format!("{scheme}://{authority}/{db}{query}")
}

impl Panel for DbPanel {
    fn name(&self) -> &'static str {
        "db"
    }

    fn title(&self) -> String {
        match &self.selected_table {
            Some(t) => format!("DB: {} · {}", self.label, t),
            None => format!("DB: {}", self.label),
        }
    }

    fn prepare_render(&mut self, theme: &termide_theme::Theme, config: &Arc<Config>) {
        self.cached_theme = ThemeColors::from(theme);
        if self.last_config.changed(config) {
            self.hotkeys = build_db_hotkey_table(config);
        }
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        self.last_area = area;
        self.render_content(
            area,
            buf,
            ctx.is_focused,
            ctx.border_right_x,
            ctx.border_bottom_y,
        );
    }

    fn handle_key(&mut self, chord: KeyChord) -> Vec<PanelEvent> {
        // The last edit's "Saved" stays until the next key.
        let had_notice = self.notice.take().is_some();
        let mut events = self.handle_key_impl(chord);
        if had_notice && !events.iter().any(|e| matches!(e, PanelEvent::NeedsRedraw)) {
            events.push(PanelEvent::NeedsRedraw);
        }
        events
    }

    fn status_segments(&self) -> Vec<termide_core::StatusSegment> {
        self.status_segments_impl()
    }

    fn handle_mouse(
        &mut self,
        event: crossterm::event::MouseEvent,
        _panel_area: Rect,
    ) -> Vec<PanelEvent> {
        self.handle_mouse_impl(event)
    }

    fn handle_wheel(
        &mut self,
        event: crossterm::event::MouseEvent,
        delta: i32,
        _panel_area: Rect,
    ) -> Vec<PanelEvent> {
        self.handle_wheel_impl(event, delta)
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        let changed = self.poll_async();
        let mut events = std::mem::take(&mut self.login.events);
        let mut redraw = changed;
        if let Some((message, is_error)) = self.edit_status.take() {
            if is_error {
                events.push(PanelEvent::SetStatusMessage { message, is_error });
            } else {
                self.notice = Some(message);
                redraw = true;
            }
        }
        if redraw {
            events.push(PanelEvent::NeedsRedraw);
            events.extend(self.status_event());
        }
        events
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        match cmd {
            PanelCommand::ProvideCredentials {
                url,
                password,
                source,
            } => CommandResult::Handled(self.provide_password(url, password, source)),
            PanelCommand::CancelCredentials { url } => {
                CommandResult::Handled(self.cancel_password(url))
            }
            // Global clipboard: copy the current cell value (previously the
            // per-panel `copy_cell` keybinding). The whole-row copy stays a
            // panel keybinding (`copy_row`).
            // An open cell editor owns the clipboard: copy, cut and paste act
            // on its text, not on the grid.
            PanelCommand::Copy if self.edit.is_some() => {
                CommandResult::Handled(self.edit_clipboard('c'))
            }
            PanelCommand::Cut if self.edit.is_some() => {
                CommandResult::Handled(self.edit_clipboard('x'))
            }
            PanelCommand::Paste if self.edit.is_some() => {
                CommandResult::Handled(self.edit_clipboard('v'))
            }
            PanelCommand::PasteText { text } if self.edit.is_some() => {
                CommandResult::Handled(self.edit_paste(&text))
            }
            PanelCommand::Copy => {
                if let Some(text) = self.copy_text(false) {
                    let _ = termide_clipboard::copy(&text);
                }
                CommandResult::Handled(true)
            }
            PanelCommand::GetScrollBars => CommandResult::ScrollBars(self.grid.scrollbars()),
            PanelCommand::SetScrollOffset { axis, offset } => self.scroll_to(axis, offset),
            // Read-only table view: nothing to cut or paste into.
            PanelCommand::Cut => CommandResult::Handled(false),
            PanelCommand::Paste => CommandResult::Handled(false),
            _ => CommandResult::None,
        }
    }

    fn close_popups(&mut self) {
        self.db_dd.open = false;
        self.table_dd.open = false;
    }

    fn captures_escape(&self) -> bool {
        // An open cell editor takes Escape to cancel the edit, so it must not
        // reach the app (where it would close the panel).
        self.table_dd.open || self.db_dd.open || self.edit.is_some()
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferWide
    }

    fn to_state(&self, _project_dir: &std::path::Path) -> Option<termide_core::PanelState> {
        // The layout is a plain file: a password written into the URL stays
        // out of it. On restore the server refuses the login and the panel
        // takes the password from the vault or asks, as for any URL.
        Some(termide_core::PanelState::Database {
            url: self.login_url(),
            label: self.label.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use termide_core::KeyChord;

    /// A SQLite file with one keyed table and one without, opened read-only —
    /// the same way a bookmark opens it.
    fn fixture() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("edit.db");
        let setup = format!("sqlite://{}?mode=rwc", path.display());
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let pool = sqlx::SqlitePool::connect(&setup).await.unwrap();
            sqlx::query("CREATE TABLE keyed (id INTEGER PRIMARY KEY, name TEXT, n INTEGER)")
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO keyed (id, name, n) VALUES (1, 'alpha', 10), (2, 'beta', 20)")
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("CREATE TABLE unkeyed (a TEXT)")
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO unkeyed (a) VALUES ('x')")
                .execute(&pool)
                .await
                .unwrap();
            pool.close().await;
        });
        (dir, format!("sqlite://{}", path.display()))
    }

    fn press(panel: &mut DbPanel, code: KeyCode) {
        panel.handle_key_impl(KeyChord::identity(KeyEvent::new(code, KeyModifiers::NONE)));
    }

    /// Drive the panel until `ready` holds, pumping the async receivers the way
    /// the app's tick does.
    fn settle(panel: &mut DbPanel, ready: impl Fn(&DbPanel) -> bool) {
        for _ in 0..200 {
            panel.poll_async();
            if ready(panel) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("panel did not reach the expected state");
    }

    #[test]
    fn a_provided_password_is_used_but_never_kept_in_the_url() {
        let url = "postgres://u@127.0.0.1:1/app";
        let mut panel = DbPanel::new(url, "");
        panel.login.waiting = Some("refused".into());
        let pw = SecretText::new("p@ss");
        let typed = CredentialAttempt::Typed;
        assert!(!panel.provide_password("postgres://x@127.0.0.1:1/app", &pw, typed));
        assert!(panel.provide_password(url, &pw, typed));
        assert_eq!(panel.url, url);
        assert_eq!(
            panel.connect_url(&panel.url),
            "postgres://u:p%40ss@127.0.0.1:1/app"
        );
        let state = panel.to_state(std::path::Path::new("/")).unwrap();
        assert!(!format!("{state:?}").contains("p@ss"));
    }

    #[test]
    fn declining_the_password_reports_the_refusal() {
        let url = "postgres://u@127.0.0.1:1/app";
        let mut panel = DbPanel::new(url, "");
        panel.login.waiting = Some("refused".into());
        assert!(!panel.cancel_password("postgres://other@h/x"));
        assert!(panel.cancel_password(url));
        assert!(matches!(&panel.conn, ConnState::Failed(m) if m == "refused"));
        assert!(panel.take_modal_request().is_some());
    }

    #[test]
    fn the_saved_layout_never_holds_a_password_from_the_url() {
        let panel = DbPanel::new("postgres://u:secret@127.0.0.1:1/app", "prod");
        let state = panel.to_state(std::path::Path::new("/")).unwrap();
        match state {
            termide_core::PanelState::Database { url, label } => {
                assert_eq!(url, "postgres://u@127.0.0.1:1/app");
                assert_eq!(label, "prod");
            }
            other => panic!("unexpected state {other:?}"),
        }
    }

    #[test]
    fn login_url_drops_an_embedded_password() {
        let panel = DbPanel::new("postgres://u:secret@127.0.0.1:1/app", "");
        assert_eq!(panel.login_url(), "postgres://u@127.0.0.1:1/app");
        assert_eq!(strip_password("sqlite:///tmp/a.db"), "sqlite:///tmp/a.db");
        assert_eq!(
            url_with_password("sqlite:///tmp/a.db", "x"),
            "sqlite:///tmp/a.db"
        );
    }

    #[test]
    fn new_trims_the_url() {
        let (_dir, url) = fixture();
        let panel = DbPanel::new(format!(" {url} "), "");
        assert_eq!(panel.url, url);
    }

    fn open_table(url: &str, table: &str) -> DbPanel {
        let mut panel = DbPanel::new(url, "test");
        panel.page_rows = 20;
        settle(&mut panel, |p| !p.tables.is_empty());
        panel.selected_table = Some(table.to_string());
        panel.reload_table();
        settle(&mut panel, |p| {
            !p.page.rows.is_empty() && p.primary_key_rx.is_none() && p.columns_rx.is_none()
        });
        panel.section = Section::Grid;
        panel
    }

    #[test]
    fn enter_opens_the_cell_editor_seeded_with_the_current_value() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_row = 0;
        panel.grid.cursor_col = 1; // name

        press(&mut panel, KeyCode::Enter);

        let edit = panel.edit.as_ref().expect("editor should be open");
        assert_eq!(edit.input.text(), "alpha");
        assert_eq!(edit.input.cursor_pos(), "alpha".chars().count());
        assert_eq!(edit.input.selected_text(), Some("alpha"));
        assert!(!edit.is_dirty());
    }

    /// The value comes selected: typing replaces it, as in a spreadsheet,
    /// and an arrow drops the selection to edit the value instead.
    #[test]
    fn typing_in_a_fresh_cell_editor_replaces_the_value() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_col = 1; // name: "alpha"
        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::Char('Z'));
        assert_eq!(edit_text(&panel), "Z");

        press(&mut panel, KeyCode::Esc);
        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::End);
        press(&mut panel, KeyCode::Char('Z'));
        assert_eq!(edit_text(&panel), "alphaZ");
    }

    /// The wheel moves the grid's cursor (columns with Shift), stopping at
    /// the last row, and an open table list's cursor instead.
    #[test]
    fn the_wheel_moves_the_grid_cursor_and_an_open_list() {
        use crossterm::event::{MouseEvent, MouseEventKind};
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        let wheel = |modifiers| MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 0,
            row: 0,
            modifiers,
        };
        panel.grid.cursor_row = 0;
        panel.grid.cursor_col = 0;
        panel.handle_wheel(wheel(KeyModifiers::NONE), 1, Rect::default());
        assert_eq!(panel.grid.cursor_row, 1, "two rows: stops at the last");
        panel.handle_wheel(wheel(KeyModifiers::SHIFT), 1, Rect::default());
        assert_eq!(panel.grid.cursor_col, 2, "three columns: stops at the last");
        panel.handle_wheel(wheel(KeyModifiers::NONE), -1, Rect::default());
        assert_eq!(panel.grid.cursor_row, 0);

        panel.table_dd.open_at(0);
        panel.handle_wheel(wheel(KeyModifiers::NONE), 1, Rect::default());
        assert_eq!(panel.table_dd.cursor, 1, "two tables");
        assert_eq!(panel.grid.cursor_row, 0);
    }

    fn press_with(panel: &mut DbPanel, code: KeyCode, modifiers: KeyModifiers) {
        panel.handle_key_impl(KeyChord::identity(KeyEvent::new(code, modifiers)));
    }

    fn edit_text(panel: &DbPanel) -> &str {
        panel
            .edit
            .as_ref()
            .expect("editor should be open")
            .input
            .text()
    }

    #[test]
    fn the_cell_editor_edits_at_its_cursor_and_deletes_a_selection() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_col = 1; // name: "alpha"
        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::Home);
        press(&mut panel, KeyCode::Right);
        press(&mut panel, KeyCode::Char('X'));
        assert_eq!(edit_text(&panel), "aXlpha");

        press(&mut panel, KeyCode::End);
        press_with(&mut panel, KeyCode::Left, KeyModifiers::SHIFT);
        press_with(&mut panel, KeyCode::Left, KeyModifiers::SHIFT);
        press(&mut panel, KeyCode::Backspace);
        assert_eq!(edit_text(&panel), "aXlp");
    }

    #[test]
    fn ctrl_v_in_the_cell_editor_does_not_type_a_v() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_col = 1; // name: "alpha"
        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::End);
        // A stand-in clipboard, so the user's is never read or written.
        termide_ui::clipboard::use_fake_clipboard("PASTE");
        let clip = "PASTE";
        press_with(&mut panel, KeyCode::Char('v'), KeyModifiers::CONTROL);
        assert_eq!(edit_text(&panel), format!("alpha{clip}"));
    }

    /// While the cell editor is open the clipboard commands are its, not the
    /// grid's: with nothing selected `Copy` does nothing (and writes nothing),
    /// and a paste lands at the editor's cursor.
    #[test]
    fn the_clipboard_commands_act_on_an_open_cell_editor() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_col = 1; // name: "alpha"
        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::Home);
        assert!(matches!(
            panel.handle_command(PanelCommand::Copy),
            CommandResult::Handled(false)
        ));
        assert!(matches!(
            panel.handle_command(PanelCommand::PasteText { text: "my ".into() }),
            CommandResult::Handled(true)
        ));
        assert_eq!(edit_text(&panel), "my alpha");
    }

    /// Escape must leave both the cell and the database untouched.
    #[test]
    fn escape_discards_the_edit() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_col = 1;

        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::Char('!'));
        press(&mut panel, KeyCode::Esc);

        assert!(panel.edit.is_none());
        assert_eq!(
            panel.page.rows[0][1],
            termide_db::DbValue::Text("alpha".into())
        );
    }

    /// The second Enter writes the value and the grid shows it without a
    /// refetch; the value must also be in the database.
    #[test]
    fn second_enter_saves_the_edit() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_col = 1;

        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::End);
        press(&mut panel, KeyCode::Backspace);
        press(&mut panel, KeyCode::Char('X'));
        press(&mut panel, KeyCode::Enter);
        settle(&mut panel, |p| p.edit.is_none() && p.update_rx.is_none());

        assert_eq!(
            panel.page.rows[0][1],
            termide_db::DbValue::Text("alphX".into()),
            "grid did not pick up the saved value"
        );
        let (message, is_error) = panel.edit_status.clone().expect("status message");
        assert!(!is_error, "{message}");

        // Confirm the write landed by reading through a fresh connection.
        let conn = termide_db::DbConnection::connect(&url).unwrap();
        let page = conn
            .page(PageRequest {
                table: "keyed".to_string(),
                filters: vec![],
                order_by: vec![],
                limit: 10,
                offset: 0,
            })
            .recv()
            .unwrap()
            .unwrap();
        assert!(page
            .rows
            .iter()
            .any(|r| r[1] == termide_db::DbValue::Text("alphX".into())));
    }

    /// The summary is the panel's status segments, so it stays whatever the
    /// app's messages do; a saved edit adds "Saved" until the next key.
    #[test]
    fn the_status_summary_stays_and_saved_shows_until_the_next_key() {
        let texts = |p: &DbPanel| {
            p.status_segments()
                .iter()
                .map(|s| s.text.clone())
                .collect::<String>()
        };
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        assert!(texts(&panel).contains("keyed"), "{}", texts(&panel));
        panel.grid.cursor_col = 1;

        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::Char('X'));
        press(&mut panel, KeyCode::Enter);
        settle(&mut panel, |p| p.edit.is_none() && p.update_rx.is_none());
        let events = panel.tick();
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, PanelEvent::SetStatusMessage { .. })),
            "good news is not a message of its own"
        );
        let saved = termide_i18n::t().db_edit_saved().to_string();
        assert!(texts(&panel).contains(&saved), "{}", texts(&panel));

        let events = Panel::handle_key(
            &mut panel,
            KeyChord::identity(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)),
        );
        assert!(!texts(&panel).contains(&saved), "{}", texts(&panel));
        assert!(events.iter().any(|e| matches!(e, PanelEvent::NeedsRedraw)));
    }

    /// An unchanged value closes the editor without touching the database.
    #[test]
    fn enter_on_an_unchanged_value_runs_no_query() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_col = 1;

        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::Enter);

        assert!(panel.edit.is_none());
        assert!(panel.update_rx.is_none(), "no UPDATE should be in flight");
        assert!(panel.edit_status.is_none());
    }

    /// A number column stores a number, not the digits as text.
    #[test]
    fn numeric_column_is_written_as_a_number() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.grid.cursor_col = 2; // n

        press(&mut panel, KeyCode::Enter);
        press(&mut panel, KeyCode::Backspace);
        press(&mut panel, KeyCode::Backspace);
        press(&mut panel, KeyCode::Char('4'));
        press(&mut panel, KeyCode::Char('2'));
        press(&mut panel, KeyCode::Enter);
        settle(&mut panel, |p| p.edit.is_none() && p.update_rx.is_none());

        assert_eq!(panel.page.rows[0][2], termide_db::DbValue::Int(42));
    }

    /// The row editor's changes are applied one column at a time; every change
    /// must land, and NULL must clear the cell rather than store text.
    #[test]
    fn row_editor_changes_are_all_applied() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");

        panel.open_row_detail();
        panel.apply_row_edit(termide_modal::DbRowEditResult {
            changes: vec![
                ("name".to_string(), None),
                ("n".to_string(), Some("77".to_string())),
            ],
            copy: None,
        });
        settle(&mut panel, |p| p.writes.is_empty() && p.writing.is_none());

        assert_eq!(panel.page.rows[0][1], termide_db::DbValue::Null);
        assert_eq!(panel.page.rows[0][2], termide_db::DbValue::Int(77));
        let (message, is_error) = panel.edit_status.clone().expect("status message");
        assert!(!is_error, "{message}");
    }

    /// Add `other` to the fixture: the columns of `keyed`, and a row with
    /// the key of its first one.
    fn add_other_table(url: &str) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let pool = sqlx::SqlitePool::connect(url).await.unwrap();
            for sql in [
                "CREATE TABLE other (id INTEGER PRIMARY KEY, name TEXT, n INTEGER)",
                "INSERT INTO other (id, name, n) VALUES (1, 'other', 1)",
            ] {
                sqlx::query(sql).execute(&pool).await.unwrap();
            }
            pool.close().await;
        });
    }

    /// The first row of `table`, read over a connection of its own.
    fn stored_row(url: &str, table: &str) -> Vec<termide_db::DbValue> {
        let conn = termide_db::DbConnection::connect(url).unwrap();
        let request = PageRequest {
            table: table.to_string(),
            filters: vec![],
            order_by: vec![("id".to_string(), SortDir::Asc)],
            limit: 1,
            offset: 0,
        };
        let page = conn.page(request).recv().unwrap().unwrap();
        page.rows[0].clone()
    }

    fn row_changes() -> termide_modal::DbRowEditResult {
        termide_modal::DbRowEditResult {
            changes: vec![
                ("name".to_string(), Some("edited".to_string())),
                ("n".to_string(), Some("77".to_string())),
            ],
            copy: None,
        }
    }

    /// A row's updates stay with its table when another one, with the same
    /// key, is opened before all of them are written; an edit there waits
    /// for them.
    #[test]
    fn a_row_edit_stays_in_its_table_when_another_is_opened() {
        use termide_db::DbValue::{Int, Text};
        let (_dir, url) = fixture();
        add_other_table(&url);
        let mut panel = open_table(&url, "keyed");
        panel.open_row_detail();
        panel.apply_row_edit(row_changes());
        panel.selected_table = Some("other".to_string());
        panel.reload_table();
        assert!(panel.row_key(0).is_none(), "the page is still of `keyed`");
        settle(&mut panel, |p| {
            p.writing.is_none() && !p.page_stale && p.primary_key_rx.is_none()
        });

        let untouched = vec![Int(1), Text("other".into()), Int(1)];
        assert_eq!(panel.page.rows[0], untouched);
        assert_eq!(stored_row(&url, "other"), untouched);
        assert_eq!(
            stored_row(&url, "keyed"),
            [Int(1), Text("edited".into()), Int(77)]
        );
    }

    /// What is left of a row's updates does not go to the next connection,
    /// which may be another database's; the user is told.
    #[test]
    fn a_row_edit_does_not_go_on_over_another_connection() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        panel.open_row_detail();
        panel.apply_row_edit(row_changes());
        panel.reconnect();
        settle(&mut panel, |p| {
            p.is_connected() && p.writing.is_none() && p.writes.is_empty()
        });

        assert_eq!(stored_row(&url, "keyed")[2], termide_db::DbValue::Int(10));
        let (message, is_error) = panel.edit_status.clone().expect("status message");
        assert!(is_error, "{message}");
    }

    /// A copy action carries no changes, so nothing is written.
    #[test]
    fn row_editor_copy_action_writes_nothing() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");

        panel.open_row_detail();
        panel.apply_row_edit(termide_modal::DbRowEditResult {
            changes: vec![],
            copy: Some("json".to_string()),
        });

        assert!(panel.update_rx.is_none());
        assert!(panel.writes.is_empty());
        assert_eq!(
            panel.page.rows[0][1],
            termide_db::DbValue::Text("alpha".into())
        );
    }

    /// The grid lays itself out on render: a click on a header sorts by that
    /// column, and a click on a cell moves the cursor there.
    #[test]
    fn mouse_clicks_hit_the_rendered_grid() {
        use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "keyed");
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        panel.render_content(area, &mut buf, true, None, None);
        let click = |column, row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };

        // Row 0 is the selector, row 1 the header, rows 2.. the data;
        // columns: " id  │ name  │ n   │".
        panel.handle_mouse_impl(click(8, 3));
        assert_eq!((panel.grid.cursor_row, panel.grid.cursor_col), (1, 1));

        panel.handle_mouse_impl(click(1, 1));
        assert_eq!(panel.grid.cursor_col, 0);
        assert_eq!(panel.order_by, vec![("id".to_string(), SortDir::Asc)]);
    }

    /// Without a primary key there is no way to name one row, so the editor
    /// refuses to open and says why.
    #[test]
    fn table_without_a_primary_key_refuses_editing() {
        let (_dir, url) = fixture();
        let mut panel = open_table(&url, "unkeyed");

        press(&mut panel, KeyCode::Enter);

        assert!(panel.edit.is_none());
        assert!(
            panel.query_error.is_some(),
            "the refusal must be visible to the user"
        );
    }
}
