//! Diagnostics panel for termide.
//!
//! Displays a list of all LSP diagnostics (errors, warnings, hints, info)
//! with navigation and filtering capabilities.

use std::collections::HashMap;
use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use lsp_types::{Diagnostic, DiagnosticSeverity};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
};
use termide_config::{is_go_end, is_go_home, is_move_down, is_move_up};
use unicode_width::UnicodeWidthStr;

use termide_buffer::columns;
use termide_core::{
    CommandResult, Panel, PanelCommand, PanelEvent, RenderContext, ThemeColors, WidthPreference,
};
use termide_theme::Theme;
use termide_ui::path_utils::truncate_right;
use termide_ui::{ListCursor, ScrollBar, ScrollMetrics};

/// Entry representing a single diagnostic item.
#[derive(Clone)]
pub struct DiagnosticEntry {
    /// File path
    pub file_path: PathBuf,
    /// Line number (0-indexed)
    pub line: u32,
    /// Column number (0-indexed) in UTF-16 code units, as the language
    /// server counts it; what a jump to the diagnostic sends.
    pub column: u32,
    /// Column number (0-indexed) as the editor counts it, in grapheme
    /// clusters; the UTF-16 column when the line's text was not at hand.
    pub display_column: u32,
    /// Diagnostic severity
    pub severity: DiagnosticSeverity,
    /// Diagnostic message
    pub message: String,
    /// Source (e.g., "rustc", "clippy")
    pub source: Option<String>,
    /// Error code (if available)
    pub code: Option<String>,
}

impl DiagnosticEntry {
    /// Create from LSP Diagnostic; `line_text` is the text of the line it
    /// starts on, if known, to show its column as the editor does.
    pub fn from_diagnostic(file_path: PathBuf, diag: &Diagnostic, line_text: Option<&str>) -> Self {
        let code = diag.code.as_ref().map(|c| match c {
            lsp_types::NumberOrString::Number(n) => n.to_string(),
            lsp_types::NumberOrString::String(s) => s.clone(),
        });

        Self {
            file_path,
            line: diag.range.start.line,
            column: diag.range.start.character,
            display_column: line_text.map_or(diag.range.start.character, |text| {
                grapheme_column(text, diag.range.start.character)
            }),
            severity: diag.severity.unwrap_or(DiagnosticSeverity::ERROR),
            message: diag.message.lines().next().unwrap_or("").to_string(),
            source: diag.source.clone(),
            code,
        }
    }

    /// Get severity icon.
    pub fn severity_icon(&self) -> char {
        match self.severity {
            DiagnosticSeverity::ERROR => '●',
            DiagnosticSeverity::WARNING => '▲',
            DiagnosticSeverity::INFORMATION => 'ℹ',
            DiagnosticSeverity::HINT => '○',
            _ => '○',
        }
    }
}

/// The grapheme column of UTF-16 offset `utf16` in `text`, the editor's
/// column of a language server's position.
fn grapheme_column(text: &str, utf16: u32) -> u32 {
    let text = columns::trim_line_ending(text);
    let char_idx = columns::utf16_to_char(text, utf16 as usize);
    u32::try_from(columns::char_to_grapheme(text, char_idx)).unwrap_or(utf16)
}

/// Severity filter options.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SeverityFilter {
    /// Show all diagnostics
    All,
    /// Show only errors
    Errors,
    /// Show errors and warnings
    ErrorsAndWarnings,
}

impl SeverityFilter {
    /// Check if severity matches filter.
    pub fn matches(&self, severity: DiagnosticSeverity) -> bool {
        match self {
            SeverityFilter::All => true,
            SeverityFilter::Errors => severity == DiagnosticSeverity::ERROR,
            SeverityFilter::ErrorsAndWarnings => {
                severity == DiagnosticSeverity::ERROR || severity == DiagnosticSeverity::WARNING
            }
        }
    }

    /// Get display text.
    pub fn display(&self) -> &'static str {
        let t = termide_i18n::t();
        match self {
            SeverityFilter::All => t.diagnostics_filter_all(),
            SeverityFilter::Errors => t.diagnostics_filter_errors(),
            SeverityFilter::ErrorsAndWarnings => t.diagnostics_filter_ew(),
        }
    }

    /// Cycle to next filter.
    pub fn next(&self) -> Self {
        match self {
            SeverityFilter::All => SeverityFilter::Errors,
            SeverityFilter::Errors => SeverityFilter::ErrorsAndWarnings,
            SeverityFilter::ErrorsAndWarnings => SeverityFilter::All,
        }
    }
}

