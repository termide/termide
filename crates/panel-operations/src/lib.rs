//! Operations Panel for termide.
//!
//! Provides a panel for displaying and managing active file operations
//! (copy, move, upload, download, delete) with progress tracking.

pub mod rendering;

use std::path::Path;
use std::time::Instant;

use crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{buffer::Buffer, layout::Rect, widgets::Widget};

use termide_config::Config;
use termide_core::{
    CommandResult, ConfirmAction, HeightMode, HotkeyTable, Panel, PanelCommand, PanelEvent,
    PanelState, RenderContext, ThemeColors, WidthPreference,
};
use termide_file_ops::OperationId;
use termide_state::{ActiveOperation, CommandEnd, OperationProgress, OperationType};
use termide_theme::Theme;
use termide_ui::ListCursor;

/// Lightweight snapshot of an operation for rendering.
/// Copied from ActiveOperation to avoid borrowing issues.
#[derive(Debug, Clone)]
pub struct OperationSnapshot {
    pub id: OperationId,
    pub op_type: OperationType,
    pub source: String,
    pub dest: String,
    pub progress: OperationProgress,
    pub is_paused: bool,
    pub is_scanning: bool,
    pub started_at: Instant,
    pub speed: f64, // bytes per second
    /// The project a command runs in, when it is not the current one.
    pub project: Option<String>,
    /// How the command ended, when its card stays after it.
    pub ended: Option<CommandEnd>,
}

impl OperationSnapshot {
    /// Create a snapshot from an ActiveOperation reference, with
    /// `current_project` the root of the project on screen.
    pub fn from_active(op: &ActiveOperation, current_project: &Path) -> Self {
        Self {
            id: op.id,
            op_type: op.op_type,
            source: op.source.clone(),
            dest: op.dest.clone(),
            progress: op.progress.clone(),
            is_paused: op.is_paused,
            is_scanning: op.is_scanning,
            started_at: op.started_at,
            speed: op.speed_tracker.speed(),
            project: (op.op_type.is_command() && op.project != current_project)
                .then(|| termide_core::util::shorten_home_path(&op.project.display().to_string())),
            ended: op.ended,
        }
    }

    /// Card height for this operation based on its type and state.
    /// Type label and percent are in the border title, not content lines.
    pub fn card_height(&self) -> u16 {
        let is_command = self.op_type.is_command();
        let has_dest = !self.dest.is_empty();
        let has_data = !self.is_scanning && self.op_type.has_data_progress();
        // Content lines:
        //   Command: dest(?) + project(?) + elapsed(1) (name is in border title)
        //   File op: bar(1) + source(1) + dest(?) + files(1) + data+speed(?) + elapsed(1)
        let content_lines: u16 = if is_command {
            has_dest as u16 + self.project.is_some() as u16 + 1
        } else {
            1 // progress bar
            + 1 // source path
            + has_dest as u16
            + 1 // files count
            + if has_data { 2 } else { 0 }
            + 1 // elapsed
        };
        content_lines + 2 // + top/bottom border
    }
}

/// Operations Panel - shows active file operations
pub struct OperationsPanel {
    /// Selected operation and the first card shown; the window is kept by
    /// card heights here, not by [`ListCursor::ensure_visible`].
    cursor: ListCursor,
    /// Cached theme colors for rendering
    cached_theme: ThemeColors,
    /// Cached vim_mode setting
    vim_mode: bool,
    /// Last rendered area (for mouse handling)
    last_area: Rect,
    /// Card areas for mouse click detection (operation_index, area)
    card_areas: Vec<(usize, Rect)>,
    /// Snapshot of operations for rendering (updated before each render)
    operations: Vec<OperationSnapshot>,
    /// Hotkey table for configurable keyboard shortcuts
    hotkeys: HotkeyTable,
}

impl OperationsPanel {
    /// Create a new Operations panel
    pub fn new() -> Self {
        Self {
            cursor: ListCursor::default(),
            cached_theme: ThemeColors::default(),
            vim_mode: false,
            last_area: Rect::default(),
            card_areas: Vec::new(),
            operations: Vec::new(),
            hotkeys: HotkeyTable::default(),
        }
    }

