//! UI components for termide.
//!
//! Provides reusable UI widgets and layout utilities.

pub mod checkbox;
pub mod choice_form;
pub mod click_tracker;
pub mod color_popup;
pub mod completion_list;
pub mod config;
pub mod diff_style;
pub mod field_edit;
pub mod fuzzy;
pub mod grapheme_utils;
pub mod grid;
pub mod input_bar;
pub mod path_utils;
pub mod scrollbar;
pub mod selection_style;
pub mod suggestion_input;
pub mod system_monitor;
pub mod text_utils;
pub mod textarea;
pub mod tree_lines;
pub mod viewport;

pub use checkbox::{checkbox, checkbox_mark};
pub use choice_form::{ChoiceAction, ChoiceForm};
pub use click_tracker::{ClickTracker, IndexClickTracker, PositionClickTracker};
pub use color_popup::{extract_hex_color_at_col, ColorPreview};
pub use completion_list::{CompletionAction, CompletionItem, CompletionList};
pub use diff_style::{blend_colors, diff_line_bg};
pub use field_edit::{edit_text_area, edit_text_input, FieldEdit};
pub use grapheme_utils::{
    cell_symbol, expand_tabs, grapheme_display_width, render_field_text, render_text_cells,
    str_display_width,
};
pub use grid::{ColumnSort, Grid, GridCell, GridEditor, GridHit, GridRows, GridState, GridWindow};
pub use input_bar::{Control, Focus, InputBar, InputBarAction};
pub use path_utils::expand_tilde;
pub use scrollbar::{ScrollBar, ScrollMetrics};
pub use selection_style::{
    button_style, cursor_style, item_style, item_style_colored, SelectionColors, SelectionState,
};
pub use suggestion_input::{DropdownState, SuggestionAction, SuggestionInput};
pub use textarea::TextArea;
pub use tree_lines::tree_prefixes;
pub use viewport::{ensure_offset_visible, wheel_scroll, ListCursor, Viewport};

// Re-exports for convenience
pub use termide_clipboard as clipboard;
pub use termide_config::constants;

use anyhow::Result;
use crossterm::event::MouseEvent;
use ratatui::{
    buffer::Buffer,
    layout::{Constraint, Direction as LayoutDirection, Layout, Rect},
};

/// Layout direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Direction {
    #[default]
    Horizontal,
    Vertical,
}

// ===== Modal System =====

/// Modal window result (generic version).
#[derive(Debug, Clone)]
pub enum ModalResult<T> {
    /// User confirmed the action with a result.
    Confirmed(T),
    /// User cancelled the action.
    Cancelled,
}

/// Trait for all modal windows.
///
/// Generic modal trait that doesn't depend on Theme - implementations
/// receive styling information through render method parameters.
pub trait Modal {
    /// Modal window result type.
    type Result;

    /// Render the modal window.
    ///
    /// The modal should render itself using provided styles.
    fn render(&mut self, area: Rect, buf: &mut Buffer);

    /// Handle keyboard event.
    ///
    /// `chord` carries both the raw `KeyEvent` from crossterm and its
    /// canonical form. Use `chord.canonical` for shortcut matching
    /// (Esc, Enter, Tab, modifier-key chords) and `chord.raw` for
    /// text-input fields where Cyrillic/shifted glyphs must reach the
    /// buffer untouched.
    ///
    /// Returns Some(result) if the modal window should close.
    fn handle_key(
        &mut self,
        chord: termide_core::KeyChord,
    ) -> Result<Option<ModalResult<Self::Result>>>;

    /// Handle mouse event.
    /// Returns Some(result) if the modal window should close.
    fn handle_mouse(
        &mut self,
        _mouse: MouseEvent,
        _modal_area: Rect,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        Ok(None) // Default: do nothing
    }
}

// ===== Modal Width Calculation =====