/// Diagnostics panel showing all LSP diagnostics.
pub struct DiagnosticsPanel {
    /// Scrollbar drawn by the last render, for mouse thumb dragging.
    scrollbars: termide_core::ScrollBars,
    /// All diagnostics organized by file
    diagnostics_by_file: HashMap<PathBuf, Vec<DiagnosticEntry>>,
    /// Flattened list of all diagnostics (for display)
    all_diagnostics: Vec<DiagnosticEntry>,
    /// Selected item and top visible item.
    cursor: ListCursor,
    /// Current severity filter
    filter: SeverityFilter,
    /// Cached theme
    cached_theme: Theme,
    /// Last area height (for scroll calculations)
    last_height: usize,
    /// Cached vim_mode setting for keyboard handling
    vim_mode: bool,
    /// Cached filtered diagnostics (indices into all_diagnostics)
    cached_filtered_indices: Vec<usize>,
    /// Whether filtered cache is valid
    filter_cache_valid: bool,
    /// Cached error count
    cached_error_count: usize,
    /// Cached warning count
    cached_warning_count: usize,
    /// Whether counts cache is valid
    counts_cache_valid: bool,
}

impl DiagnosticsPanel {
    /// Create a new diagnostics panel.
    pub fn new(theme: &Theme) -> Self {
        Self {
            diagnostics_by_file: HashMap::new(),
            all_diagnostics: Vec::new(),
            cursor: ListCursor::default(),
            scrollbars: termide_core::ScrollBars::default(),
            filter: SeverityFilter::All,
            cached_theme: *theme,
            last_height: 10,
            vim_mode: false,
            cached_filtered_indices: Vec::new(),
            filter_cache_valid: false,
            cached_error_count: 0,
            cached_warning_count: 0,
            counts_cache_valid: false,
        }
    }

    /// Update diagnostics for a specific file. `line_text` gives the text of
    /// a line of it, where known, for showing columns as the editor does.
    pub fn update_diagnostics(
        &mut self,
        file_path: PathBuf,
        diagnostics: &[Diagnostic],
        line_text: impl Fn(u32) -> Option<String>,
    ) {
        let entries: Vec<DiagnosticEntry> = diagnostics
            .iter()
            .map(|d| {
                let text = line_text(d.range.start.line);
                DiagnosticEntry::from_diagnostic(file_path.clone(), d, text.as_deref())
            })
            .collect();

        if entries.is_empty() {
            self.diagnostics_by_file.remove(&file_path);
        } else {
            self.diagnostics_by_file.insert(file_path, entries);
        }

        self.rebuild_list();
    }

    /// Rebuild flattened list from diagnostics by file.
    fn rebuild_list(&mut self) {
        self.all_diagnostics.clear();

        // Sort files by path for consistent ordering
        let mut files: Vec<_> = self.diagnostics_by_file.keys().collect();
        files.sort();

        for file in files {
            if let Some(entries) = self.diagnostics_by_file.get(file) {
                // Sort by line number within file
                let mut sorted: Vec<_> = entries.clone();
                sorted.sort_by_key(|e| (e.line, e.column));
                self.all_diagnostics.extend(sorted);
            }
        }

        // Invalidate caches
        self.filter_cache_valid = false;
        self.counts_cache_valid = false;

        // Clamp selection to the rows the filter shows, which it counts.
        let count = self.filtered_count();
        if self.cursor.selected >= count {
            self.cursor.selected = count.saturating_sub(1);
        }
    }

    /// Ensure filtered diagnostics cache is valid.
    fn ensure_filtered_cache(&mut self) {
        if !self.filter_cache_valid {
            self.cached_filtered_indices = self
                .all_diagnostics
                .iter()
                .enumerate()
                .filter(|(_, e)| self.filter.matches(e.severity))
                .map(|(idx, _)| idx)
                .collect();
            self.filter_cache_valid = true;
        }
    }

    /// Get filtered diagnostics count (uses cache).
    fn filtered_count(&mut self) -> usize {
        self.ensure_filtered_cache();
        self.cached_filtered_indices.len()
    }

