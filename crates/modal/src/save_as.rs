//! Save As modal dialog with executable checkbox.
//!
//! The path is a [`PathField`]: Tab opens a directory tree under it, and
//! picking a directory there keeps the file name.

use anyhow::Result;
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

use crate::base::{button_style, render_modal_block};
use crate::input_keys::{handle_input_key, InputKeyResult};
use crate::path_field::{FieldKey, PathField, QuickDestination};
use std::path::PathBuf;

use termide_config::constants::MODAL_BUTTON_SPACING;
use termide_config::FileManagerKeybindings;
use termide_i18n as i18n;
use termide_theme::Theme;

use crate::{
    calculate_modal_width, centered_rect_with_size, max_line_width, Modal, ModalResult,
    ModalWidthConfig,
};

/// Result of Save As modal
#[derive(Debug, Clone)]
pub struct SaveAsResult {
    /// File path to save to
    pub path: String,
    /// Whether to set executable flag
    pub executable: bool,
}

/// Focus area in the modal
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusArea {
    Input,
    Checkbox,
    Buttons,
}

/// Save As modal window with executable checkbox
#[derive(Debug)]
pub struct SaveAsModal {
    title: String,
    field: PathField,
    executable: bool,
    focus: FocusArea,
    selected_button: usize, // 0 = OK, 1 = Cancel
    last_buttons_area: Option<Rect>,
    last_checkbox_area: Option<Rect>,
}

/// Lines besides the field: border, checkbox, buttons, border.
const ROWS_BESIDES_FIELD: u16 = 4;

impl SaveAsModal {
    /// Create a new Save As modal window with default value
    pub fn new(title: impl Into<String>, default: impl Into<String>) -> Self {
        let mut field = PathField::new(default, Vec::new());
        field.set_keeps_name(true);
        field.set_dims_unfocused(true);
        Self {
            title: title.into(),
            field,
            executable: false,
            focus: FocusArea::Input,
            selected_button: 0, // OK button selected by default
            last_buttons_area: None,
            last_checkbox_area: None,
        }
    }

    /// Offer `dirs` at the top of the tree while the path is untouched.
    pub fn set_quick_destinations(&mut self, dirs: Vec<QuickDestination>) {
        self.field.set_roots(dirs);
    }

    /// Take a relative path from `dir`.
    pub fn set_base_dir(&mut self, dir: PathBuf) {
        self.field.set_base_dir(dir);
    }

    /// Use the file manager's directory keys as configured.
    pub fn set_keybindings(&mut self, keybindings: &FileManagerKeybindings) {
        self.field.set_keybindings(keybindings);
    }

    /// Type `key` into the field from a row below it: focus returns there.
    fn type_into_field(&mut self, key: crossterm::event::KeyEvent) -> bool {
        match handle_input_key(self.field.input_mut(), key) {
            InputKeyResult::Handled => {}
            InputKeyResult::TextModified => self.field.text_edited(),
            InputKeyResult::NotHandled => return false,
        }
        self.focus = FocusArea::Input;
        true
    }

    /// Calculate dynamic modal width and height
    fn calculate_modal_size(&self, screen_width: u16, screen_height: u16) -> (u16, u16) {
        let t = i18n::t();
        let title_width = self.title.width() as u16 + 2;
        let buttons_width = 21u16; // "[ OK ]    [ Cancel ]"
        let input_width = self.field.text_width() as u16 + 20;
        let checkbox_width = max_line_width(&format!("[✓] {}", t.checkbox_executable()));

        let width = calculate_modal_width(
            std::iter::once(
                self.field.hold_width(
                    title_width
                        .max(buttons_width)
                        .max(input_width)
                        .max(checkbox_width),
                ),
            ),
            screen_width,
            ModalWidthConfig {
                wide: false,
                double_border: true,
            },
        );

        let height = (ROWS_BESIDES_FIELD + self.field_height(screen_height)).min(screen_height);

        (width, height)
    }