/// Default modal size constants.
pub mod modal_constants {
    /// Minimum modal width (default).
    pub const MIN_WIDTH_DEFAULT: u16 = 30;
    /// Minimum modal width (wide).
    pub const MIN_WIDTH_WIDE: u16 = 40;
    /// Maximum width as percentage of screen (default: 75%).
    pub const MAX_WIDTH_PERCENTAGE_DEFAULT: f32 = 0.75;
    /// Maximum width as percentage of screen (wide: 90%).
    pub const MAX_WIDTH_PERCENTAGE_WIDE: f32 = 0.90;
    /// Padding with single border.
    pub const PADDING_WITH_BORDER: u16 = 6;
    /// Padding with double border.
    pub const PADDING_WITH_DOUBLE_BORDER: u16 = 8;
}

/// Configuration for modal width calculation.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModalWidthConfig {
    /// Use wide modal constraints (90% max vs 75% default).
    pub wide: bool,
    /// Use double border padding (8px vs 6px).
    pub double_border: bool,
}

impl ModalWidthConfig {
    /// Create config for wide modals with double border.
    pub fn wide() -> Self {
        Self {
            wide: true,
            double_border: true,
        }
    }
}

/// Calculate modal width based on content and screen constraints.
///
/// This consolidates the common modal width calculation pattern:
/// 1. Takes the maximum of all content widths
/// 2. Adds appropriate padding
/// 3. Applies min/max constraints
pub fn calculate_modal_width(
    content_widths: impl Iterator<Item = u16>,
    screen_width: u16,
    config: ModalWidthConfig,
) -> u16 {
    let content_width = content_widths.max().unwrap_or(0);

    let padding = if config.double_border {
        modal_constants::PADDING_WITH_DOUBLE_BORDER
    } else {
        modal_constants::PADDING_WITH_BORDER
    };

    let total_width = content_width + padding;

    let (max_percentage, min_width) = if config.wide {
        (
            modal_constants::MAX_WIDTH_PERCENTAGE_WIDE,
            modal_constants::MIN_WIDTH_WIDE,
        )
    } else {
        (
            modal_constants::MAX_WIDTH_PERCENTAGE_DEFAULT,
            modal_constants::MIN_WIDTH_DEFAULT,
        )
    };

    let max_width = (screen_width as f32 * max_percentage) as u16;

    total_width.max(min_width).min(max_width).min(screen_width)
}

/// Width of a single-bordered modal whose rows carry their own padding:
/// `inner` columns between the borders, within the default min/max bounds.
pub fn fit_modal_width(inner: u16, screen_width: u16) -> u16 {
    let max_width = (screen_width as f32 * modal_constants::MAX_WIDTH_PERCENTAGE_DEFAULT) as u16;
    inner
        .saturating_add(2)
        .max(modal_constants::MIN_WIDTH_DEFAULT)
        .min(max_width)
        .min(screen_width)
}

/// Calculate maximum line width, in display columns, from multiline text.
pub fn max_line_width(text: &str) -> u16 {
    text.lines().map(str_display_width).max().unwrap_or(0) as u16
}

/// Calculate maximum item width, in display columns, from a list of strings
/// with optional prefix.
pub fn max_item_width(items: &[String], prefix_len: usize) -> u16 {
    items
        .iter()
        .map(|item| prefix_len + str_display_width(item))
        .max()
        .unwrap_or(0) as u16
}

/// Text input handler with cursor management and selection support
///
/// This utility handles common text input operations for modal windows,
/// including character insertion, deletion, cursor navigation, and text selection.
/// It properly handles UTF-8 multi-byte characters by tracking cursor
/// position in characters (not bytes).
///
/// Selection uses anchor/active model:
/// - `cursor_pos` is the active (moving) point
/// - `selection_anchor` is the fixed point where selection started
/// - Selection range is from min(anchor, cursor) to max(anchor, cursor)
///
/// Supports undo/redo history with Ctrl+Z/Y.
#[derive(Debug, Clone)]
pub struct TextInput {
    input: String,
    cursor_pos: usize,                // Position in characters (active point)
    selection_anchor: Option<usize>,  // None = no selection, Some = anchor position
    undo_stack: Vec<(String, usize)>, // (text, cursor_pos) history for undo
    redo_stack: Vec<(String, usize)>, // (text, cursor_pos) history for redo
    /// Characters scrolled out of a single-line field's left edge, kept
    /// between frames (see [`follow_scroll`](Self::follow_scroll)).
    scroll: usize,
    /// Quick presses at one character, so a second selects the word and a
    /// third the whole text (see [`mouse_press`](Self::mouse_press)).
    clicks: click_tracker::ClickTracker<usize>,
}

