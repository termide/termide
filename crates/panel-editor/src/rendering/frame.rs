//! What every row of one frame of the editor is drawn with.
//!
//! Built once per frame in [`super::render_editor_content`] and handed by
//! reference down the row renderers. It holds only borrows and `Copy` values,
//! so building and passing it allocates nothing on the hot render path.

use std::collections::HashMap;

use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
};

use termide_buffer::Cursor;
use termide_git::GitDiffCache;
use termide_theme::Theme;

use crate::git::DiagnosticInfo;

/// The styles of one frame, derived from the theme and the focus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStyles {
    pub text: Style,
    /// The cursor line's style; plain text when the panel is unfocused.
    pub cursor_line: Style,
    pub line_number: Style,
    pub search_match: Style,
    pub current_match: Style,
    pub selection: Style,
}

/// The state shared by every row of one frame.
#[derive(Clone, Copy)]
pub struct Frame<'a> {
    pub area: Rect,
    pub theme: &'a Theme,
    pub cursor: &'a Cursor,
    pub git_diff_cache: &'a Option<GitDiffCache>,
    pub show_git_diff: bool,
    /// The diagnostics of the buffer, grouped by line once per frame.
    pub diagnostics_by_line: &'a HashMap<usize, Vec<DiagnosticInfo>>,
    pub syntax_highlighting_enabled: bool,
    pub is_focused: bool,
    /// Cells of the gutter: line number digits, marker and separator.
    pub line_number_width: u16,
    pub content_width: usize,
    pub content_height: usize,
    /// The display column the rows are drawn from; 0 in word-wrap mode.
    pub left_column: usize,
    pub styles: FrameStyles,
}

impl Frame<'_> {
    /// The style of the number of line `line_idx`: its git status, and on the
    /// cursor line of a focused panel bold, in the accent when git has no
    /// color for it.
    pub fn line_number_style(&self, line_idx: usize) -> Style {
        let (fg, bg) = crate::git::get_line_number_git_style(
            line_idx,
            self.git_diff_cache,
            self.show_git_diff,
            self.theme,
        );
        let mut style = Style::default().fg(fg);
        if let Some(bg) = bg {
            style = style.bg(bg);
        }
        if self.is_focused && line_idx == self.cursor.line {
            style = style.add_modifier(Modifier::BOLD);
            if bg.is_none() && fg == self.theme.disabled {
                style = style.fg(self.theme.accented_fg);
            }
        }
        style
    }
}

/// One buffer line drawn on one screen row.
#[derive(Clone, Copy)]
pub struct LineRow<'t> {
    /// The screen row, from the top of the content area.
    pub row: usize,
    /// The buffer line.
    pub line_idx: usize,
    /// The line's text, without its line break.
    pub text: &'t str,
    pub is_cursor_line: bool,
}

/// One screen row of a diagnostic drawn under its line.
#[derive(Clone, Copy)]
pub struct DiagnosticRow<'d> {
    /// Where the underline starts, in display columns.
    pub start_col: usize,
    pub underline_len: usize,
    pub severity: lsp_types::DiagnosticSeverity,
    /// The diagnostic's code (e.g. `E0425`).
    pub code: Option<&'d str>,
    pub message: &'d str,
    /// Which of the diagnostic's rows this is: 0 holds the underline.
    pub row_index: usize,
}

/// Run `f` with a frame of `area` and `theme` and nothing else to draw: no
/// diff, diagnostics or highlighting.
#[cfg(test)]
pub(crate) fn with_test_frame<R>(
    area: Rect,
    line_number_width: u16,
    content_width: usize,
    theme: &Theme,
    f: impl FnOnce(&Frame<'_>) -> R,
) -> R {
    let cursor = Cursor::default();
    let git_diff_cache = None;
    let diagnostics_by_line = HashMap::new();
    let text = Style::default().fg(theme.fg);
    f(&Frame {
        area,
        theme,
        cursor: &cursor,
        git_diff_cache: &git_diff_cache,
        show_git_diff: false,
        diagnostics_by_line: &diagnostics_by_line,
        syntax_highlighting_enabled: false,
        is_focused: true,
        line_number_width,
        content_width,
        content_height: area.height as usize,
        left_column: 0,
        styles: FrameStyles {
            text,
            cursor_line: text,
            line_number: text,
            search_match: text,
            current_match: text,
            selection: text,
        },
    })
}
