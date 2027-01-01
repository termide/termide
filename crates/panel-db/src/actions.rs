//! Keyboard handling and grid navigation for [`DbPanel`].

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use termide_core::{KeyChord, PanelEvent};
use termide_db::{Condition, FilterOp, SortDir, TypeCategory};
use termide_modal::{
    ActiveModal, DbFilterColumn, DbFilterModal, DbFilterResult, DbRowEditColumn, DbRowEditModal,
    DbRowEditResult,
};
use termide_state::PendingAction;
use termide_ui::GridHit;

use crate::dropdown::DropdownKey;
use crate::filter::{label_for, op_from_label, operators_for, parse_value};
use crate::format::{row_to_insert, row_to_json, tsv_escape};
use crate::{DbPanel, Section};

impl DbPanel {
    pub(crate) fn handle_key_impl(&mut self, chord: KeyChord) -> Vec<PanelEvent> {
        let key = chord.raw;
        let code = key.code;

        // Drain any ready async results first so a held key acts on fresh data
        // (page turns apply as the DB responds, not only on the next tick).
        self.poll_async();

        // Refresh works regardless of focus / open dropdowns.
        if self.hotkeys.matches("refresh", &key) {
            self.refresh_catalog();
            return self.redraw();
        }

        // An open dropdown captures navigation.
        if self.db_dd.open {
            return match self.db_dd.handle_key(code, self.databases.len()) {
                DropdownKey::Pick(i) => {
                    if let Some(db) = self.databases.get(i).cloned() {
                        self.select_database(db);
                    }
                    self.redraw()
                }
                DropdownKey::Nav | DropdownKey::Closed => self.redraw(),
                DropdownKey::Unhandled => vec![],
            };
        }
        if self.table_dd.open {
            return match self.table_dd.handle_key(code, self.tables.len()) {
                DropdownKey::Pick(i) => {
                    if let Some(name) = self.tables.get(i).cloned() {
                        if self.selected_table.as_deref() != Some(name.as_str()) {
                            self.selected_table = Some(name);
                            self.reload_table();
                        }
                    }
                    self.redraw()
                }
                DropdownKey::Nav | DropdownKey::Closed => self.redraw(),
                DropdownKey::Unhandled => vec![],
            };
        }

        match code {
            KeyCode::Tab | KeyCode::BackTab => {
                self.cycle_section();
                return self.redraw();
            }
            _ => {}
        }

        match self.section {
            Section::DbSelector => self.handle_db_selector_key(code),
            Section::TableSelector => self.handle_selector_key(code),
            Section::Grid => self.handle_grid_key(key),
        }
    }

    /// Move focus to the next zone (the DB selector exists only when the URL
    /// omitted a database).
    fn cycle_section(&mut self) {
        self.section = match self.section {
            Section::DbSelector => Section::TableSelector,
            Section::TableSelector => Section::Grid,
            Section::Grid => {
                if self.needs_db_pick {
                    Section::DbSelector
                } else {
                    Section::TableSelector
                }
            }
        };
    }

    fn handle_db_selector_key(&mut self, code: KeyCode) -> Vec<PanelEvent> {
        match code {
            KeyCode::Enter | KeyCode::Char(' ') => {
                if !self.databases.is_empty() {
                    let idx = self
                        .selected_db
                        .as_ref()
                        .and_then(|d| self.databases.iter().position(|n| n == d))
                        .unwrap_or(0);
                    self.db_dd.open_at(idx);
                }
                self.redraw()
            }
            KeyCode::Down => {
                self.section = Section::TableSelector;
                self.redraw()
            }
            _ => vec![],
        }
    }

    fn handle_selector_key(&mut self, code: KeyCode) -> Vec<PanelEvent> {
        match code {
            KeyCode::Enter | KeyCode::Char(' ') => {
                if !self.tables.is_empty() {
                    let idx = self
                        .selected_table
                        .as_ref()
                        .and_then(|t| self.tables.iter().position(|n| n == t))
                        .unwrap_or(0);
                    self.table_dd.open_at(idx);
                }
                self.redraw()
            }
            KeyCode::Down => {
                self.section = Section::Grid;
                self.redraw()
            }
            _ => vec![],
        }
    }