    /// Get filtered diagnostic at display index.
    fn filtered_entry(&mut self, display_idx: usize) -> Option<(usize, &DiagnosticEntry)> {
        self.ensure_filtered_cache();
        self.cached_filtered_indices
            .get(display_idx)
            .map(|&orig_idx| (orig_idx, &self.all_diagnostics[orig_idx]))
    }

    /// Get filtered diagnostics indices for the visible range.
    /// Returns Vec of (display_idx, orig_idx) for the visible range.
    fn get_visible_filtered_indices(&mut self, skip: usize, take: usize) -> Vec<(usize, usize)> {
        self.ensure_filtered_cache();
        self.cached_filtered_indices
            .iter()
            .skip(skip)
            .take(take)
            .copied()
            .enumerate()
            .collect()
    }

    /// Get currently selected diagnostic entry.
    pub fn selected_entry(&mut self) -> Option<&DiagnosticEntry> {
        self.filtered_entry(self.cursor.selected).map(|(_, e)| e)
    }

    /// Move selection up.
    fn select_prev(&mut self) {
        self.cursor.prev();
        self.ensure_visible();
    }

    /// Move selection down.
    fn select_next(&mut self) {
        let count = self.filtered_count();
        self.cursor.next(count);
        self.ensure_visible();
    }

    /// Mouse wheel: scroll the list by `rows` and pull the selection along.
    fn wheel(&mut self, rows: isize) {
        let height = self.last_height.saturating_sub(3); // Header + border
        let count = self.filtered_count();
        self.cursor.wheel(rows, count, height);
    }

    /// Ensure selected item is visible.
    fn ensure_visible(&mut self) {
        let content_height = self.last_height.saturating_sub(3); // Header + border
        self.cursor.ensure_visible(content_height);
    }

    /// Ensure counts cache is valid.
    fn ensure_counts_cache(&mut self) {
        if !self.counts_cache_valid {
            self.cached_error_count = 0;
            self.cached_warning_count = 0;
            for entry in &self.all_diagnostics {
                match entry.severity {
                    DiagnosticSeverity::ERROR => self.cached_error_count += 1,
                    DiagnosticSeverity::WARNING => self.cached_warning_count += 1,
                    _ => {}
                }
            }
            self.counts_cache_valid = true;
        }
    }

    /// Get error count (reads cached value, call ensure_counts_cache first).
    pub fn error_count(&self) -> usize {
        self.cached_error_count
    }

    /// Get warning count (reads cached value, call ensure_counts_cache first).
    pub fn warning_count(&self) -> usize {
        self.cached_warning_count
    }

    /// Get total count.
    pub fn total_count(&self) -> usize {
        self.all_diagnostics.len()
    }
}

