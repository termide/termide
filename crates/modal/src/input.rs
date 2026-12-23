//! Text input modal dialog.

use anyhow::Result;
use crossterm::event::KeyCode;
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Widget},
};

use crate::base::{
    button_at, button_style, field_box, field_char_at, press_field_box,
    render_input_field_scrolled, render_modal_block,
};
use crate::input_keys::{handle_input_key, InputKeyResult};

use termide_core::ThemeColors;
use termide_i18n as i18n;
use termide_theme::Theme;
use termide_ui::{CompletionItem, CompletionList};

use crate::{
    calculate_modal_width, centered_rect_with_size, is_click_outside, max_line_width, Modal,
    ModalResult, ModalWidthConfig, TextInputHandler,
};

/// Focus area in the modal
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusArea {
    Input,
    Checkbox(usize),
    Buttons,
}

/// Where an input modal's suggestions come from. The modal asks again every
/// time its text changes; `poll` lets a source take in work it runs in the
/// background, such as walking a project.
pub trait Suggest: Send {
    /// Suggestions for `text`, best first. A suggestion's `value` is what
    /// accepting it puts in the field (`Tab`) or submits (`Enter`).
    fn suggest(&mut self, text: &str) -> Vec<CompletionItem>;

    /// Take in background work that has finished; `true` when `suggest`
    /// may now answer differently.
    fn poll(&mut self) -> bool {
        false
    }
}

/// Rows the suggestion list always takes, so the modal keeps its size (and
/// its input its place) while the list grows and shrinks under typing.
const SUGGESTION_ROWS: usize = 8;

/// Width the modal gets for suggestions, typically paths.
const SUGGESTION_WIDTH: u16 = 72;

struct Suggestions {
    source: Box<dyn Suggest>,
    list: CompletionList,
}