    fn handle_grid_key(&mut self, key: KeyEvent) -> Vec<PanelEvent> {
        if !self.is_connected() {
            return vec![];
        }

        // An open cell editor owns the keyboard: typing must not reach the
        // grid's navigation or its action hotkeys.
        if self.edit.is_some() {
            return self.handle_edit_key(key);
        }

        if key.code == KeyCode::Enter {
            return self.begin_edit();
        }

        // Configurable action hotkeys (see [database.keybindings]).
        if self.hotkeys.matches("sort", &key) {
            self.cycle_sort();
            return self.redraw();
        }
        if self.hotkeys.matches("filter", &key) {
            self.open_filter();
            return self.redraw();
        }
        if self.hotkeys.matches("clear_filter", &key) {
            return if self.clear_filters() {
                self.redraw()
            } else {
                vec![]
            };
        }
        if self.hotkeys.matches("detail", &key) {
            self.open_row_detail();
            return self.redraw();
        }
        if self.hotkeys.matches("copy_row", &key) {
            return self.copy(true);
        }

        // Fixed navigation keys.
        let changed = match key.code {
            KeyCode::Up => self.grid_up(),
            KeyCode::Down => self.grid_down(),
            KeyCode::Left => self.grid.move_left(),
            KeyCode::Right => self.grid.move_right(self.col_count()),
            KeyCode::PageDown => self.grid_page(true),
            KeyCode::PageUp => self.grid_page(false),
            KeyCode::Home => self.grid_home(),
            KeyCode::End => self.grid_end(),
            _ => false,
        };
        if changed {
            self.redraw()
        } else {
            vec![]
        }
    }

    /// Mouse: click the table selector to open it; click a column header to
    /// cycle its sort; click a data cell to move the cursor there.
    pub(crate) fn handle_mouse_impl(&mut self, event: MouseEvent) -> Vec<PanelEvent> {
        if event.kind != MouseEventKind::Down(MouseButton::Left) {
            return vec![];
        }
        let (row, col) = (event.row, event.column);

        // First item row sits just below the dropdown's top border.
        let list_top = self.selector_y + 2;

        // Open DB dropdown: pick a database.
        if self.db_dd.open {
            if let Some(idx) = self.db_dd.index_at_row(row, list_top) {
                if let Some(db) = self.databases.get(idx).cloned() {
                    self.db_dd.open = false;
                    self.select_database(db);
                    return self.redraw();
                }
            }
            self.db_dd.open = false;
            return self.redraw();
        }
        // Open table dropdown: pick a table.
        if self.table_dd.open {
            if let Some(idx) = self.table_dd.index_at_row(row, list_top) {
                if let Some(name) = self.tables.get(idx).cloned() {
                    self.table_dd.open = false;
                    if self.selected_table.as_deref() != Some(name.as_str()) {
                        self.selected_table = Some(name);
                        self.reload_table();
                    }
                    return self.redraw();
                }
            }
            self.table_dd.open = false;
            return self.redraw();
        }

        // Click on the selector row → open the DB or table dropdown depending
        // on which chip was hit.
        if row == self.selector_y {
            let on_table = !self.needs_db_pick || col >= self.table_selector_x;
            if on_table {
                self.section = Section::TableSelector;
                if !self.tables.is_empty() {
                    let idx = self
                        .selected_table
                        .as_ref()
                        .and_then(|t| self.tables.iter().position(|n| n == t))
                        .unwrap_or(0);
                    self.table_dd.open_at(idx);
                }
            } else {
                self.section = Section::DbSelector;
                if !self.databases.is_empty() {
                    let idx = self
                        .selected_db
                        .as_ref()
                        .and_then(|d| self.databases.iter().position(|n| n == d))
                        .unwrap_or(0);
                    self.db_dd.open_at(idx);
                }
            }
            return self.redraw();
        }

        if !self.is_connected() {
            return vec![];
        }

        match self.grid.hit(col, row) {
            // Click on a column header → sort by that column.
            Some(GridHit::Header(col_idx)) => {
                self.section = Section::Grid;
                self.grid.cursor_col = col_idx;
                self.cycle_sort();
                self.redraw()
            }
            // Click on a data cell → move the cursor there.
            Some(GridHit::Cell { row, col }) => {
                self.section = Section::Grid;
                self.grid.cursor_row = row;
                if let Some(col_idx) = col {
                    self.grid.cursor_col = col_idx;
                }
                self.redraw()
            }
            None => vec![],
        }
    }