    /// Update operations snapshot from active operations, with
    /// `current_project` the root of the project on screen.
    /// Should be called before rendering.
    pub fn update_operations(&mut self, operations: &[&ActiveOperation], current_project: &Path) {
        let selected = self.selected_operation_id();
        let previous_index = self.cursor.selected;
        self.operations = operations
            .iter()
            .map(|op| OperationSnapshot::from_active(op, current_project))
            .collect();

        // The selection follows its operation when others finish or start
        // around it; when it finished itself, the one now in its place is
        // selected.
        if let Some(index) =
            selected.and_then(|id| self.operations.iter().position(|op| op.id == id))
        {
            self.cursor.selected = index;
        }
        if !self.operations.is_empty() && self.cursor.selected >= self.operations.len() {
            self.cursor.selected = self.operations.len() - 1;
        }
        if self.cursor.selected != previous_index {
            let total = self.operations.len();
            self.ensure_cursor_visible_up();
            self.ensure_cursor_visible(total);
        }
    }

    /// Get the currently selected operation ID.
    pub fn selected_operation_id(&self) -> Option<OperationId> {
        self.operations.get(self.cursor.selected).map(|op| op.id)
    }

    /// Build the "confirm cancel" event for the selected operation, if any.
    /// Cancelling an operation is always gated behind a confirmation modal
    /// (Esc and Delete/Backspace alike); the actual cancel runs only after
    /// the user accepts. A command that has ended is only taken off the
    /// panel, with nothing to ask. Returns `None` when nothing is selected.
    fn cancel_confirm(&self) -> Option<PanelEvent> {
        let op = self.operations.get(self.cursor.selected)?;
        let op_id = op.id;
        if op.ended.is_some() {
            return Some(PanelEvent::DismissOperation(op_id));
        }
        let t = termide_i18n::t();
        Some(PanelEvent::ShowConfirm {
            message: t.operation_cancel_confirm().to_string(),
            on_confirm: ConfirmAction::CancelOperation(op_id),
        })
    }

    /// The event showing the output of operation `index`, if it has any.
    fn show_output(&self, index: usize) -> Option<PanelEvent> {
        let op = self.operations.get(index)?;
        op.op_type
            .has_live_output()
            .then_some(PanelEvent::ShowOperationOutput(op.id))
    }

    /// Get operations snapshot for rendering.
    pub fn operations(&self) -> &[OperationSnapshot] {
        &self.operations
    }

    /// Get currently selected operation index
    pub fn selected_index(&self) -> usize {
        self.cursor.selected
    }

    /// Set selected operation index
    pub fn set_selected(&mut self, index: usize) {
        self.cursor.selected = index;
    }

    /// Select next operation
    pub fn select_next(&mut self, total: usize) {
        if self.cursor.next(total) {
            self.ensure_cursor_visible(total);
        }
    }

    /// Select previous operation
    pub fn select_prev(&mut self) {
        if self.cursor.prev() {
            self.ensure_cursor_visible_up();
        }
    }

    /// Select first operation
    pub fn select_first(&mut self) {
        self.cursor.reset();
    }

    /// Select last operation
    pub fn select_last(&mut self, total: usize) {
        if total > 0 {
            self.cursor.selected = total - 1;
            self.ensure_cursor_visible(total);
        }
    }

    /// Ensure cursor is visible after moving down
    fn ensure_cursor_visible(&mut self, total: usize) {
        let viewport_height = self.last_area.height;
        // Count how many cards fit starting from the first card shown
        let visible_cards = self.count_visible_cards(viewport_height);

        if visible_cards == 0 {
            return;
        }

        // Adjust scroll if cursor is below visible area
        if self.cursor.selected >= self.cursor.offset + visible_cards {
            self.cursor.offset = self.cursor.selected.saturating_sub(visible_cards) + 1;
        }

        // Clamp scroll offset to valid range
        let max_scroll = total.saturating_sub(visible_cards);
        self.cursor.offset = self.cursor.offset.min(max_scroll);
    }