impl std::fmt::Debug for Suggestions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Suggestions")
            .field("items", &self.list.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
struct ModalCheckbox {
    label: String,
    checked: bool,
    visible_when_primary_checked: bool,
}

/// Text input modal window
#[derive(Debug)]
pub struct InputModal {
    title: String,
    prompt: String,
    input_handler: TextInputHandler,
    focus: FocusArea,
    selected_button: usize, // 0 = OK, 1 = Cancel
    last_buttons_area: Option<Rect>,
    /// Screen rect of the modal from the last render, for clicks beside it.
    last_modal_area: Option<Rect>,
    last_input_area: Option<Rect>,
    checkboxes: Vec<ModalCheckbox>,
    last_checkbox_areas: Vec<(usize, Rect)>,
    /// Whether to mask input with asterisks (password mode).
    is_password: bool,
    /// A list under the input that follows the typed text.
    suggestions: Option<Suggestions>,
}

impl InputModal {
    /// Create a new input modal window
    pub fn new(title: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            prompt: prompt.into(),
            input_handler: TextInputHandler::new(),
            focus: FocusArea::Input,
            selected_button: 0, // OK button selected by default
            last_buttons_area: None,
            last_modal_area: None,
            last_input_area: None,
            checkboxes: Vec::new(),
            last_checkbox_areas: Vec::new(),
            is_password: false,
            suggestions: None,
        }
    }

    /// Create with default value
    pub fn with_default(
        title: impl Into<String>,
        prompt: impl Into<String>,
        default: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            prompt: prompt.into(),
            input_handler: TextInputHandler::with_default(default),
            focus: FocusArea::Input,
            selected_button: 0, // OK button selected by default
            last_buttons_area: None,
            last_modal_area: None,
            last_input_area: None,
            checkboxes: Vec::new(),
            last_checkbox_areas: Vec::new(),
            is_password: false,
            suggestions: None,
        }
    }

    /// Mask the input field, showing asterisks instead of the typed text
    /// (passphrase / password entry).
    pub fn password(mut self) -> Self {
        self.is_password = true;
        self
    }

    /// Show suggestions from `source` under the input.
    pub fn with_suggestions(mut self, source: Box<dyn Suggest>) -> Self {
        self.set_suggestions(source);
        self
    }

    /// Show suggestions from `source` under the input, for a modal built
    /// elsewhere.
    pub fn set_suggestions(&mut self, source: Box<dyn Suggest>) {
        self.suggestions = Some(Suggestions {
            source,
            list: CompletionList::new(Vec::new())
                .with_max_rows(SUGGESTION_ROWS)
                .below_input(),
        });
        self.refresh_suggestions();
    }

    /// Let the suggestion source take in background work; `true` when the
    /// list changed and the modal needs a redraw.
    pub fn poll_suggestions(&mut self) -> bool {
        let Some(suggestions) = self.suggestions.as_mut() else {
            return false;
        };
        if !suggestions.source.poll() {
            return false;
        }
        self.refresh_suggestions();
        true
    }

    /// Ask the source again for the current text; the best one is selected.
    fn refresh_suggestions(&mut self) {
        if let Some(suggestions) = self.suggestions.as_mut() {
            let items = suggestions.source.suggest(self.input_handler.text());
            suggestions.list.set_items(items);
            suggestions.list.select(0);
        }
    }

    /// The selected suggestion's value, while the list shows any.
    fn selected_suggestion(&self) -> Option<String> {
        self.suggestions
            .as_ref()
            .and_then(|s| s.list.selected_item())
            .map(|item| item.value.clone())
    }

    /// Submit the selected suggestion, else the typed text (an empty field
    /// cancels).
    fn confirm(&self) -> ModalResult<String> {
        if let Some(value) = self.selected_suggestion() {
            return ModalResult::Confirmed(value);
        }
        if self.input_handler.is_empty() {
            ModalResult::Cancelled
        } else {
            ModalResult::Confirmed(self.input_handler.text().to_string())
        }
    }

    /// The keys the suggestion list takes while the input has focus and the
    /// list shows something: `Up`/`Down` move, `Tab` puts the selection in
    /// the field (a directory then lists its contents). `None` for any other
    /// key.
    fn handle_suggestion_key(&mut self, code: KeyCode) -> Option<()> {
        if self.focus != FocusArea::Input {
            return None;
        }
        let suggestions = self.suggestions.as_mut().filter(|s| !s.list.is_empty())?;
        match code {
            KeyCode::Up => suggestions.list.select_up(),
            KeyCode::Down => suggestions.list.select_down(),
            KeyCode::Tab => {
                let value = suggestions.list.selected_item()?.value.clone();
                self.input_handler.set_text(value);
            }
            _ => return None,
        }
        Some(())
    }

    /// Add an optional checkbox to the modal
    pub fn with_checkbox(mut self, label: String) -> Self {
        self.checkboxes.push(ModalCheckbox {
            label,
            checked: false,
            visible_when_primary_checked: false,
        });
        self
    }

    /// Start with the first checkbox checked.
    pub fn checkbox_checked(mut self, checked: bool) -> Self {
        if let Some(c) = self.checkboxes.first_mut() {
            c.checked = checked;
        }
        self
    }

    /// Add a checkbox that only appears when the primary checkbox is checked.
    pub fn with_conditional_checkbox(mut self, label: String) -> Self {
        self.checkboxes.push(ModalCheckbox {
            label,
            checked: false,
            visible_when_primary_checked: true,
        });
        self
    }

    /// Whether the checkbox is checked
    pub fn is_checkbox_checked(&self) -> bool {
        self.checkboxes.first().is_some_and(|c| c.checked)
    }

    /// Whether the secondary conditional checkbox is checked
    pub fn is_secondary_checkbox_checked(&self) -> bool {
        self.checkboxes.get(1).is_some_and(|c| c.checked)
    }

    /// Calculate dynamic modal width and height
    fn calculate_modal_size(&self, screen_width: u16, screen_height: u16) -> (u16, u16) {
        let title_width = termide_ui::str_display_width(&self.title) as u16 + 2;
        let prompt_width = max_line_width(&self.prompt);
        let buttons_width = 21u16; // "[ OK ]    [ Cancel ]"
        let input_width = self.input_handler.text().chars().count() as u16 + 20;
        let suggestion_width = if self.suggestions.is_some() {
            SUGGESTION_WIDTH
        } else {
            0
        };
        let checkbox_width = self
            .checkboxes
            .iter()
            .map(|c| max_line_width(&format!(" [✓] {}", c.label)))
            .max()
            .unwrap_or(0);

        let width = calculate_modal_width(
            [
                title_width,
                prompt_width,
                buttons_width,
                input_width,
                checkbox_width,
                suggestion_width,
            ]
            .into_iter(),
            screen_width,
            ModalWidthConfig {
                wide: self.suggestions.is_some(),
                double_border: true,
            },
        );

        // Calculate height: border + prompt + input(3) + checkbox(0 or 1) + buttons + border
        let prompt_lines = if self.prompt.is_empty() {
            0
        } else {
            self.prompt.lines().count().max(1) as u16
        };
        let checkbox_height = if self.visible_checkbox_indices().is_empty() {
            0
        } else {
            self.visible_checkbox_indices().len() as u16 + 1
        };
        let height = (1 + prompt_lines + 3 + self.suggestion_rows() + checkbox_height + 1 + 1)
            .min(screen_height);

        (width, height)
    }

    fn suggestion_rows(&self) -> u16 {
        if self.suggestions.is_some() {
            SUGGESTION_ROWS as u16
        } else {
            0
        }
    }

    fn visible_checkbox_indices(&self) -> Vec<usize> {
        self.checkboxes
            .iter()
            .enumerate()
            .filter(|(idx, checkbox)| {
                if *idx == 0 {
                    true
                } else {
                    !checkbox.visible_when_primary_checked || self.is_checkbox_checked()
                }
            })
            .map(|(idx, _)| idx)
            .collect()
    }

    fn first_visible_checkbox(&self) -> Option<usize> {
        self.visible_checkbox_indices().into_iter().next()
    }

    fn next_visible_checkbox_after(&self, current: usize) -> Option<usize> {
        let visible = self.visible_checkbox_indices();
        visible
            .iter()
            .position(|idx| *idx == current)
            .and_then(|pos| visible.get(pos + 1).copied())
    }

    fn previous_visible_checkbox_before(&self, current: usize) -> Option<usize> {
        let visible = self.visible_checkbox_indices();
        visible
            .iter()
            .position(|idx| *idx == current)
            .and_then(|pos| {
                pos.checked_sub(1)
                    .and_then(|prev| visible.get(prev).copied())
            })
    }

    /// Move focus to next element
    fn focus_next(&mut self) {
        self.focus = match self.focus {
            FocusArea::Input => {
                if let Some(idx) = self.first_visible_checkbox() {
                    FocusArea::Checkbox(idx)
                } else {
                    FocusArea::Buttons
                }
            }
            FocusArea::Checkbox(current) => self
                .next_visible_checkbox_after(current)
                .map(FocusArea::Checkbox)
                .unwrap_or(FocusArea::Buttons),
            FocusArea::Buttons => FocusArea::Input,
        };
    }

    /// Move focus to previous element
    fn focus_prev(&mut self) {
        self.focus = match self.focus {
            FocusArea::Input => FocusArea::Buttons,
            FocusArea::Checkbox(current) => self
                .previous_visible_checkbox_before(current)
                .map(FocusArea::Checkbox)
                .unwrap_or(FocusArea::Input),
            FocusArea::Buttons => {
                if let Some(idx) = self.visible_checkbox_indices().into_iter().last() {
                    FocusArea::Checkbox(idx)
                } else {
                    FocusArea::Input
                }
            }
        };
    }
}