    /// Mouse wheel: an open selector list moves its cursor; otherwise the
    /// grid's cursor moves three rows a notch (columns with Shift), paging
    /// the window as the arrow keys do.
    pub(crate) fn handle_wheel_impl(&mut self, event: MouseEvent, delta: i32) -> Vec<PanelEvent> {
        let steps = delta.unsigned_abs() as usize * 3;
        let code = if delta < 0 {
            KeyCode::Up
        } else {
            KeyCode::Down
        };
        if self.db_dd.open {
            for _ in 0..steps {
                self.db_dd.handle_key(code, self.databases.len());
            }
            return self.redraw();
        }
        if self.table_dd.open {
            for _ in 0..steps {
                self.table_dd.handle_key(code, self.tables.len());
            }
            return self.redraw();
        }
        if steps == 0 || !self.is_connected() || self.edit.is_some() {
            return vec![];
        }
        let horizontal = event.modifiers.contains(KeyModifiers::SHIFT);
        let mut changed = false;
        for _ in 0..steps {
            let moved = match (horizontal, delta < 0) {
                (true, true) => self.grid.move_left(),
                (true, false) => self.grid.move_right(self.col_count()),
                (false, true) => self.grid_up(),
                (false, false) => self.grid_down(),
            };
            if !moved {
                break;
            }
            changed = true;
            // A page turn replaces the rows: the rest waits for it.
            if self.loading_page() {
                break;
            }
        }
        if changed {
            self.redraw()
        } else {
            vec![]
        }
    }

    // --- navigation primitives (scroll is recomputed in render) ---

    /// True while a page fetch is in flight. Page turns are suppressed until it
    /// lands, so holding a key can't race ahead of (or loop over) stale data.
    pub(crate) fn loading_page(&self) -> bool {
        self.page_rx.is_some()
    }

    fn grid_down(&mut self) -> bool {
        // While a page is loading the visible rows are about to be replaced —
        // freeze the cursor so held keys can't walk the stale page.
        if self.loading_page() {
            return false;
        }
        let rows = self.page.rows.len();
        if rows == 0 {
            return false;
        }
        if self.grid.cursor_row + 1 < rows {
            self.grid.cursor_row += 1;
            true
        } else if self.page.has_more && !self.loading_page() {
            self.offset += self.page_rows;
            self.grid.cursor_row = 0;
            self.reload_page();
            true
        } else {
            false
        }
    }

    fn grid_up(&mut self) -> bool {
        if self.loading_page() {
            return false;
        }
        if self.grid.cursor_row > 0 {
            self.grid.cursor_row -= 1;
            true
        } else if self.offset > 0 && !self.loading_page() {
            self.offset = self.offset.saturating_sub(self.page_rows);
            // Land on the last row of the previous window once it loads.
            self.pending_bottom = true;
            self.grid.cursor_row = 0;
            self.reload_page();
            true
        } else {
            false
        }
    }

    fn grid_page(&mut self, down: bool) -> bool {
        if self.loading_page() {
            return false;
        }
        // One window already equals one screen, so a page turn is a window turn.
        let rows = self.page.rows.len();
        if rows == 0 {
            return false;
        }
        if down {
            if self.page.has_more && !self.loading_page() {
                self.offset += self.page_rows;
                self.grid.cursor_row = 0;
                self.reload_page();
                true
            } else if self.grid.cursor_row != rows - 1 {
                self.grid.cursor_row = rows - 1;
                true
            } else {
                false
            }
        } else if self.offset > 0 && !self.loading_page() {
            self.offset = self.offset.saturating_sub(self.page_rows);
            self.pending_bottom = true;
            self.grid.cursor_row = 0;
            self.reload_page();
            true
        } else if self.grid.cursor_row != 0 {
            self.grid.cursor_row = 0;
            true
        } else {
            false
        }
    }

    fn grid_home(&mut self) -> bool {
        if self.loading_page() {
            return false;
        }
        self.grid.cursor_col = 0;
        if self.offset > 0 && !self.loading_page() {
            self.offset = 0;
            self.grid.cursor_row = 0;
            self.reload_page();
            true
        } else if self.grid.cursor_row != 0 {
            self.grid.cursor_row = 0;
            true
        } else {
            false
        }
    }