impl TextInput {
    /// Create a new text input handler with empty input
    pub fn new() -> Self {
        Self {
            input: String::new(),
            cursor_pos: 0,
            selection_anchor: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            scroll: 0,
            clicks: click_tracker::ClickTracker::new(),
        }
    }

    /// Create a text input handler with default value
    pub fn with_text(text: impl Into<String>) -> Self {
        let input = text.into();
        let cursor_pos = input.chars().count();
        Self {
            input,
            cursor_pos,
            selection_anchor: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            scroll: 0,
            clicks: click_tracker::ClickTracker::new(),
        }
    }

    /// Alias for with_text - backward compatibility.
    pub fn with_default(text: impl Into<String>) -> Self {
        Self::with_text(text)
    }

    /// Get the current input text
    pub fn text(&self) -> &str {
        &self.input
    }

    /// Get the cursor position (in characters)
    pub fn cursor_pos(&self) -> usize {
        self.cursor_pos
    }

    /// Bring the scroll of a single-line field `width` cells wide in step with
    /// the cursor and return it: kept while the cursor stays in view, so a
    /// click that places the cursor does not make the field jump. Call once
    /// per frame, before drawing the field.
    pub fn follow_scroll(&mut self, width: u16) -> usize {
        self.scroll = text_utils::follow_input_scroll(
            &self.input,
            self.cursor_pos,
            usize::from(width),
            self.scroll,
        );
        self.scroll
    }

    /// Characters scrolled out of the field's left edge at the last
    /// [`follow_scroll`](Self::follow_scroll).
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// The character under display column `x` of the field as last drawn;
    /// `None` left of it stands for the character just scrolled out, so a drag
    /// past the edge keeps scrolling.
    pub fn char_at_column(&self, x: Option<usize>) -> usize {
        match x {
            Some(x) => {
                let visible: String = self.input.chars().skip(self.scroll).collect();
                self.scroll + text_utils::char_at_x(&visible, x)
            }
            None => self.scroll.saturating_sub(1),
        }
    }