impl InputModal {
    fn handle_key_inner(
        &mut self,
        chord: termide_core::KeyChord,
    ) -> Result<Option<ModalResult<String>>> {
        let key = chord.raw;
        // Escape always cancels
        if key.code == KeyCode::Esc {
            return Ok(Some(ModalResult::Cancelled));
        }

        if self.handle_suggestion_key(key.code).is_some() {
            return Ok(None);
        }

        // Tab navigation (works from any focus)
        if key.code == KeyCode::Tab {
            self.focus_next();
            return Ok(None);
        }
        if key.code == KeyCode::BackTab {
            self.focus_prev();
            return Ok(None);
        }

        match self.focus {
            FocusArea::Input => {
                // Try common input handling first
                match handle_input_key(&mut self.input_handler, key) {
                    InputKeyResult::Handled | InputKeyResult::TextModified => {
                        return Ok(None);
                    }
                    InputKeyResult::NotHandled => {}
                }

                // Modal-specific handling
                match key.code {
                    KeyCode::Down => {
                        self.focus_next();
                        Ok(None)
                    }
                    KeyCode::Enter => {
                        // Confirm input (or cancel if empty)
                        Ok(Some(self.confirm()))
                    }
                    _ => Ok(None),
                }
            }
            FocusArea::Checkbox(checkbox_idx) => {
                // Space toggles checkbox — must come before handle_input_key which would eat it
                if key.code == KeyCode::Char(' ') {
                    if let Some(checkbox) = self.checkboxes.get_mut(checkbox_idx) {
                        checkbox.checked = !checkbox.checked;
                    }
                    return Ok(None);
                }

                // Handle text input keys for quick typing
                match handle_input_key(&mut self.input_handler, key) {
                    InputKeyResult::Handled | InputKeyResult::TextModified => {
                        self.focus = FocusArea::Input;
                        return Ok(None);
                    }
                    InputKeyResult::NotHandled => {}
                }

                match key.code {
                    KeyCode::Up => {
                        self.focus = self
                            .previous_visible_checkbox_before(checkbox_idx)
                            .map(FocusArea::Checkbox)
                            .unwrap_or(FocusArea::Input);
                        Ok(None)
                    }
                    KeyCode::Down => {
                        self.focus = self
                            .next_visible_checkbox_after(checkbox_idx)
                            .map(FocusArea::Checkbox)
                            .unwrap_or(FocusArea::Buttons);
                        Ok(None)
                    }
                    KeyCode::Enter => Ok(Some(self.confirm())),
                    _ => Ok(None),
                }
            }
            FocusArea::Buttons => {
                // Handle navigation keys first (before input handler steals Left/Right)
                match key.code {
                    KeyCode::Left => {
                        // Move to previous button (wrap around)
                        self.selected_button = if self.selected_button == 0 { 1 } else { 0 };
                        return Ok(None);
                    }
                    KeyCode::Right => {
                        // Move to next button (wrap around)
                        self.selected_button = if self.selected_button == 1 { 0 } else { 1 };
                        return Ok(None);
                    }
                    KeyCode::Up => {
                        self.focus_prev();
                        return Ok(None);
                    }
                    KeyCode::Enter => {
                        // Execute selected button action
                        return if self.selected_button == 0 {
                            // OK button
                            if self.input_handler.is_empty() {
                                Ok(Some(ModalResult::Cancelled))
                            } else {
                                Ok(Some(ModalResult::Confirmed(
                                    self.input_handler.text().to_string(),
                                )))
                            }
                        } else {
                            // Cancel button
                            Ok(Some(ModalResult::Cancelled))
                        };
                    }
                    _ => {}
                }

                // Handle text input keys — typing switches back to input
                match handle_input_key(&mut self.input_handler, key) {
                    InputKeyResult::Handled | InputKeyResult::TextModified => {
                        self.focus = FocusArea::Input;
                        return Ok(None);
                    }
                    InputKeyResult::NotHandled => {}
                }

                Ok(None)
            }
        }
    }
}