    fn grid_end(&mut self) -> bool {
        if self.loading_page() {
            return false;
        }
        let Some(total) = self.total_rows else {
            return false;
        };
        if total <= 0 {
            return false;
        }
        let last_offset = ((total as u64 - 1) / self.page_rows) * self.page_rows;
        if last_offset != self.offset && !self.loading_page() {
            self.offset = last_offset;
            self.pending_bottom = true;
            self.grid.cursor_row = 0;
            self.reload_page();
            true
        } else {
            let last = self.page.rows.len().saturating_sub(1);
            if self.grid.cursor_row != last {
                self.grid.cursor_row = last;
                true
            } else {
                false
            }
        }
    }

    fn cycle_sort(&mut self) {
        let names = self.column_names();
        let Some(col) = names.get(self.grid.cursor_col).cloned() else {
            return;
        };
        let current = self
            .order_by
            .first()
            .and_then(|(c, d)| if *c == col { Some(*d) } else { None });
        self.order_by = match current {
            None => vec![(col, SortDir::Asc)],
            Some(SortDir::Asc) => vec![(col, SortDir::Desc)],
            Some(SortDir::Desc) => Vec::new(),
        };
        self.offset = 0;
        self.grid.cursor_row = 0;
        self.reload_page();
    }

    /// Text for the current cell (`whole_row == false`) or the whole row
    /// tab-separated (`whole_row == true`). `None` when there is no row/cell
    /// under the cursor.
    pub(crate) fn copy_text(&self, whole_row: bool) -> Option<String> {
        let row = self.page.rows.get(self.grid.cursor_row)?;
        if whole_row {
            Some(
                row.iter()
                    .map(|v| tsv_escape(&v.display()))
                    .collect::<Vec<_>>()
                    .join("\t"),
            )
        } else {
            Some(row.get(self.grid.cursor_col)?.display())
        }
    }

    fn copy(&self, whole_row: bool) -> Vec<PanelEvent> {
        let Some(text) = self.copy_text(whole_row) else {
            return vec![];
        };
        let t = termide_i18n::t();
        let message = if whole_row {
            t.db_copied_row()
        } else {
            t.db_copied_cell()
        }
        .to_string();
        vec![
            PanelEvent::CopyToClipboard(text),
            PanelEvent::SetStatusMessage {
                message,
                is_error: false,
            },
        ]
    }

    /// Start editing the cell under the cursor.
    ///
    /// Refused — with a message in the status line — when the row cannot be
    /// addressed: no table, no rows, a page still loading, or a table without a
    /// primary key. Better to say so than to open an editor whose Enter would
    /// fail.
    fn begin_edit(&mut self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        if self.selected_table.is_none() || self.page.rows.is_empty() {
            return vec![];
        }
        if self.loading_page() {
            return vec![];
        }
        if self.primary_key.is_empty() {
            self.query_error = Some(t.db_edit_needs_primary_key().to_string());
            return self.redraw();
        }
        let Some(row) = self.page.rows.get(self.grid.cursor_row) else {
            return vec![];
        };
        let Some(value) = row.get(self.grid.cursor_col) else {
            return vec![];
        };
        // A NULL cell opens as an empty field: typing replaces it with a value,
        // and leaving it empty writes an empty value rather than NULL. Use the
        // row editor to put NULL back.
        let text = if value.is_null() {
            String::new()
        } else {
            value.display()
        };
        self.query_error = None;
        // The value comes selected, as in a spreadsheet's editor: typing
        // replaces it, an arrow or Home/End drops the selection to edit it.
        let mut input = termide_ui::TextInput::with_text(text.clone());
        input.select_all();
        self.edit = Some(crate::CellEdit {
            row: self.grid.cursor_row,
            col: self.grid.cursor_col,
            input,
            original: text,
            saving: false,
        });
        self.redraw()
    }

    /// Keys while a cell editor is open: Enter commits, Escape cancels, the
    /// rest edits the text as in any other field.
    fn handle_edit_key(&mut self, key: KeyEvent) -> Vec<PanelEvent> {
        let Some(edit) = self.edit.as_mut() else {
            return vec![];
        };
        // While the write is in flight the editor is read-only; only Escape
        // (below) still applies, so a held Enter cannot queue a second write.
        if edit.saving && key.code != KeyCode::Esc {
            return vec![];
        }

        match key.code {
            KeyCode::Enter => return self.commit_edit(),
            KeyCode::Esc => {
                self.edit = None;
                return self.redraw();
            }
            _ => {}
        }
        match termide_ui::edit_text_input(&mut edit.input, key) {
            termide_ui::FieldEdit::NotHandled => vec![],
            _ => self.redraw(),
        }
    }