    /// Count how many operations fit in the given viewport height starting from the first card shown.
    fn count_visible_cards(&self, viewport_height: u16) -> usize {
        let mut y = 0u16;
        let mut count = 0;
        for op in self.operations.iter().skip(self.cursor.offset) {
            let h = op.card_height();
            if y + h > viewport_height {
                break;
            }
            y += h;
            count += 1;
        }
        count
    }

    /// Ensure cursor is visible after moving up
    fn ensure_cursor_visible_up(&mut self) {
        if self.cursor.selected < self.cursor.offset {
            self.cursor.offset = self.cursor.selected;
        }
    }

    /// The first card shown when the list is scrolled to its end: the last
    /// cards that fit the viewport, at least the last one.
    fn max_scroll(&self) -> usize {
        let height = self.last_area.height;
        let mut used = 0u16;
        let mut first = self.operations.len();
        for op in self.operations.iter().rev() {
            let h = op.card_height();
            if used.saturating_add(h) > height && first < self.operations.len() {
                break;
            }
            used = used.saturating_add(h);
            first -= 1;
        }
        first.min(self.operations.len().saturating_sub(1))
    }

    /// Scroll the list by `delta` cards, keeping the selection on screen.
    fn scroll_by(&mut self, delta: i32) {
        let total = self.operations.len();
        if total == 0 {
            return;
        }
        let step = delta.unsigned_abs() as usize;
        self.cursor.offset = if delta < 0 {
            self.cursor.offset.saturating_sub(step)
        } else {
            (self.cursor.offset + step).min(self.max_scroll())
        };
        let visible = self.count_visible_cards(self.last_area.height).max(1);
        let last_shown = (self.cursor.offset + visible - 1).min(total - 1);
        self.cursor.selected = self.cursor.selected.clamp(self.cursor.offset, last_shown);
    }
}