    /// Set the input text and move cursor to end
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.input = text.into();
        self.cursor_pos = self.input.chars().count();
        self.selection_anchor = None;
    }

    /// Clear all input
    pub fn clear(&mut self) {
        self.input.clear();
        self.cursor_pos = 0;
        self.selection_anchor = None;
    }

    // === Undo/Redo support ===

    /// Save current state to undo stack (call before modifying text)
    fn save_undo_state(&mut self) {
        // Don't save if state hasn't changed from last saved state
        if let Some((last_text, _)) = self.undo_stack.last() {
            if last_text == &self.input {
                return;
            }
        }
        self.undo_stack.push((self.input.clone(), self.cursor_pos));
        // Clear redo stack on new change
        self.redo_stack.clear();
        // Limit history size
        const MAX_UNDO_HISTORY: usize = 100;
        if self.undo_stack.len() > MAX_UNDO_HISTORY {
            self.undo_stack.remove(0);
        }
    }

    /// Undo last change (Ctrl+Z)
    pub fn undo(&mut self) -> bool {
        if let Some((text, cursor_pos)) = self.undo_stack.pop() {
            // Save current state for redo
            self.redo_stack.push((self.input.clone(), self.cursor_pos));
            self.input = text;
            self.cursor_pos = cursor_pos;
            self.selection_anchor = None;
            true
        } else {
            false
        }
    }

    /// Redo last undone change (Ctrl+Y or Ctrl+Shift+Z)
    pub fn redo(&mut self) -> bool {
        if let Some((text, cursor_pos)) = self.redo_stack.pop() {
            // Save current state for undo
            self.undo_stack.push((self.input.clone(), self.cursor_pos));
            self.input = text;
            self.cursor_pos = cursor_pos;
            self.selection_anchor = None;
            true
        } else {
            false
        }
    }

    /// Select all text (Ctrl+A)
    pub fn select_all(&mut self) {
        if !self.input.is_empty() {
            self.selection_anchor = Some(0);
            self.cursor_pos = self.input.chars().count();
        }
    }

    /// Check if has non-empty selection
    pub fn has_selection(&self) -> bool {
        self.selection_anchor
            .is_some_and(|anchor| anchor != self.cursor_pos)
    }

    /// Get selection range (start, end) in character positions
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        self.selection_anchor
            .map(|anchor| (anchor.min(self.cursor_pos), anchor.max(self.cursor_pos)))
    }

    /// Get selected text
    pub fn selected_text(&self) -> Option<&str> {
        let (start, end) = self.selection_range()?;
        if start == end {
            return None;
        }
        let start_byte = self.char_to_byte_index(start);
        let end_byte = self.char_to_byte_index(end);
        Some(&self.input[start_byte..end_byte])
    }

    /// Delete selected text and return true if something was deleted
    pub fn delete_selection(&mut self) -> bool {
        if let Some((start, end)) = self.selection_range() {
            if start != end {
                self.save_undo_state();
                self.delete_selection_internal();
                return true;
            }
        }
        self.selection_anchor = None;
        false
    }

    /// Internal: delete selection without saving undo state
    fn delete_selection_internal(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            if start != end {
                let start_byte = self.char_to_byte_index(start);
                let end_byte = self.char_to_byte_index(end);
                self.input.replace_range(start_byte..end_byte, "");
                self.cursor_pos = start;
            }
        }
        self.selection_anchor = None;
    }

    /// Start selection at current cursor position (for Shift+movement)
    pub fn start_selection(&mut self) {
        if self.selection_anchor.is_none() {
            self.selection_anchor = Some(self.cursor_pos);
        }
    }

    /// Clear selection without modifying text
    pub fn clear_selection(&mut self) {
        self.selection_anchor = None;
    }

    /// Convert character position to byte index
    fn char_to_byte_index(&self, char_pos: usize) -> usize {
        self.input
            .char_indices()
            .nth(char_pos)
            .map(|(idx, _)| idx)
            .unwrap_or(self.input.len())
    }

    /// Convert cursor position (in characters) to byte index
    fn byte_index(&self) -> usize {
        self.input
            .char_indices()
            .nth(self.cursor_pos)
            .map(|(idx, _)| idx)
            .unwrap_or(self.input.len())
    }

    /// Insert a character at the cursor position
    pub fn insert(&mut self, c: char) {
        // Save state before any modification
        self.save_undo_state();
        // Delete selection first if present (no need to save again - already saved)
        self.delete_selection_internal();
        let byte_idx = self.byte_index();
        self.input.insert(byte_idx, c);
        self.cursor_pos += 1;
    }

    /// Alias for insert - backward compatibility.
    #[inline]
    pub fn insert_char(&mut self, c: char) {
        self.insert(c);
    }

    /// Insert a string at cursor position
    pub fn insert_str(&mut self, s: &str) {
        // Save state before any modification
        self.save_undo_state();
        // Delete selection first if present (no need to save again - already saved)
        self.delete_selection_internal();
        let byte_idx = self.byte_index();
        self.input.insert_str(byte_idx, s);
        self.cursor_pos += s.chars().count();
    }

    /// Paste text from the clipboard or a terminal paste: the field is one
    /// line, so a line break inside it becomes a space, one at either end
    /// (a copied line's own) is dropped, and so are other control characters.
    pub fn paste(&mut self, text: &str) {
        let filtered: String = text
            .trim_matches(['\r', '\n'])
            .replace("\r\n", "\n")
            .chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        if !filtered.is_empty() {
            self.insert_str(&filtered);
        }
    }

    /// Delete character before cursor (backspace)
    pub fn backspace(&mut self) -> bool {
        // Delete selection if present
        if self.delete_selection() {
            return true;
        }
        if self.cursor_pos > 0 {
            self.save_undo_state();
            let end = self.byte_index();
            // The whole cluster: a letter with its accents, not the accent.
            self.cursor_pos = text_utils::cluster_start_before(&self.input, self.cursor_pos);
            let start = self.byte_index();
            self.input.replace_range(start..end, "");
            true
        } else {
            false
        }
    }

    /// Delete character at cursor (delete key)
    pub fn delete(&mut self) -> bool {
        // Delete selection if present
        if self.delete_selection() {
            return true;
        }
        let char_count = self.input.chars().count();
        if self.cursor_pos < char_count {
            self.save_undo_state();
            let start = self.byte_index();
            let end = self
                .char_to_byte_index(text_utils::cluster_end_after(&self.input, self.cursor_pos));
            self.input.replace_range(start..end, "");
            true
        } else {
            false
        }
    }

    /// Move cursor left, over a whole grapheme cluster
    pub fn move_left(&mut self) -> bool {
        self.clear_selection();
        self.step_left()
    }

    /// Move cursor right, over a whole grapheme cluster
    pub fn move_right(&mut self) -> bool {
        self.clear_selection();
        self.step_right()
    }

    fn step_left(&mut self) -> bool {
        if self.cursor_pos > 0 {
            self.cursor_pos = text_utils::cluster_start_before(&self.input, self.cursor_pos);
            true
        } else {
            false
        }
    }

    fn step_right(&mut self) -> bool {
        if self.cursor_pos < self.input.chars().count() {
            self.cursor_pos = text_utils::cluster_end_after(&self.input, self.cursor_pos);
            true
        } else {
            false
        }
    }

    /// Move cursor to start (Home)
    pub fn move_home(&mut self) {
        self.clear_selection();
        self.cursor_pos = 0;
    }

    /// Move cursor to end (End)
    pub fn move_end(&mut self) {
        self.clear_selection();
        self.cursor_pos = self.input.chars().count();
    }

    // === Selection movement methods (Shift+arrows) ===

    /// Move cursor left while extending selection
    pub fn move_left_with_selection(&mut self) -> bool {
        self.start_selection();
        self.step_left()
    }

    /// Move cursor right while extending selection
    pub fn move_right_with_selection(&mut self) -> bool {
        self.start_selection();
        self.step_right()
    }

    /// Move cursor to start while extending selection
    pub fn move_home_with_selection(&mut self) {
        self.start_selection();
        self.cursor_pos = 0;
    }

    /// Move cursor to end while extending selection
    pub fn move_end_with_selection(&mut self) {
        self.start_selection();
        self.cursor_pos = self.input.chars().count();
    }

    // === Word navigation methods (Ctrl+arrows) ===

    /// Find word boundary to the left of cursor
    fn find_word_boundary_left(&self) -> usize {
        if self.cursor_pos == 0 {
            return 0;
        }

        let chars: Vec<char> = self.input.chars().collect();
        let mut pos = self.cursor_pos;

        // Skip any whitespace immediately before cursor
        while pos > 0 && chars[pos - 1].is_whitespace() {
            pos -= 1;
        }

        // Skip non-alphanumeric characters (punctuation)
        while pos > 0 && !chars[pos - 1].is_alphanumeric() && !chars[pos - 1].is_whitespace() {
            pos -= 1;
        }

        // Skip alphanumeric characters (the word itself)
        while pos > 0 && chars[pos - 1].is_alphanumeric() {
            pos -= 1;
        }

        text_utils::cluster_floor(&self.input, pos)
    }

    /// Find word boundary to the right of cursor
    fn find_word_boundary_right(&self) -> usize {
        let chars: Vec<char> = self.input.chars().collect();
        let len = chars.len();

        if self.cursor_pos >= len {
            return len;
        }

        let mut pos = self.cursor_pos;

        // Skip alphanumeric characters (current word)
        while pos < len && chars[pos].is_alphanumeric() {
            pos += 1;
        }

        // Skip non-alphanumeric characters (punctuation)
        while pos < len && !chars[pos].is_alphanumeric() && !chars[pos].is_whitespace() {
            pos += 1;
        }

        // Skip any whitespace after word
        while pos < len && chars[pos].is_whitespace() {
            pos += 1;
        }

        // Past a letter's accents, which are not alphanumeric themselves.
        text_utils::cluster_ceil(&self.input, pos)
    }

    /// Move cursor one word to the left (Ctrl+Left)
    pub fn move_word_left(&mut self) {
        self.clear_selection();
        self.cursor_pos = self.find_word_boundary_left();
    }

    /// Move cursor one word to the right (Ctrl+Right)
    pub fn move_word_right(&mut self) {
        self.clear_selection();
        self.cursor_pos = self.find_word_boundary_right();
    }

    /// Move cursor one word left while extending selection (Ctrl+Shift+Left)
    pub fn move_word_left_with_selection(&mut self) {
        self.start_selection();
        self.cursor_pos = self.find_word_boundary_left();
    }

    /// Move cursor one word right while extending selection (Ctrl+Shift+Right)
    pub fn move_word_right_with_selection(&mut self) {
        self.start_selection();
        self.cursor_pos = self.find_word_boundary_right();
    }

    // === Mouse support methods ===

    /// Set cursor and start selection (for mouse down)
    pub fn set_cursor_with_selection_start(&mut self, pos: usize) {
        let pos = text_utils::cluster_floor(&self.input, pos.min(self.input.chars().count()));
        self.selection_anchor = Some(pos);
        self.cursor_pos = pos;
    }

    /// A left press on character `pos`, counted with the presses before it
    /// as the editor counts them: the first places the cursor and anchors a
    /// selection there, a quick second at the same character selects the word
    /// under it (letters, digits and `_`; on any other character it places the
    /// cursor again), a third selects the whole text. A drag that follows
    /// extends the selection by character. Returns the count, 1 to 3.
    pub fn mouse_press(&mut self, pos: usize) -> u8 {
        self.mouse_press_at(std::time::Instant::now(), pos)
    }

    /// [`mouse_press`](Self::mouse_press) at a given time, so tests can space
    /// presses out.
    pub fn mouse_press_at(&mut self, now: std::time::Instant, pos: usize) -> u8 {
        let pos = pos.min(self.input.chars().count());
        let clicks = self.clicks.click_at(now, pos);
        self.press_counted(pos, clicks);
        clicks
    }

    /// What [`mouse_press`](Self::mouse_press) does for the `clicks`-th quick
    /// press on character `pos`, for a host that counts presses itself — one
    /// whose field opens on the first press of a double click, which the
    /// field never sees.
    pub fn press_counted(&mut self, pos: usize, clicks: u8) {
        let pos = pos.min(self.input.chars().count());
        match clicks {
            2 => self.select_word_at(pos),
            3 => {
                self.selection_anchor = Some(0);
                self.cursor_pos = self.input.chars().count();
            }
            _ => self.set_cursor_with_selection_start(pos),
        }
    }

    /// Select the word around character `pos` (see
    /// [`text_utils::word_range_at`]), the cursor at its end; off a word just
    /// place the cursor there.
    pub fn select_word_at(&mut self, pos: usize) {
        let chars: Vec<char> = self.input.chars().collect();
        match text_utils::word_range_at(&chars, pos) {
            Some((start, end)) => {
                self.selection_anchor = Some(text_utils::cluster_floor(&self.input, start));
                self.cursor_pos = text_utils::cluster_ceil(&self.input, end);
            }
            None => self.set_cursor_with_selection_start(pos),
        }
    }

    /// Extend selection to position (for mouse drag)
    pub fn extend_selection_to(&mut self, pos: usize) {
        if self.selection_anchor.is_none() {
            self.selection_anchor = Some(self.cursor_pos);
        }
        self.cursor_pos =
            text_utils::cluster_floor(&self.input, pos.min(self.input.chars().count()));
    }

    /// Check if input is empty
    pub fn is_empty(&self) -> bool {
        self.input.is_empty()
    }
}