    /// Run the clipboard chord `Ctrl+<c>` (`c`, `x` or `v`) in the open cell
    /// editor — the clipboard commands the app routes to the panel. `false`
    /// when it did nothing (no selection to copy), so the key falls through.
    pub(crate) fn edit_clipboard(&mut self, c: char) -> bool {
        let Some(edit) = self.edit.as_mut() else {
            return false;
        };
        // A saving editor is read-only, but its text can still be copied.
        if edit.saving && c != 'c' {
            return true;
        }
        let key = KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
        termide_ui::edit_text_input(&mut edit.input, key) != termide_ui::FieldEdit::NotHandled
    }

    /// Paste `text` at the open cell editor's cursor (a bracketed paste).
    pub(crate) fn edit_paste(&mut self, text: &str) -> bool {
        let Some(edit) = self.edit.as_mut() else {
            return false;
        };
        if !edit.saving {
            edit.input.paste(text);
        }
        true
    }

    /// Commit the open editor. An unchanged value just closes it — no query.
    fn commit_edit(&mut self) -> Vec<PanelEvent> {
        let Some(edit) = self.edit.as_ref() else {
            return vec![];
        };
        if !edit.is_dirty() {
            self.edit = None;
            return self.redraw();
        }
        let Some(column) = self.page.columns.get(edit.col).cloned() else {
            self.edit = None;
            return self.redraw();
        };
        let Some(target) = self.row_target_at(edit.row) else {
            self.query_error = Some(termide_i18n::t().db_edit_needs_primary_key().to_string());
            self.edit = None;
            return self.redraw();
        };
        // The typed text is interpreted against the column's type category, so
        // a number column stores a number rather than its digits as text.
        let category = self
            .columns
            .iter()
            .find(|c| c.name == column)
            .map(|c| c.category)
            .unwrap_or(TypeCategory::Text);
        let value = parse_value(category, edit.input.text());

        if self.is_connected() {
            if let Some(edit) = self.edit.as_mut() {
                edit.saving = true;
            }
            self.queue_writes([crate::CellWrite {
                target,
                column,
                value,
            }]);
        }
        self.redraw()
    }

    /// Primary-key columns and values for the row at `index` in the page.
    /// `None` when the page does not carry every key column, or still shows
    /// the rows of another table.
    pub(crate) fn row_key(&self, index: usize) -> Option<Vec<(String, termide_db::DbValue)>> {
        if self.primary_key.is_empty() || self.page_stale {
            return None;
        }
        let row = self.page.rows.get(index)?;
        self.primary_key
            .iter()
            .map(|name| {
                let col = self.page.columns.iter().position(|c| c == name)?;
                Some((name.clone(), row.get(col)?.clone()))
            })
            .collect()
    }

    /// The row at `index` in the page, as an edit addresses it.
    fn row_target_at(&self, index: usize) -> Option<crate::RowTarget> {
        Some(crate::RowTarget {
            connection: self.connection,
            table: self.selected_table.clone()?,
            key: self.row_key(index)?,
        })
    }