impl Default for OperationsPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl Panel for OperationsPanel {
    fn name(&self) -> &'static str {
        "operations"
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferNarrow
    }

    /// Exactly the rows the cards need — the panel grows and shrinks with
    /// the operation list instead of taking a share of the column. Two rows
    /// for the border, then the cards, or the one-line notice when empty.
    fn height_mode(&self) -> HeightMode {
        let content = if self.operations.is_empty() {
            1
        } else {
            self.operations
                .iter()
                .fold(0u16, |rows, op| rows.saturating_add(op.card_height()))
        };
        HeightMode::FitContent(content.saturating_add(2))
    }

    fn title(&self) -> String {
        let t = termide_i18n::t();
        t.panel_operations().to_string()
    }

    fn prepare_render(&mut self, theme: &Theme, config: &std::sync::Arc<Config>) {
        self.cached_theme = ThemeColors::from(theme);
        self.vim_mode = config.general.vim_mode;
        // Operations panel has no configurable hotkeys — vim navigation only
        let _ = &self.hotkeys;
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        self.last_area = area;

        if self.operations.is_empty() {
            self.render_empty(area, buf, ctx);
            return;
        }

        // Render operations using the custom rendering function
        let card_areas = rendering::render_operations_panel_snapshots(
            &self.operations,
            self.cursor.selected,
            self.cursor.offset,
            area,
            buf,
            ctx.is_focused,
            rendering::CardColors {
                fg: ctx.theme.fg,
                accent: ctx.theme.border_focused,
                disabled: ctx.theme.disabled,
                error: ctx.theme.error,
            },
        );

        self.card_areas = card_areas;
    }

    fn handle_key(&mut self, chord: termide_core::KeyChord) -> Vec<PanelEvent> {
        // No text input here: every key is a shortcut, matched on the
        // layout-normalized form so it works on a Cyrillic layout too.
        let key = chord.canonical;
        let total = self.operations.len();
        let mut events = vec![];

        match key.code {
            // Navigation
            KeyCode::Up | KeyCode::Char('k') if self.vim_mode || key.code == KeyCode::Up => {
                self.select_prev();
                events.push(PanelEvent::NeedsRedraw);
            }
            KeyCode::Down | KeyCode::Char('j') if self.vim_mode || key.code == KeyCode::Down => {
                self.select_next(total);
                events.push(PanelEvent::NeedsRedraw);
            }
            KeyCode::Home | KeyCode::Char('g') if self.vim_mode || key.code == KeyCode::Home => {
                self.select_first();
                events.push(PanelEvent::NeedsRedraw);
            }
            KeyCode::End | KeyCode::Char('G') if self.vim_mode || key.code == KeyCode::End => {
                self.select_last(total);
                events.push(PanelEvent::NeedsRedraw);
            }

            // Show the output of a background command
            KeyCode::Enter => events.extend(self.show_output(self.cursor.selected)),

            // Pause/Resume (Space)
            KeyCode::Char(' ') => {
                if let Some(op_id) = self.selected_operation_id() {
                    events.push(PanelEvent::ToggleOperationPause(op_id));
                }
            }

            // Cancel operation (Delete/F8). Like Escape, cancelling
            // always asks for confirmation first — see `cancel_confirm`.
            KeyCode::Delete | KeyCode::F(8) => {
                if let Some(event) = self.cancel_confirm() {
                    events.push(event);
                }
            }

            // Escape: if something is selected, treat it as "cancel the
            // selected operation" rather than "close the panel". The
            // matching captures_escape() impl keeps the app's default
            // close-panel-on-Esc from firing in that case.
            KeyCode::Esc => {
                if let Some(event) = self.cancel_confirm() {
                    events.push(event);
                }
            }

            _ => {}
        }

        events
    }

    fn captures_escape(&self) -> bool {
        // Swallow Escape only when there's a selected operation to cancel.
        // With no selection, Escape falls through to the app and closes
        // the panel as usual.
        self.selected_operation_id().is_some()
    }

    fn handle_mouse(&mut self, event: MouseEvent, _panel_area: Rect) -> Vec<PanelEvent> {
        let col = event.column;
        let row = event.row;

        match event.kind {
            MouseEventKind::ScrollUp => {
                self.select_prev();
            }
            MouseEventKind::ScrollDown => {
                // Need total count, handled by app
            }
            MouseEventKind::Down(MouseButton::Left) => {
                // Check which card was clicked
                for (idx, card_area) in &self.card_areas {
                    if col >= card_area.x
                        && col < card_area.x + card_area.width
                        && row >= card_area.y
                        && row < card_area.y + card_area.height
                    {
                        self.cursor.selected = *idx;
                        // The card's top border row carries " [X] Label …"
                        // where [X] is the type icon button. Clicking it
                        // opens the per-operation action menu, mirroring
                        // the panel header `[≡]` behaviour. Bracketed
                        // icon takes ~5 cols (border + space + "[X] ").
                        const ICON_HIT_WIDTH: u16 = 6;
                        let in_icon_zone =
                            row == card_area.y && col < card_area.x.saturating_add(ICON_HIT_WIDTH);
                        if in_icon_zone {
                            if let Some(op) = self.operations.get(*idx) {
                                return vec![PanelEvent::OpenOperationActionMenu {
                                    op_id: op.id,
                                    anchor_x: col,
                                    anchor_y: row,
                                }];
                            }
                        }
                        return self.show_output(*idx).into_iter().collect();
                    }
                }
            }
            _ => {}
        }

        vec![]
    }

    fn handle_scroll(&mut self, delta: i32, _panel_area: Rect) -> Vec<PanelEvent> {
        self.scroll_by(delta);
        vec![PanelEvent::NeedsRedraw]
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        let _ = cmd;
        CommandResult::None
    }

    fn to_state(&self, _project_dir: &Path) -> Option<PanelState> {
        // Operations panel is transient, don't persist to the layout
        None
    }
}