impl Default for TextInput {
    fn default() -> Self {
        Self::new()
    }
}

/// Create a centered rectangle with specified width and height within a container
///
/// This utility function is used by modal dialogs to center themselves on screen.
/// It calculates horizontal and vertical margins and uses ratatui's Layout system
/// to create a properly centered rectangle.
pub fn centered_rect_with_size(width: u16, height: u16, r: Rect) -> Rect {
    // Calculate margins
    let horizontal_margin = r.width.saturating_sub(width) / 2;
    let vertical_margin = r.height.saturating_sub(height) / 2;

    let vertical_layout = Layout::default()
        .direction(LayoutDirection::Vertical)
        .constraints([
            Constraint::Length(vertical_margin),
            Constraint::Length(height),
            Constraint::Length(vertical_margin),
        ])
        .split(r);

    Layout::default()
        .direction(LayoutDirection::Horizontal)
        .constraints([
            Constraint::Length(horizontal_margin),
            Constraint::Length(width),
            Constraint::Length(horizontal_margin),
        ])
        .split(vertical_layout[1])[1]
}

/// Center a smaller rect inside a larger rect (simple version).
pub fn center_rect(outer: Rect, width: u16, height: u16) -> Rect {
    let x = outer.x + outer.width.saturating_sub(width) / 2;
    let y = outer.y + outer.height.saturating_sub(height) / 2;
    Rect::new(x, y, width.min(outer.width), height.min(outer.height))
}