    /// Open the row editor for the current row.
    ///
    /// It is also the row *viewer*: values are shown in full rather than
    /// clipped to a column width, and the copy-format buttons stay on the
    /// button bar. Without a primary key the fields are read-only and the modal
    /// says why, so the row can still be read and copied.
    pub(crate) fn open_row_detail(&mut self) {
        let names = self.column_names();
        let Some(row) = self.page.rows.get(self.grid.cursor_row) else {
            return;
        };
        let table = self.selected_table.clone().unwrap_or_default();
        let t = termide_i18n::t();

        let columns: Vec<DbRowEditColumn> = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let value = match row.get(i) {
                    Some(v) if v.is_null() => None,
                    Some(v) => Some(v.display()),
                    None => Some(String::new()),
                };
                DbRowEditColumn {
                    name: name.clone(),
                    value,
                    nullable: self
                        .columns
                        .iter()
                        .find(|c| &c.name == name)
                        .is_some_and(|c| c.nullable),
                    is_key: self.primary_key.iter().any(|k| k == name),
                }
            })
            .collect();

        let tsv = row
            .iter()
            .map(|v| tsv_escape(&v.display()))
            .collect::<Vec<_>>()
            .join("\t");
        let json = row_to_json(&names, row);
        let insert = row_to_insert(&table, &names, row);

        let notice = self
            .primary_key
            .is_empty()
            .then(|| t.db_edit_needs_primary_key().to_string());
        let modal = DbRowEditModal::new(t.db_row_title_fmt(&table), columns, notice)
            .focus_column(self.grid.cursor_col);
        self.row_target = self.row_target_at(self.grid.cursor_row);
        self.modal_request = Some((
            PendingAction::DbRowEdit { tsv, json, insert },
            ActiveModal::DbRowEdit(Box::new(modal)),
        ));
    }

    /// Apply what the row editor returned: a copy action, or one UPDATE per
    /// changed column.
    ///
    /// The updates go to the row the editor was opened for, whatever the
    /// panel shows by now. They are queued and sent one at a time — the
    /// connection runs a single statement at a time, and applying them in
    /// order means a failure stops the rest instead of leaving half a row
    /// written by racing queries.
    pub fn apply_row_edit(&mut self, result: DbRowEditResult) {
        let target = self.row_target.take();
        if result.copy.is_some() || result.changes.is_empty() {
            return;
        }
        let Some(target) = target else {
            self.edit_status = Some((
                termide_i18n::t().db_edit_needs_primary_key().to_string(),
                true,
            ));
            return;
        };
        let writes: Vec<_> = result
            .changes
            .into_iter()
            .map(|(column, value)| {
                let category = self.category_of(&column);
                let value = match value {
                    Some(text) => parse_value(category, &text),
                    None => termide_db::DbValue::Null,
                };
                crate::CellWrite {
                    target: target.clone(),
                    column,
                    value,
                }
            })
            .collect();
        self.queue_writes(writes);
    }

    /// Open the per-column filter modal listing every column.
    fn open_filter(&mut self) {
        if self.columns.is_empty() {
            return;
        }
        let columns: Vec<DbFilterColumn> = self
            .columns
            .iter()
            .map(|c| {
                let operators: Vec<String> = operators_for(c.category)
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                // Pre-select from any existing condition on this column.
                let existing = self.filters.iter().find(|f| f.column == c.name);
                let op = existing.and_then(|f| {
                    let label = label_for(f.op);
                    operators.iter().position(|o| o == label)
                });
                let value = existing
                    .and_then(|f| f.value.as_ref())
                    .map(|v| v.display())
                    .unwrap_or_default();
                DbFilterColumn {
                    name: c.name.clone(),
                    operators,
                    op,
                    value,
                }
            })
            .collect();
        let modal = DbFilterModal::new(columns).focus_column(self.grid.cursor_col);
        self.modal_request = Some((
            PendingAction::DbFilter,
            ActiveModal::DbFilter(Box::new(modal)),
        ));
    }

    /// Clear all filters. Returns true if anything changed.
    fn clear_filters(&mut self) -> bool {
        if self.filters.is_empty() {
            return false;
        }
        self.filters.clear();
        self.offset = 0;
        self.grid.cursor_row = 0;
        self.reload_all();
        true
    }

    /// Apply a result from the filter modal (called by the app on the active
    /// panel): replace the whole filter set with the modal's conditions.
    pub fn apply_filter_result(&mut self, r: DbFilterResult) {
        let mut filters = Vec::new();
        for c in r.conditions {
            let Some(op) = op_from_label(&c.op) else {
                continue;
            };
            let needs_value = !matches!(op, FilterOp::IsNull | FilterOp::IsNotNull);
            // An operator with no value isn't a usable condition — skip it
            // rather than send an invalid (e.g. `integer = ''`) query.
            if needs_value && c.value.trim().is_empty() {
                continue;
            }
            let value = needs_value.then(|| parse_value(self.category_of(&c.column), &c.value));
            filters.push(Condition {
                column: c.column,
                op,
                value,
            });
        }
        self.filters = filters;
        self.query_error = None;
        self.offset = 0;
        self.grid.cursor_row = 0;
        self.reload_all();
    }

    /// Type category of a column by name (defaults to Text when unknown).
    fn category_of(&self, name: &str) -> TypeCategory {
        self.columns
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.category)
            .unwrap_or(TypeCategory::Text)
    }

    /// Standard "something changed" response: redraw + refresh the status bar.
    fn redraw(&self) -> Vec<PanelEvent> {
        let mut events = vec![PanelEvent::NeedsRedraw];
        events.extend(self.status_event());
        events
    }
}