impl OperationsPanel {
    /// Render empty state (no operations)
    fn render_empty(&self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        use ratatui::{style::Style, text::Line, widgets::Paragraph};

        let t = termide_i18n::t();
        let text = Paragraph::new(Line::from(t.no_active_operations()))
            .style(Style::default().fg(ctx.theme.disabled))
            .alignment(ratatui::layout::Alignment::Center);
        text.render(area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    use termide_core::{ConfirmAction, KeyChord, Panel, PanelEvent};
    use termide_state::OperationProgress;

    fn key(code: KeyCode) -> KeyChord {
        KeyChord::identity(KeyEvent {
            code,
            modifiers: KeyModifiers::NONE,
            kind: KeyEventKind::Press,
            state: KeyEventState::NONE,
        })
    }

    fn panel_with_one_op(id: u64) -> OperationsPanel {
        let mut panel = OperationsPanel::new();
        panel.operations.push(OperationSnapshot {
            id: OperationId(id),
            op_type: OperationType::CopyDownload,
            source: "remote".into(),
            dest: "local".into(),
            progress: OperationProgress::default(),
            is_paused: false,
            is_scanning: false,
            started_at: Instant::now(),
            speed: 0.0,
            project: None,
            ended: None,
        });
        panel.cursor.selected = 0;
        panel
    }

    fn click(column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// A click on the card or Enter shows a background command's output;
    /// the icon keeps its menu, and a card with no output does neither.
    #[test]
    fn a_background_command_shows_its_output() {
        let area = Rect::new(0, 0, 40, 3);
        let mut panel = panel_with_one_op(4);
        panel.operations[0].op_type = OperationType::CommandBackground;
        panel.card_areas = vec![(0, area)];
        for events in [
            panel.handle_mouse(click(20, 1), area),
            panel.handle_key(key(KeyCode::Enter)),
        ] {
            assert!(
                matches!(
                    events[..],
                    [PanelEvent::ShowOperationOutput(OperationId(4))]
                ),
                "{events:?}"
            );
        }
        assert!(matches!(
            panel.handle_mouse(click(2, 0), area)[..],
            [PanelEvent::OpenOperationActionMenu { .. }]
        ));

        panel.operations[0].op_type = OperationType::CommandReport;
        assert!(panel.handle_mouse(click(20, 1), area).is_empty());
        assert!(panel.handle_key(key(KeyCode::Enter)).is_empty());
    }

    #[test]
    fn a_command_that_ended_is_dismissed_without_asking() {
        let mut panel = panel_with_one_op(4);
        panel.operations[0].op_type = OperationType::CommandBackground;
        panel.operations[0].ended = Some(CommandEnd {
            exit_code: 1,
            ran: std::time::Duration::from_secs(2),
        });
        assert!(matches!(
            panel.handle_key(key(KeyCode::Delete))[..],
            [PanelEvent::DismissOperation(OperationId(4))]
        ));
    }

    /// The panel asks the column for exactly its cards plus the two border
    /// rows, and for the one-line notice when it has nothing to show.
    #[test]
    fn height_follows_the_cards() {
        let empty = OperationsPanel::new();
        assert_eq!(empty.height_mode(), HeightMode::FitContent(3));

        let mut panel = panel_with_one_op(1);
        let one_card = panel.operations[0].card_height();
        assert_eq!(panel.height_mode(), HeightMode::FitContent(one_card + 2));

        let second = panel.operations[0].clone();
        panel.operations.push(OperationSnapshot {
            id: OperationId(2),
            ..second
        });
        assert_eq!(
            panel.height_mode(),
            HeightMode::FitContent(2 * one_card + 2)
        );
    }

    /// A command started in another project names it on its card, one line
    /// taller; a file operation shows its paths and never does.
    #[test]
    fn a_command_of_another_project_names_it() {
        let here = Path::new("/work/here");
        let command = |project: &str| {
            ActiveOperation::new(
                OperationId(1),
                OperationType::CommandReport,
                "build".into(),
                String::new(),
                0,
                0,
                project.into(),
            )
        };

        let local = OperationSnapshot::from_active(&command("/work/here"), here);
        assert_eq!(local.project, None);
        let other = OperationSnapshot::from_active(&command("/work/there"), here);
        assert_eq!(other.project.as_deref(), Some("/work/there"));
        assert_eq!(other.card_height(), local.card_height() + 1);

        let copy = ActiveOperation::new(
            OperationId(2),
            OperationType::Copy,
            "a".into(),
            "b".into(),
            1,
            1,
            "/work/there".into(),
        );
        assert_eq!(OperationSnapshot::from_active(&copy, here).project, None);
    }

    /// Cancelling is always gated behind a confirmation modal: the key must
    /// emit `ShowConfirm(CancelOperation)`, the only way to cancel.
    fn assert_requests_confirmation(code: KeyCode, id: u64) {
        let mut panel = panel_with_one_op(id);
        let events = panel.handle_key(key(code));

        assert!(
            events.iter().any(|e| matches!(
                e,
                PanelEvent::ShowConfirm {
                    on_confirm: ConfirmAction::CancelOperation(op),
                    ..
                } if op.0 == id
            )),
            "{code:?} should emit ShowConfirm(CancelOperation), got {events:?}"
        );
    }

    /// The wheel scrolls a list taller than the panel a card at a time,
    /// stops at either end, and keeps the selection among the cards shown.
    #[test]
    fn the_wheel_scrolls_the_cards() {
        let mut panel = panel_with_one_op(1);
        let card = panel.operations[0].card_height();
        for id in 2..=5 {
            let next = panel.operations[0].clone();
            panel.operations.push(OperationSnapshot {
                id: OperationId(id),
                ..next
            });
        }
        // Two cards fit.
        panel.last_area = Rect::new(0, 0, 40, 2 * card);
        panel.handle_scroll(1, panel.last_area);
        assert_eq!((panel.cursor.offset, panel.cursor.selected), (1, 1));
        panel.handle_scroll(10, panel.last_area);
        assert_eq!((panel.cursor.offset, panel.cursor.selected), (3, 3));
        panel.handle_scroll(-1, panel.last_area);
        assert_eq!((panel.cursor.offset, panel.cursor.selected), (2, 3));
        panel.handle_scroll(-10, panel.last_area);
        assert_eq!((panel.cursor.offset, panel.cursor.selected), (0, 1));
    }

    /// The selection stays on its operation when one above it finishes or a
    /// new one appears above it; when it finishes itself, the next one in
    /// its place is selected.
    #[test]
    fn the_selection_follows_its_operation_as_others_come_and_go() {
        let here = Path::new("/work");
        let op = |id| {
            ActiveOperation::new(
                OperationId(id),
                OperationType::Copy,
                "a".into(),
                "b".into(),
                1,
                1,
                here.into(),
            )
        };
        let (one, two, three, four) = (op(1), op(2), op(3), op(4));
        let mut panel = OperationsPanel::new();
        panel.update_operations(&[&one, &two, &three], here);
        panel.set_selected(1);

        panel.update_operations(&[&two, &three], here);
        assert_eq!(panel.selected_operation_id(), Some(OperationId(2)));

        panel.update_operations(&[&four, &two, &three], here);
        assert_eq!(panel.selected_operation_id(), Some(OperationId(2)));

        panel.update_operations(&[&four, &three], here);
        assert_eq!(panel.selected_operation_id(), Some(OperationId(3)));
    }

    #[test]
    fn esc_requests_confirmation() {
        assert_requests_confirmation(KeyCode::Esc, 7);
    }

    #[test]
    fn delete_requests_confirmation() {
        assert_requests_confirmation(KeyCode::Delete, 9);
    }

    #[test]
    fn f8_requests_confirmation() {
        assert_requests_confirmation(KeyCode::F(8), 11);
    }

    /// `Backspace` goes back in other panels, so it cancels nothing here.
    #[test]
    fn backspace_cancels_nothing() {
        let mut panel = panel_with_one_op(1);
        assert!(panel.selected_operation_id().is_some());
        let events = panel.handle_key(termide_core::KeyChord::identity(
            crossterm::event::KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
        ));
        assert!(events.is_empty(), "{events:?}");
    }
}