impl Modal for InputModal {
    type Result = String;

    fn render(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        // Calculate dynamic dimensions
        let (modal_width, modal_height) = self.calculate_modal_size(area.width, area.height);

        // Create centered area
        let modal_area = centered_rect_with_size(modal_width, modal_height, area);
        self.last_modal_area = Some(modal_area);

        let inner = render_modal_block(modal_area, buf, &self.title, theme);

        // Split into prompt (if not empty), input, checkbox (if present), and buttons
        let prompt_lines = if self.prompt.is_empty() {
            0
        } else {
            self.prompt.lines().count().max(1) as u16
        };

        let mut constraints = Vec::new();
        if prompt_lines > 0 {
            constraints.push(Constraint::Length(prompt_lines)); // Prompt
        }
        constraints.push(Constraint::Length(3)); // Input
        let suggestion_rows = self.suggestion_rows();
        if suggestion_rows > 0 {
            constraints.push(Constraint::Length(suggestion_rows));
        }
        let visible_checkboxes = self.visible_checkbox_indices();
        for _ in &visible_checkboxes {
            constraints.push(Constraint::Length(1));
        }
        if !visible_checkboxes.is_empty() {
            constraints.push(Constraint::Length(1)); // Empty line
        }
        constraints.push(Constraint::Length(1)); // Buttons

        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints(constraints)
            .split(inner);

        let mut chunk_idx = 0;

        // Render prompt if not empty
        if prompt_lines > 0 {
            let prompt = Paragraph::new(self.prompt.clone())
                .alignment(Alignment::Left)
                .style(Style::default().fg(theme.fg));
            prompt.render(chunks[chunk_idx], buf);
            chunk_idx += 1;
        }

        // Render input field with border
        let input_block = Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme.accented_fg));
        let input_inner = input_block.inner(chunks[chunk_idx]);
        input_block.render(chunks[chunk_idx], buf);

        // Save input area for mouse handling
        self.last_input_area = Some(input_inner);

        // Render input content with cursor and selection
        let scroll = self.input_handler.follow_scroll(input_inner.width);
        // In password mode, display asterisks instead of actual characters
        let display_text;
        let text = if self.is_password {
            display_text = "*".repeat(self.input_handler.text().chars().count());
            &display_text
        } else {
            self.input_handler.text()
        };

        render_input_field_scrolled(
            buf,
            input_inner.x,
            input_inner.y,
            input_inner.width,
            text,
            self.input_handler.cursor_pos(),
            self.input_handler.selection_range(),
            self.focus == FocusArea::Input,
            theme,
            scroll,
        );
        chunk_idx += 1;

        if suggestion_rows > 0 {
            if let Some(suggestions) = self.suggestions.as_mut() {
                let colors = ThemeColors::from(theme);
                suggestions.list.render(chunks[chunk_idx], buf, &colors);
            }
            chunk_idx += 1;
        }

        // Render checkbox if present
        self.last_checkbox_areas.clear();
        if !visible_checkboxes.is_empty() {
            for checkbox_idx in visible_checkboxes {
                let checkbox = &self.checkboxes[checkbox_idx];
                let checkbox_char = termide_ui::checkbox_mark(checkbox.checked);
                let checkbox_style = if self.focus == FocusArea::Checkbox(checkbox_idx) {
                    Style::default().fg(theme.accented_fg).bg(theme.bg)
                } else {
                    Style::default().fg(theme.fg).bg(theme.bg)
                };
                let checkbox_text = format!(" [{}] {}", checkbox_char, checkbox.label);
                let paragraph = Paragraph::new(checkbox_text)
                    .style(checkbox_style)
                    .alignment(Alignment::Left);
                paragraph.render(chunks[chunk_idx], buf);
                self.last_checkbox_areas
                    .push((checkbox_idx, chunks[chunk_idx]));
                chunk_idx += 1;
            }
            chunk_idx += 1; // empty line
        } else {
            self.last_checkbox_areas.clear();
        }

        // Render buttons
        let t = i18n::t();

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

        let buttons_paragraph = Paragraph::new(buttons).alignment(Alignment::Center);
        buttons_paragraph.render(chunks[chunk_idx], buf);

        // Save buttons area for mouse handling
        self.last_buttons_area = Some(chunks[chunk_idx]);
    }

    fn handle_key(
        &mut self,
        chord: termide_core::KeyChord,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        let before = self.input_handler.text().to_string();
        let result = self.handle_key_inner(chord)?;
        if result.is_none() && self.input_handler.text() != before {
            self.refresh_suggestions();
        }
        Ok(result)
    }

    fn handle_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        _modal_area: Rect,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        use crossterm::event::{MouseButton, MouseEventKind};

        if let Some(suggestions) = self.suggestions.as_mut() {
            match mouse.kind {
                MouseEventKind::ScrollUp => {
                    suggestions.list.select_up();
                    return Ok(None);
                }
                MouseEventKind::ScrollDown => {
                    suggestions.list.select_down();
                    return Ok(None);
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    if let Some(index) = suggestions.list.hit(mouse.column, mouse.row) {
                        suggestions.list.select(index);
                        self.focus = FocusArea::Input;
                        return Ok(Some(self.confirm()));
                    }
                }
                _ => {}
            }
        }
        // A click beside the modal (and its suggestions) dismisses it, as Esc
        // does.
        if is_click_outside(&mouse, self.last_modal_area) {
            return Ok(Some(ModalResult::Cancelled));
        }

        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                // A press on the input field's box, its border included,
                // places the cursor.
                let frame = field_box(self.last_input_area, true);
                if press_field_box(&mut self.input_handler, self.last_input_area, frame, &mouse) {
                    self.focus = FocusArea::Input;
                    return Ok(None);
                }

                // Check if click is on checkbox
                for (checkbox_idx, checkbox_area) in &self.last_checkbox_areas {
                    if mouse.row >= checkbox_area.y
                        && mouse.row < checkbox_area.y + checkbox_area.height
                        && mouse.column >= checkbox_area.x
                        && mouse.column < checkbox_area.x + checkbox_area.width
                    {
                        self.focus = FocusArea::Checkbox(*checkbox_idx);
                        if let Some(checkbox) = self.checkboxes.get_mut(*checkbox_idx) {
                            checkbox.checked = !checkbox.checked;
                        }
                        return Ok(None);
                    }
                }

                // Check if click is on buttons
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

                let t = i18n::t();
                let button = button_at(buttons_area, &[t.ui_ok(), t.ui_cancel()], mouse.column);
                if button == Some(0) {
                    // OK button clicked
                    self.focus = FocusArea::Buttons;
                    self.selected_button = 0;
                    if self.input_handler.is_empty() {
                        return Ok(Some(ModalResult::Cancelled));
                    } else {
                        return Ok(Some(ModalResult::Confirmed(
                            self.input_handler.text().to_string(),
                        )));
                    }
                } else if button == Some(1) {
                    // Cancel button clicked
                    self.focus = FocusArea::Buttons;
                    self.selected_button = 1;
                    return Ok(Some(ModalResult::Cancelled));
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                // Extend selection during drag on input field, scrolling it
                // along past either edge.
                if let Some(input_area) = self.last_input_area {
                    if mouse.row == input_area.y {
                        let char_pos = field_char_at(&self.input_handler, input_area, mouse.column);
                        self.input_handler.extend_selection_to(char_pos);
                    }
                }
            }
            _ => {}
        }

        Ok(None)
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        self.input_handler.paste(text);
        self.refresh_suggestions();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_in_a_scrolled_field_lands_where_it_points() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let text = "d".repeat(150);
        let mut modal = InputModal::with_default("Title", "Prompt", &text);
        let screen = Rect::new(0, 0, 80, 24);
        modal.render(screen, &mut Buffer::empty(screen), &Theme::default());
        let area = modal.last_input_area.unwrap();
        let scroll = modal.input_handler.scroll();
        assert!(scroll > 0);
        let press = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x + 4,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        };
        modal.handle_mouse(press, screen).unwrap();
        assert_eq!(modal.input_handler.cursor_pos(), scroll + 4);
        modal.render(screen, &mut Buffer::empty(screen), &Theme::default());
        assert_eq!(
            modal.input_handler.scroll(),
            scroll,
            "the field does not jump"
        );
    }

    /// Regression: the buttons' clickable columns were counted in bytes, so in
    /// Russian a click on Cancel's last letters missed it.
    #[test]
    fn buttons_are_clicked_where_they_are_drawn_in_any_language() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let _ru = i18n::use_language_on_this_thread("ru").unwrap();
        let mut modal = InputModal::with_default("Имя", "Введите имя", "a");
        let screen = Rect::new(0, 0, 80, 24);
        let mut buf = Buffer::empty(screen);
        modal.render(screen, &mut buf, &Theme::default());
        let row = modal.last_buttons_area.expect("drawn").y;
        let text: Vec<&str> = (0..80).map(|x| buf[(x, row)].symbol()).collect();
        let column = |of: &str| text.iter().position(|cell| *cell == of).unwrap() as u16;
        let mut click = |column| {
            let press = MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            };
            modal.handle_mouse(press, screen).unwrap()
        };
        let ok_start = column("[");
        let ok_end = column("]");
        let cancel_end = text.iter().rposition(|cell| *cell == "]").unwrap() as u16;
        for x in [ok_start, ok_end] {
            assert!(matches!(click(x), Some(ModalResult::Confirmed(_))), "{x}");
        }
        for x in [ok_end + 5, cancel_end] {
            assert!(matches!(click(x), Some(ModalResult::Cancelled)), "{x}");
        }
        assert!(click(ok_start - 1).is_none());
        assert!(click(ok_end + 1).is_none());
        assert!(click(cancel_end + 1).is_none());
    }

    #[test]
    fn conditional_checkbox_is_hidden_until_primary_is_checked() {
        let mut modal = InputModal::with_default("Copy", "Prompt", "dest")
            .with_checkbox("Create symlink".to_string())
            .with_conditional_checkbox("Use relative target".to_string());

        assert_eq!(modal.visible_checkbox_indices(), vec![0]);
        modal.checkboxes[0].checked = true;
        assert_eq!(modal.visible_checkbox_indices(), vec![0, 1]);
    }

    #[test]
    fn secondary_checkbox_state_is_reported() {
        let mut modal = InputModal::with_default("Copy", "Prompt", "dest")
            .with_checkbox("Create symlink".to_string())
            .with_conditional_checkbox("Use relative target".to_string());

        modal.checkboxes[0].checked = true;
        modal.checkboxes[1].checked = true;
        assert!(modal.is_checkbox_checked());
        assert!(modal.is_secondary_checkbox_checked());
    }

    /// Suggests the words that start with the typed text; `poll` adds one
    /// more word, as a background walk finishing would.
    struct Words {
        words: Vec<&'static str>,
        late: Option<&'static str>,
    }

    impl Suggest for Words {
        fn suggest(&mut self, text: &str) -> Vec<CompletionItem> {
            self.words
                .iter()
                .filter(|w| !text.is_empty() && w.starts_with(text))
                .map(|w| CompletionItem::new(*w))
                .collect()
        }

        fn poll(&mut self) -> bool {
            match self.late.take() {
                Some(word) => {
                    self.words.push(word);
                    true
                }
                None => false,
            }
        }
    }

    fn words_modal() -> InputModal {
        InputModal::new("Open", "").with_suggestions(Box::new(Words {
            words: vec!["src/", "src/main.rs", "Cargo.toml"],
            late: Some("src/lib.rs"),
        }))
    }

    fn press(modal: &mut InputModal, code: KeyCode) -> Option<ModalResult<String>> {
        let key = crossterm::event::KeyEvent::new(code, crossterm::event::KeyModifiers::NONE);
        modal
            .handle_key(termide_core::KeyChord::identity(key))
            .unwrap()
    }

    fn type_text(modal: &mut InputModal, text: &str) {
        for ch in text.chars() {
            press(modal, KeyCode::Char(ch));
        }
    }

    fn confirmed(result: Option<ModalResult<String>>) -> Option<String> {
        match result {
            Some(ModalResult::Confirmed(value)) => Some(value),
            _ => None,
        }
    }

    #[test]
    fn suggestions_follow_the_text_and_enter_takes_the_selected_one() {
        let mut modal = words_modal();
        type_text(&mut modal, "src");
        press(&mut modal, KeyCode::Down);
        assert_eq!(
            confirmed(press(&mut modal, KeyCode::Enter)).as_deref(),
            Some("src/main.rs")
        );
    }

    #[test]
    fn with_nothing_suggested_enter_submits_the_typed_text() {
        let mut modal = words_modal();
        type_text(&mut modal, "https://example.com");
        assert_eq!(
            confirmed(press(&mut modal, KeyCode::Enter)).as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn tab_puts_the_selection_in_the_field_and_asks_again() {
        let mut modal = words_modal();
        type_text(&mut modal, "Ca");
        press(&mut modal, KeyCode::Tab);
        assert_eq!(modal.input_handler.text(), "Cargo.toml");
        assert_eq!(modal.focus, FocusArea::Input, "Tab completed, focus stayed");

        let mut empty = words_modal();
        press(&mut empty, KeyCode::Tab);
        assert_eq!(empty.focus, FocusArea::Buttons, "no list: Tab moves focus");
    }

    #[test]
    fn poll_takes_in_background_results() {
        let mut modal = words_modal();
        type_text(&mut modal, "src/l");
        assert!(modal.selected_suggestion().is_none());
        assert!(modal.poll_suggestions());
        assert_eq!(modal.selected_suggestion().as_deref(), Some("src/lib.rs"));
        assert!(!modal.poll_suggestions(), "nothing new");
    }

    #[test]
    fn the_modal_keeps_its_height_while_the_list_changes() {
        let mut modal = words_modal();
        let empty = modal.calculate_modal_size(120, 40);
        type_text(&mut modal, "s");
        assert_eq!(modal.calculate_modal_size(120, 40), empty);
        assert_eq!(
            empty.1,
            InputModal::new("Open", "").calculate_modal_size(120, 40).1 + SUGGESTION_ROWS as u16
        );
    }
}