/// Create a rect with margin.
pub fn with_margin(rect: Rect, margin: u16) -> Rect {
    Rect::new(
        rect.x + margin,
        rect.y + margin,
        rect.width.saturating_sub(margin * 2),
        rect.height.saturating_sub(margin * 2),
    )
}

/// Calculate percentage of a value.
pub fn percentage(value: u16, percent: u16) -> u16 {
    (value as u32 * percent as u32 / 100) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_text_input_new() {
        let input = TextInput::new();
        assert_eq!(input.text(), "");
        assert_eq!(input.cursor_pos(), 0);
    }

    /// "café.txt" as macOS spells file names: `e` then COMBINING ACUTE.
    const NFD: &str = "cafe\u{301}.txt";

    #[test]
    fn an_accented_letter_is_one_step_for_the_cursor_and_backspace() {
        let mut input = TextInput::with_text(NFD);
        input.move_home();
        for _ in 0..3 {
            input.move_right();
        }
        assert_eq!(input.cursor_pos(), 3);
        // Right over é takes the accent along.
        input.move_right();
        assert_eq!(input.cursor_pos(), 5);
        input.move_left();
        assert_eq!(input.cursor_pos(), 3);
        input.move_right_with_selection();
        assert_eq!(input.selected_text(), Some("e\u{301}"));
        input.clear_selection();
        // Backspace after é removes the letter, not just its accent.
        assert!(input.backspace());
        assert_eq!(input.text(), "caf.txt");
        // Delete before it removes the whole letter too.
        let mut input = TextInput::with_text(NFD);
        input.move_home();
        for _ in 0..3 {
            input.move_right();
        }
        assert!(input.delete());
        assert_eq!(input.text(), "caf.txt");
    }

    #[test]
    fn a_click_maps_to_the_cell_an_accented_letter_takes() {
        let mut input = TextInput::with_text(NFD);
        input.follow_scroll(40);
        // Cells: c a f é . t x t — the dot is in cell 4.
        assert_eq!(input.char_at_column(Some(3)), 3);
        assert_eq!(input.char_at_column(Some(4)), 5);
        // A position inside the cluster is moved to its start.
        input.set_cursor_with_selection_start(4);
        assert_eq!(input.cursor_pos(), 3);
        // A double click on the word takes the accent with it.
        input.select_word_at(0);
        assert_eq!(input.selected_text(), Some("cafe\u{301}"));
        input.move_end();
        input.move_word_left();
        input.move_word_left();
        assert_eq!(input.cursor_pos(), 0);
        input.move_word_right();
        assert_eq!(input.cursor_pos(), 6);
    }

    #[test]
    fn test_text_input_with_text() {
        let input = TextInput::with_text("hello");
        assert_eq!(input.text(), "hello");
        assert_eq!(input.cursor_pos(), 5);
    }

    #[test]
    fn test_text_input_insert() {
        let mut input = TextInput::new();
        input.insert('a');
        input.insert('b');
        assert_eq!(input.text(), "ab");
        assert_eq!(input.cursor_pos(), 2);
    }

    #[test]
    fn test_text_input_unicode() {
        let mut input = TextInput::new();
        input.insert('п');
        input.insert('р');
        input.insert('и');
        assert_eq!(input.text(), "при");
        assert_eq!(input.cursor_pos(), 3);
    }

    #[test]
    fn a_paste_keeps_to_one_line() {
        let mut input = TextInput::new();
        // A copied line's own break goes; one inside turns into a space.
        input.paste("one\r\ntwo\nthree\n");
        assert_eq!(input.text(), "one two three");
        input.paste("\t!");
        assert_eq!(input.text(), "one two three!");
    }

    #[test]
    fn test_text_input_backspace() {
        let mut input = TextInput::with_text("abc");
        assert!(input.backspace());
        assert_eq!(input.text(), "ab");
        assert_eq!(input.cursor_pos(), 2);
    }

    #[test]
    fn test_text_input_delete() {
        let mut input = TextInput::with_text("abc");
        input.move_home();
        assert!(input.delete());
        assert_eq!(input.text(), "bc");
        assert_eq!(input.cursor_pos(), 0);
    }

    #[test]
    fn test_text_input_navigation() {
        let mut input = TextInput::with_text("abc");
        input.move_home();
        assert_eq!(input.cursor_pos(), 0);

        assert!(input.move_right());
        assert_eq!(input.cursor_pos(), 1);

        assert!(input.move_left());
        assert_eq!(input.cursor_pos(), 0);

        input.move_end();
        assert_eq!(input.cursor_pos(), 3);
    }

    #[test]
    fn test_center_rect() {
        let outer = Rect::new(0, 0, 100, 50);
        let inner = center_rect(outer, 20, 10);
        assert_eq!(inner.x, 40);
        assert_eq!(inner.y, 20);
        assert_eq!(inner.width, 20);
        assert_eq!(inner.height, 10);
    }

    #[test]
    fn test_with_margin() {
        let rect = Rect::new(10, 10, 100, 50);
        let margined = with_margin(rect, 5);
        assert_eq!(margined.x, 15);
        assert_eq!(margined.y, 15);
        assert_eq!(margined.width, 90);
        assert_eq!(margined.height, 40);
    }

    /// A double click takes the word under the pointer (with `_`, any
    /// script), a triple click the whole text, a slow second press is a
    /// single one, and a drag after a double click extends by character.
    #[test]
    fn multi_clicks_select_a_word_then_the_whole_field() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let quick = Duration::from_millis(100);
        let mut input = TextInput::with_text("foo bar_baz qux");
        assert_eq!(input.mouse_press_at(t0, 6), 1);
        assert!(!input.has_selection());
        assert_eq!(input.mouse_press_at(t0 + quick, 6), 2);
        assert_eq!(input.selected_text(), Some("bar_baz"));
        assert_eq!(input.cursor_pos(), 11);
        assert_eq!(input.mouse_press_at(t0 + quick * 2, 6), 3);
        assert_eq!(input.selected_text(), Some("foo bar_baz qux"));
        // After the timeout the next press only places the cursor.
        assert_eq!(input.mouse_press_at(t0 + Duration::from_secs(2), 6), 1);
        assert!(!input.has_selection());
        assert_eq!(input.cursor_pos(), 6);
        // A double click, then a drag: the word's start stays the anchor.
        input.mouse_press_at(t0 + Duration::from_secs(2) + quick, 6);
        input.extend_selection_to(15);
        assert_eq!(input.selected_text(), Some("bar_baz qux"));

        let mut cyr = TextInput::with_text("привет, мир");
        cyr.mouse_press_at(t0, 2);
        cyr.mouse_press_at(t0 + quick, 2);
        assert_eq!(cyr.selected_text(), Some("привет"));
        // On a space a double click just places the cursor.
        let mut space = TextInput::with_text("a b");
        space.mouse_press_at(t0, 1);
        space.mouse_press_at(t0 + quick, 1);
        assert!(!space.has_selection());
        assert_eq!(space.cursor_pos(), 1);
    }
}