    /// Lines the field takes on a screen `screen_height` lines high.
    fn field_height(&self, screen_height: u16) -> u16 {
        self.field
            .height_within(screen_height.saturating_sub(ROWS_BESIDES_FIELD))
    }

    /// Move focus to next element
    fn focus_next(&mut self) {
        self.focus = match self.focus {
            FocusArea::Input => FocusArea::Checkbox,
            FocusArea::Checkbox => FocusArea::Buttons,
            FocusArea::Buttons => FocusArea::Input,
        };
    }

    /// Move focus to previous element
    fn focus_prev(&mut self) {
        self.focus = match self.focus {
            FocusArea::Input => FocusArea::Buttons,
            FocusArea::Checkbox => FocusArea::Input,
            FocusArea::Buttons => FocusArea::Checkbox,
        };
    }

    /// Confirm and return result
    fn confirm(&self) -> Option<ModalResult<SaveAsResult>> {
        if self.field.text().is_empty() {
            Some(ModalResult::Cancelled)
        } else {
            Some(ModalResult::Confirmed(SaveAsResult {
                path: self.field.text().to_string(),
                executable: self.executable,
            }))
        }
    }
}

impl Modal for SaveAsModal {
    type Result = SaveAsResult;

    fn render(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let t = i18n::t();

        // Calculate dynamic dimensions
        let (modal_width, modal_height) = self.calculate_modal_size(area.width, area.height);

        // Create centered area
        let modal_area = centered_rect_with_size(modal_width, modal_height, area);

        let inner = render_modal_block(modal_area, buf, &self.title, theme);

        // Split into: input(3), checkbox(1), buttons(1)
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(self.field_height(area.height)), // Input
                Constraint::Length(1),                              // Checkbox
                Constraint::Length(1),                              // Buttons
            ])
            .split(inner);

        self.field
            .render(chunks[0], buf, theme, self.focus == FocusArea::Input);

        // Render checkbox
        let checkbox_char = termide_ui::checkbox_mark(self.executable);
        let checkbox_style = if self.focus == FocusArea::Checkbox {
            Style::default().fg(theme.accented_fg).bg(theme.bg)
        } else {
            Style::default().fg(theme.fg).bg(theme.bg)
        };

        let checkbox_text = format!("[{}] {}", checkbox_char, t.checkbox_executable());
        let checkbox = Paragraph::new(checkbox_text)
            .style(checkbox_style)
            .alignment(Alignment::Left);
        checkbox.render(chunks[1], buf);
        self.last_checkbox_area = Some(chunks[1]);

        // Render buttons
        let ok_style = button_style(
            self.focus == FocusArea::Buttons && self.selected_button == 0,
            theme,
        );
        let cancel_style = button_style(
            self.focus == FocusArea::Buttons && self.selected_button == 1,
            theme,
        );

        let buttons = Line::from(vec![
            Span::styled(format!("[ {} ]", t.ui_ok()), ok_style),
            Span::raw("    "),
            Span::styled(format!("[ {} ]", t.ui_cancel()), cancel_style),
        ]);

        crate::base::render_centered_line(&buttons, chunks[2], buf);

        // Save buttons area for mouse handling
        self.last_buttons_area = Some(chunks[2]);
    }

    fn handle_key(
        &mut self,
        chord: termide_core::KeyChord,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        let key = chord.raw;
        // An open tree takes every key, Esc included, until it closes.
        if self.field.is_open() {
            self.focus = FocusArea::Input;
        } else if key.code == KeyCode::Esc {
            return Ok(Some(ModalResult::Cancelled));
        }

        // Shift+Tab steps back from anywhere; Tab steps forward from below
        // the field, where it opens the tree.
        let back_tab = key.code == KeyCode::BackTab
            || (key.code == KeyCode::Tab && key.modifiers.contains(KeyModifiers::SHIFT));
        if back_tab && !self.field.is_open() {
            self.focus_prev();
            return Ok(None);
        }
        if key.code == KeyCode::Tab && self.focus != FocusArea::Input {
            self.focus_next();
            return Ok(None);
        }

        match self.focus {
            FocusArea::Input => {
                if self.field.handle_key(chord) == FieldKey::Handled {
                    return Ok(None);
                }
                match key.code {
                    KeyCode::Down => {
                        self.focus = FocusArea::Checkbox;
                        Ok(None)
                    }
                    KeyCode::Enter => Ok(self.confirm()),
                    _ => Ok(None),
                }
            }
            FocusArea::Checkbox => {
                // Space toggles checkbox — must come before handle_input_key which would eat it
                if key.code == KeyCode::Char(' ') {
                    self.executable = !self.executable;
                    return Ok(None);
                }

                // Handle text input keys for quick typing
                if self.type_into_field(key) {
                    return Ok(None);
                }

                match key.code {
                    KeyCode::Up | KeyCode::BackTab => {
                        self.focus = FocusArea::Input;
                        Ok(None)
                    }
                    KeyCode::Down => {
                        self.focus = FocusArea::Buttons;
                        Ok(None)
                    }
                    KeyCode::Enter => Ok(self.confirm()),
                    _ => Ok(None),
                }
            }
            FocusArea::Buttons => {
                // Handle text input keys even when on buttons
                if self.type_into_field(key) {
                    return Ok(None);
                }

                match key.code {
                    KeyCode::Left => {
                        self.selected_button = if self.selected_button == 0 { 1 } else { 0 };
                        Ok(None)
                    }
                    KeyCode::Right => {
                        self.selected_button = if self.selected_button == 1 { 0 } else { 1 };
                        Ok(None)
                    }
                    KeyCode::Up | KeyCode::BackTab => {
                        self.focus = FocusArea::Checkbox;
                        Ok(None)
                    }
                    KeyCode::Enter => {
                        if self.selected_button == 0 {
                            Ok(self.confirm())
                        } else {
                            Ok(Some(ModalResult::Cancelled))
                        }
                    }
                    _ => Ok(None),
                }
            }
        }
    }

    fn handle_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        _modal_area: Rect,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        use crossterm::event::{MouseButton, MouseEventKind};

        // The field and its tree: a press places the cursor, a drag
        // selects, the arrow opens the tree.
        if self.field.handle_mouse(&mouse) {
            self.focus = FocusArea::Input;
            return Ok(None);
        }

        // Only handle left button press
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return Ok(None);
        }

        let t = i18n::t();

        // Check checkbox click
        if let Some(checkbox_area) = self.last_checkbox_area {
            if mouse.row >= checkbox_area.y
                && mouse.row < checkbox_area.y + checkbox_area.height
                && mouse.column >= checkbox_area.x
                && mouse.column < checkbox_area.x + checkbox_area.width
            {
                self.focus = FocusArea::Checkbox;
                self.executable = !self.executable;
                return Ok(None);
            }
        }

        // Check buttons click
        let Some(buttons_area) = self.last_buttons_area else {
            return Ok(None);
        };

        if mouse.row < buttons_area.y
            || mouse.row >= buttons_area.y + buttons_area.height
            || mouse.column < buttons_area.x
            || mouse.column >= buttons_area.x + buttons_area.width
        {
            return Ok(None);
        }

        // Calculate button positions
        let ok_text = format!("[ {} ]", t.ui_ok());
        let cancel_text = format!("[ {} ]", t.ui_cancel());
        let total_text_width =
            ok_text.width() + MODAL_BUTTON_SPACING as usize + cancel_text.width();

        let start_col =
            buttons_area.x + (buttons_area.width.saturating_sub(total_text_width as u16)) / 2;
        let ok_end = start_col + ok_text.width() as u16;
        let cancel_start = ok_end + MODAL_BUTTON_SPACING;
        let cancel_end = cancel_start + cancel_text.width() as u16;

        // Determine which button was clicked
        if mouse.column >= start_col && mouse.column < ok_end {
            // OK button clicked
            self.focus = FocusArea::Buttons;
            self.selected_button = 0;
            Ok(self.confirm())
        } else if mouse.column >= cancel_start && mouse.column < cancel_end {
            // Cancel button clicked
            self.focus = FocusArea::Buttons;
            self.selected_button = 1;
            Ok(Some(ModalResult::Cancelled))
        } else {
            Ok(None)
        }
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        self.field.paste(text);
        self.focus = FocusArea::Input;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    fn rendered(default: &str, width: u16) -> SaveAsModal {
        let mut modal = SaveAsModal::new("Save As", default);
        let area = Rect::new(0, 0, width, 20);
        let mut buf = Buffer::empty(area);
        modal.render(area, &mut buf, &Theme::default());
        modal
    }

    fn mouse(modal: &mut SaveAsModal, kind: MouseEventKind, column: u16) {
        let row = modal.field.text_area().unwrap().y;
        let event = MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        modal.handle_mouse(event, Rect::default()).unwrap();
    }

    #[test]
    fn the_field_border_dims_while_focus_is_elsewhere() {
        let theme = Theme::default();
        let border_at = |modal: &mut SaveAsModal| {
            let area = Rect::new(0, 0, 80, 20);
            let mut buf = Buffer::empty(area);
            modal.render(area, &mut buf, &theme);
            let text = modal.field.text_area().unwrap();
            // The box's top-left corner, above and left of the text.
            buf[(text.x - 1, text.y - 1)].fg
        };
        let mut modal = SaveAsModal::new("Save As", "a.txt");
        assert_eq!(border_at(&mut modal), theme.accented_fg);
        modal.focus = FocusArea::Checkbox;
        assert_eq!(border_at(&mut modal), theme.disabled);
    }

    #[test]
    fn clicking_and_dragging_in_the_field_selects_text() {
        let mut modal = rendered("/tmp/page.md", 80);
        let x = modal.field.text_area().unwrap().x;
        mouse(&mut modal, MouseEventKind::Down(MouseButton::Left), x + 5);
        assert_eq!(modal.field.input_mut().cursor_pos(), 5);
        assert!(!modal.field.input_mut().has_selection());
        mouse(&mut modal, MouseEventKind::Drag(MouseButton::Left), x + 9);
        assert_eq!(modal.field.input_mut().selection_range(), Some((5, 9)));
        // Dragging past the left edge selects to the start.
        mouse(&mut modal, MouseEventKind::Drag(MouseButton::Left), 0);
        assert_eq!(modal.field.input_mut().selection_range(), Some((0, 5)));
    }

    fn rerender(modal: &mut SaveAsModal, width: u16) {
        let area = Rect::new(0, 0, width, 20);
        modal.render(area, &mut Buffer::empty(area), &Theme::default());
    }

    #[test]
    fn a_click_in_a_scrolled_field_lands_where_it_points_and_the_field_stays() {
        let path = format!("/{}/page.md", "d".repeat(100));
        let mut modal = rendered(&path, 60);
        let area = modal.field.text_area().unwrap();
        let scroll = modal.field.input_mut().scroll();
        assert!(scroll > 0, "the long path scrolls to show its end");
        mouse(
            &mut modal,
            MouseEventKind::Down(MouseButton::Left),
            area.x + 3,
        );
        assert_eq!(modal.field.input_mut().cursor_pos(), scroll + 3);
        rerender(&mut modal, 60);
        assert_eq!(
            modal.field.input_mut().scroll(),
            scroll,
            "the field does not jump"
        );
        mouse(
            &mut modal,
            MouseEventKind::Drag(MouseButton::Left),
            area.x + 7,
        );
        assert_eq!(
            modal.field.input_mut().selection_range(),
            Some((scroll + 3, scroll + 7))
        );
    }

    #[test]
    fn dragging_past_the_left_edge_scrolls_the_field() {
        let path = format!("/{}/page.md", "d".repeat(100));
        let mut modal = rendered(&path, 60);
        let area = modal.field.text_area().unwrap();
        let scroll = modal.field.input_mut().scroll();
        mouse(
            &mut modal,
            MouseEventKind::Down(MouseButton::Left),
            area.x + 3,
        );
        mouse(&mut modal, MouseEventKind::Drag(MouseButton::Left), 0);
        rerender(&mut modal, 60);
        assert_eq!(modal.field.input_mut().scroll(), scroll - 1);
        assert_eq!(
            modal.field.input_mut().selection_range(),
            Some((scroll - 1, scroll + 3))
        );
    }

    #[test]
    fn tab_opens_the_tree_and_a_picked_directory_keeps_the_file_name() {
        let dir = std::env::temp_dir().join(format!("termide-save-as-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        let mut modal = SaveAsModal::new("Save As", format!("{}/page.md", dir.display()));
        let press = |modal: &mut SaveAsModal, code| {
            let key = crossterm::event::KeyEvent::new(code, KeyModifiers::NONE);
            modal
                .handle_key(termide_core::KeyChord::identity(key))
                .unwrap()
        };
        press(&mut modal, KeyCode::Tab);
        assert!(modal.field.is_open());
        press(&mut modal, KeyCode::Down); // `..`
        press(&mut modal, KeyCode::Down);
        assert_eq!(
            modal.field.text(),
            format!("{}/page.md", dir.join("notes").display())
        );
        // Esc closes the tree first; the path it opened with comes back.
        assert!(press(&mut modal, KeyCode::Esc).is_none());
        assert_eq!(modal.field.text(), format!("{}/page.md", dir.display()));
        // Below the field Tab still moves on.
        press(&mut modal, KeyCode::Down);
        assert_eq!(modal.focus, FocusArea::Checkbox);
        press(&mut modal, KeyCode::Tab);
        assert_eq!(modal.focus, FocusArea::Buttons);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The open tree starts right under the text, where the closed field has
    /// its border: a click there is the tree's.
    #[test]
    fn a_click_on_the_first_row_of_the_open_tree_picks_it() {
        let dir = std::env::temp_dir().join(format!("termide-save-as-row-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        for at_right_end in [false, true] {
            let mut modal = SaveAsModal::new("Save As", format!("{}/page.md", dir.display()));
            let tab = crossterm::event::KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
            let down = crossterm::event::KeyEvent::new(KeyCode::Down, KeyModifiers::NONE);
            for key in [tab, down, down] {
                modal
                    .handle_key(termide_core::KeyChord::identity(key))
                    .unwrap();
            }
            let picked = modal.field.text().replace(std::path::MAIN_SEPARATOR, "/");
            assert!(picked.ends_with("/notes/page.md"), "{picked}");
            rerender(&mut modal, 80);
            let text = modal.field.text_area().unwrap();
            let event = MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                // The right end is under the field's arrow.
                column: if at_right_end {
                    text.right()
                } else {
                    text.x + 3
                },
                row: text.y + 1,
                modifiers: KeyModifiers::NONE,
            };
            modal.handle_mouse(event, Rect::default()).unwrap();
            assert!(modal.field.is_open());
            // `..` stands for the listed directory itself.
            assert_eq!(
                std::path::Path::new(modal.field.text()),
                dir.join("page.md")
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn paste_goes_into_the_field() {
        let mut modal = SaveAsModal::new("Save As", "a");
        modal.focus = FocusArea::Buttons;
        assert!(modal.handle_paste("bc"));
        assert_eq!(modal.field.input_mut().text(), "abc");
        assert_eq!(modal.focus, FocusArea::Input);
    }
}