impl Panel for DiagnosticsPanel {
    fn name(&self) -> &'static str {
        "diagnostics"
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        match cmd {
            // The global copy key: the selected diagnostic as `file:line:col: message`.
            PanelCommand::Copy => {
                if let Some(entry) = self.selected_entry() {
                    let text = format!(
                        "{}:{}:{}: {}",
                        entry.file_path.display(),
                        entry.line + 1,
                        entry.display_column + 1,
                        entry.message
                    );
                    let _ = termide_clipboard::copy(&text);
                }
                CommandResult::Handled(true)
            }
            PanelCommand::GetScrollBars => CommandResult::ScrollBars(self.scrollbars),
            PanelCommand::SetScrollOffset { offset, .. } => {
                // A thumb drag moves the window, so pull the selection into
                // it, as the wheel does, to keep the two consistent.
                let visible = self.scrollbars.vertical.map_or(1, |bar| bar.visible);
                let count = self.filtered_count();
                self.cursor.set_offset(offset, count, visible);
                CommandResult::NeedsRedraw(true)
            }
            _ => CommandResult::None,
        }
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferNarrow
    }

    fn title(&self) -> String {
        let t = termide_i18n::t();
        let errors = self.error_count();
        let warnings = self.warning_count();
        if errors > 0 || warnings > 0 {
            t.diagnostics_title_fmt(errors, warnings)
        } else {
            t.diagnostics_title().to_string()
        }
    }

    fn prepare_render(&mut self, theme: &Theme, config: &std::sync::Arc<termide_config::Config>) {
        self.cached_theme = *theme;
        self.vim_mode = config.general.vim_mode;
        // Ensure caches are populated (for title() which uses &self)
        self.ensure_counts_cache();
        self.ensure_filtered_cache();
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        self.last_height = area.height as usize;
        // Clone theme to avoid borrow conflicts with mutable cache methods
        let theme = self.cached_theme;

        // Clear area
        let bg_style = Style::default().bg(theme.bg).fg(theme.fg);
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                buf[(x, y)].set_style(bg_style);
                buf[(x, y)].set_char(' ');
            }
        }

        // Render header with filter info
        let filtered_len = self.filtered_count();
        if area.height > 1 {
            let t = termide_i18n::t();
            let header_y = area.top();
            let header_text = format!(
                " {}",
                t.diagnostics_filter_fmt(self.filter.display(), filtered_len)
            );
            let header_style = Style::default().bg(theme.accented_bg).fg(theme.fg);

            for x in area.left()..area.right() {
                buf[(x, header_y)].set_style(header_style);
                buf[(x, header_y)].set_char(' ');
            }

            for (i, ch) in header_text.chars().enumerate() {
                let x = area.left() + i as u16;
                if x < area.right() {
                    buf[(x, header_y)].set_char(ch);
                }
            }
        }

        // Content area
        let content_top = area.top() + 1;
        let content_height = (area.height.saturating_sub(2)) as usize;

        if filtered_len == 0 {
            // Show "No diagnostics" message
            let t = termide_i18n::t();
            let msg = t.diagnostics_no_items();
            let msg_y = content_top + content_height as u16 / 2;
            let msg_x = area.left() + (area.width.saturating_sub(msg.width() as u16)) / 2;

            let dim_style = Style::default().fg(theme.accented_fg);
            for (i, ch) in msg.chars().enumerate() {
                let x = msg_x + i as u16;
                if x < area.right() {
                    buf[(x, msg_y)].set_char(ch);
                    buf[(x, msg_y)].set_style(dim_style);
                }
            }
        } else {
            // Render diagnostic entries using cached indices
            let visible_indices =
                self.get_visible_filtered_indices(self.cursor.offset, content_height);
            let selected_index = self.cursor.selected;

            for (display_idx, orig_idx) in visible_indices {
                let entry = &self.all_diagnostics[orig_idx];
                let y = content_top + display_idx as u16;
                // Selection cursor hidden when the panel isn't focused. The
                // selection counts the filtered rows, as `display_idx` does
                // from the top of the view.
                let is_selected =
                    ctx.is_focused && self.cursor.offset + display_idx == selected_index;

                // Determine style
                let (line_style, icon_style) = if is_selected {
                    (
                        Style::default().bg(theme.selected_bg).fg(theme.selected_fg),
                        Style::default()
                            .bg(theme.selected_bg)
                            .fg(match entry.severity {
                                DiagnosticSeverity::ERROR => theme.error,
                                DiagnosticSeverity::WARNING => theme.warning,
                                _ => theme.accented_fg,
                            }),
                    )
                } else {
                    (
                        bg_style,
                        Style::default().bg(theme.bg).fg(match entry.severity {
                            DiagnosticSeverity::ERROR => theme.error,
                            DiagnosticSeverity::WARNING => theme.warning,
                            _ => theme.accented_fg,
                        }),
                    )
                };

                // Clear line
                for x in area.left()..area.right() {
                    buf[(x, y)].set_style(line_style);
                    buf[(x, y)].set_char(' ');
                }

                // Render icon
                let x = area.left() + 1;
                if x < area.right() {
                    buf[(x, y)].set_char(entry.severity_icon());
                    buf[(x, y)].set_style(icon_style);
                }

                // Render file:line:col
                let file_name = entry
                    .file_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("?");
                let location = format!(
                    " {}:{}:{}",
                    file_name,
                    entry.line + 1,
                    entry.display_column + 1
                );

                let loc_style = line_style.add_modifier(Modifier::BOLD);
                for (i, ch) in location.chars().enumerate() {
                    let x = area.left() + 3 + i as u16;
                    if x < area.right() {
                        buf[(x, y)].set_char(ch);
                        buf[(x, y)].set_style(loc_style);
                    }
                }

                // Render message (truncated)
                let msg_start = area.left() + 3 + location.width() as u16 + 1;
                let msg_max_width = area.right().saturating_sub(msg_start + 1) as usize;

                if msg_max_width > 3 {
                    let msg = truncate_right(&entry.message, msg_max_width);

                    for (i, ch) in msg.chars().enumerate() {
                        let x = msg_start + i as u16;
                        if x < area.right() {
                            buf[(x, y)].set_char(ch);
                            buf[(x, y)].set_style(line_style);
                        }
                    }
                }
            }
        }

        // Render scrollbar
        self.scrollbars.vertical = None;
        if filtered_len > content_height && area.width > 2 {
            let scrollbar_x = area.right() - 1;
            let theme_colors = ThemeColors::from(&theme);
            self.scrollbars.vertical = ScrollBar::render_tracked(
                buf,
                scrollbar_x,
                content_top,
                content_height as u16,
                ScrollMetrics::new(self.cursor.offset, content_height, filtered_len),
                &theme_colors,
                ctx.is_focused,
            );
        }
    }

    fn handle_key(&mut self, chord: termide_core::KeyChord) -> Vec<PanelEvent> {
        // No text input here: every key is a shortcut, matched on the
        // layout-normalized form so it works on a Cyrillic layout too.
        let key = chord.canonical;
        // Ctrl+C reaches here only when the global copy key is bound to
        // something else; the copy itself comes as `PanelCommand::Copy`.
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return vec![];
        }

        // Vim-aware navigation (j/k/g/G when vim_mode is enabled)
        if is_move_up(&key, self.vim_mode) {
            self.select_prev();
            return vec![];
        }
        if is_move_down(&key, self.vim_mode) {
            self.select_next();
            return vec![];
        }
        if is_go_home(&key, self.vim_mode) {
            self.cursor.reset();
            return vec![];
        }
        if is_go_end(&key, self.vim_mode) {
            let count = self.filtered_count();
            self.cursor.selected = count.saturating_sub(1);
            self.ensure_visible();
            return vec![];
        }

        match key.code {
            KeyCode::PageUp => {
                let page_size = self.last_height.saturating_sub(3);
                for _ in 0..page_size {
                    self.select_prev();
                }
            }
            KeyCode::PageDown => {
                let page_size = self.last_height.saturating_sub(3);
                for _ in 0..page_size {
                    self.select_next();
                }
            }
            KeyCode::Enter => {
                if let Some(entry) = self.selected_entry() {
                    // Diagnostic columns are a language server's: UTF-16 units.
                    return vec![PanelEvent::OpenFileAtLsp {
                        path: entry.file_path.clone(),
                        line: entry.line as usize,
                        character: entry.column as usize,
                    }];
                }
            }
            KeyCode::Char('f') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                // Toggle filter
                self.filter = self.filter.next();
                self.cursor.reset();
                // Invalidate filter cache since filter changed
                self.filter_cache_valid = false;
            }
            _ => {}
        }
        vec![]
    }

    fn handle_mouse(&mut self, mouse: MouseEvent, area: Rect) -> Vec<PanelEvent> {
        let content_top = area.top() + 1;

        match mouse.kind {
            MouseEventKind::ScrollUp => self.wheel(-3),
            MouseEventKind::ScrollDown => self.wheel(3),
            MouseEventKind::Down(MouseButton::Left)
                if mouse.row >= content_top && mouse.row < area.bottom() =>
            {
                let click_offset = (mouse.row - content_top) as usize;
                let count = self.filtered_count();
                let new_idx = self.cursor.offset + click_offset;
                if new_idx < count {
                    self.cursor.selected = new_idx;
                }
            }
            _ => {}
        }
        vec![]
    }

    fn handle_scroll(&mut self, delta: i32, _area: Rect) -> Vec<PanelEvent> {
        self.wheel(delta as isize * 3); // 3 lines per scroll unit
        vec![]
    }

    fn to_state(&self, _project_dir: &std::path::Path) -> Option<termide_core::PanelState> {
        Some(termide_core::PanelState::Diagnostics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::{Position, Range};
    use termide_core::{KeyChord, PanelConfig, ThemeColors};

    fn diagnostic(line: u32, severity: DiagnosticSeverity, message: &str) -> Diagnostic {
        Diagnostic {
            range: Range::new(Position::new(line, 0), Position::new(line, 1)),
            severity: Some(severity),
            message: message.into(),
            ..Default::default()
        }
    }

    /// The rows drawn with the selection's background.
    fn highlighted(panel: &mut DiagnosticsPanel) -> Vec<String> {
        let area = Rect::new(0, 0, 60, 10);
        let mut buf = Buffer::empty(area);
        let colors = ThemeColors::default();
        let config = PanelConfig {
            tab_size: 4,
            word_wrap: false,
            show_line_numbers: false,
            show_hidden_files: false,
        };
        let ctx = RenderContext {
            theme: &colors,
            config: &config,
            is_focused: true,
            panel_index: 0,
            terminal_width: 60,
            terminal_height: 10,
            border_right_x: None,
            border_left_x: None,
            border_bottom_y: None,
        };
        panel.render(area, &mut buf, &ctx);
        let selected = panel.cached_theme.selected_bg;
        (1..area.height)
            .filter(|&y| buf[(1, y)].bg == selected)
            .map(|y| (0..area.width).map(|x| buf[(x, y)].symbol()).collect())
            .collect()
    }

    /// With a severity filter the highlighted row is the one Enter opens,
    /// and an update keeps the selection within the filtered rows.
    #[test]
    fn the_highlight_follows_the_filtered_selection() {
        let mut panel = DiagnosticsPanel::new(&Theme::default());
        panel.update_diagnostics(
            PathBuf::from("/p/a.rs"),
            &[
                diagnostic(1, DiagnosticSeverity::WARNING, "first warning"),
                diagnostic(2, DiagnosticSeverity::ERROR, "first error"),
                diagnostic(3, DiagnosticSeverity::WARNING, "second warning"),
                diagnostic(4, DiagnosticSeverity::ERROR, "second error"),
            ],
            |_| None,
        );
        // All → Errors.
        panel.handle_key(KeyChord::identity(crossterm::event::KeyEvent::new(
            KeyCode::Char('f'),
            KeyModifiers::CONTROL,
        )));
        assert!(panel.filter == SeverityFilter::Errors);
        panel.handle_key(KeyChord::identity(crossterm::event::KeyEvent::new(
            KeyCode::Down,
            KeyModifiers::NONE,
        )));
        assert_eq!(panel.selected_entry().unwrap().message, "second error");
        let rows = highlighted(&mut panel);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(rows[0].contains("second error"), "{rows:?}");

        // One error is left: the selection is clamped to it.
        panel.update_diagnostics(
            PathBuf::from("/p/a.rs"),
            &[
                diagnostic(1, DiagnosticSeverity::WARNING, "first warning"),
                diagnostic(2, DiagnosticSeverity::ERROR, "first error"),
                diagnostic(3, DiagnosticSeverity::WARNING, "second warning"),
            ],
            |_| None,
        );
        assert_eq!(panel.selected_entry().unwrap().message, "first error");
        assert!(highlighted(&mut panel)[0].contains("first error"));
    }

    /// After an emoji and a combining accent the column shown is the
    /// editor's, while Enter still sends the server's UTF-16 column; with no
    /// text for the line the server's column shows as it is.
    #[test]
    fn the_column_shown_is_the_editors_after_an_emoji() {
        // `😀` takes 2 UTF-16 units, `e` + U+0301 two more: one column each.
        let text = "let 😀 = \"e\u{301}\"; x\n";
        let at = |character| Diagnostic {
            range: Range::new(Position::new(2, character), Position::new(2, character + 1)),
            severity: Some(DiagnosticSeverity::ERROR),
            message: "boom".into(),
            ..Default::default()
        };
        // `x`: 15 UTF-16 units in, the editor's column 13 (0-indexed).
        let mut panel = DiagnosticsPanel::new(&Theme::default());
        panel.update_diagnostics(PathBuf::from("/p/a.rs"), &[at(15)], |line| {
            (line == 2).then(|| text.to_string())
        });
        let entry = panel.selected_entry().unwrap();
        assert_eq!((entry.column, entry.display_column), (15, 13));
        let rows = highlighted(&mut panel);
        assert!(rows[0].contains(" a.rs:3:14 "), "{rows:?}");
        let events = panel.handle_key(KeyChord::identity(crossterm::event::KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE,
        )));
        assert!(
            matches!(
                events.as_slice(),
                [PanelEvent::OpenFileAtLsp {
                    line: 2,
                    character: 15,
                    ..
                }]
            ),
            "{events:?}"
        );

        panel.update_diagnostics(PathBuf::from("/p/a.rs"), &[at(15)], |_| None);
        assert!(highlighted(&mut panel)[0].contains(" a.rs:3:16 "));
    }
}
