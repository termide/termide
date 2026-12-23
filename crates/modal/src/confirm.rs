//! Confirmation modal (Yes/No dialog).

use anyhow::Result;
use crossterm::event::KeyCode;
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Paragraph, Widget},
};
use unicode_width::UnicodeWidthStr;

use termide_config::constants::MODAL_BUTTON_SPACING;
use termide_i18n as i18n;
use termide_theme::Theme;

use crate::{
    base::{button_style, render_modal_block},
    calculate_modal_width, centered_rect_with_size, is_click_outside, max_line_width, Modal,
    ModalResult, ModalWidthConfig,
};

/// Confirmation modal window (Yes/No)
#[derive(Debug)]
pub struct ConfirmModal {
    title: String,
    message: String,
    selected: bool, // true = Yes, false = No
    /// Screen rect of the modal from the last render, for clicks beside it.
    last_modal_area: Option<Rect>,
    last_buttons_area: Option<Rect>,
}

impl ConfirmModal {
    /// Create a new confirmation modal window
    pub fn new(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            selected: true, // Default is Yes
            last_modal_area: None,
            last_buttons_area: None,
        }
    }

    /// Start with "No" focused instead of "Yes".
    ///
    /// For an answer that loses something for good or runs a project's own
    /// code, the safe answer should be the one a stray Enter picks. The
    /// question goes into the message, not the title: the title is one
    /// line and cuts a long name.
    pub fn defaulting_to_no(mut self) -> Self {
        self.selected = false;
        self
    }

    /// The message the modal asks about.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Calculate dynamic modal width based on content
    fn calculate_modal_width(&self, screen_width: u16) -> u16 {
        let title_width = self.title.width() as u16 + 2;
        let message_width = max_line_width(&self.message);
        let t = i18n::t();
        // "[ Yes ]    [ No ]", as long as the language makes it.
        let buttons_width =
            (t.ui_yes().width() + t.ui_no().width() + 8) as u16 + MODAL_BUTTON_SPACING;

        calculate_modal_width(
            [title_width, message_width, buttons_width].into_iter(),
            screen_width,
            ModalWidthConfig::default(),
        )
    }
}

impl Modal for ConfirmModal {
    type Result = bool;

    fn render(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        // Calculate required height based on content:
        // 1 (top border) + N (message lines) + 1 (empty) + 1 (buttons) + 1 (bottom border) = N + 4
        let message_lines = self.message.lines().count().max(1);
        let modal_height = (message_lines + 4) as u16;

        // Calculate dynamic width based on content
        let modal_width = self.calculate_modal_width(area.width);

        // Create centered area with calculated dimensions
        let modal_area = centered_rect_with_size(modal_width, modal_height, area);
        self.last_modal_area = Some(modal_area);

        let inner = render_modal_block(modal_area, buf, &self.title, theme);

        // Split into: message, empty line, buttons
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(message_lines as u16), // Message
                Constraint::Length(1),                    // Empty line
                Constraint::Length(1),                    // Buttons
            ])
            .split(inner);

        // Render message
        let message = Paragraph::new(self.message.clone())
            .alignment(Alignment::Center)
            .style(Style::default().fg(theme.fg));
        message.render(chunks[0], buf);

        // Render buttons
        let t = i18n::t();

        let yes_style = button_style(self.selected, theme);
        let no_style = button_style(!self.selected, theme);

        let buttons = Line::from(vec![
            Span::styled(format!("[ {} ]", t.ui_yes()), yes_style),
            Span::raw("    "),
            Span::styled(format!("[ {} ]", t.ui_no()), no_style),
        ]);

        crate::base::render_centered_line(&buttons, chunks[2], buf);

        // Save buttons area for mouse handling
        self.last_buttons_area = Some(chunks[2]);
    }

    fn handle_key(
        &mut self,
        chord: termide_core::KeyChord,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        // No text input here: letter keys are shortcuts, matched on the
        // layout-normalized form so they work on a Cyrillic layout too.
        let key = chord.canonical;
        match key.code {
            KeyCode::Left | KeyCode::Right | KeyCode::Tab => {
                self.selected = !self.selected;
                Ok(None)
            }
            KeyCode::Enter => Ok(Some(ModalResult::Confirmed(self.selected))),
            KeyCode::Esc => Ok(Some(ModalResult::Cancelled)),
            KeyCode::Char('y') | KeyCode::Char('Y') => Ok(Some(ModalResult::Confirmed(true))),
            KeyCode::Char('n') | KeyCode::Char('N') => Ok(Some(ModalResult::Confirmed(false))),
            _ => Ok(None),
        }
    }

    fn handle_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        _modal_area: Rect,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        use crossterm::event::MouseEventKind;

        // A click beside the modal answers nothing, as Esc does.
        if is_click_outside(&mouse, self.last_modal_area) {
            return Ok(Some(ModalResult::Cancelled));
        }

        // Only handle left button press
        if mouse.kind != MouseEventKind::Down(crossterm::event::MouseButton::Left) {
            return Ok(None);
        }

        // Check if we have stored buttons area
        let Some(buttons_area) = self.last_buttons_area else {
            return Ok(None);
        };

        // Check if click is within buttons area
        if mouse.row < buttons_area.y
            || mouse.row >= buttons_area.y + buttons_area.height
            || mouse.column < buttons_area.x
            || mouse.column >= buttons_area.x + buttons_area.width
        {
            return Ok(None);
        }

        // Calculate button positions
        // Buttons are centered: "[ Yes ]    [ No ]"
        let t = i18n::t();
        let yes_text = format!("[ {} ]", t.ui_yes());
        let no_text = format!("[ {} ]", t.ui_no());
        let total_text_width = yes_text.width() + MODAL_BUTTON_SPACING as usize + no_text.width();

        let start_col =
            buttons_area.x + (buttons_area.width.saturating_sub(total_text_width as u16)) / 2;
        let yes_end = start_col + yes_text.width() as u16;
        let no_start = yes_end + MODAL_BUTTON_SPACING;
        let no_end = no_start + no_text.width() as u16;

        // Determine which button was clicked
        if mouse.column >= start_col && mouse.column < yes_end {
            // Yes button clicked
            self.selected = true;
            Ok(Some(ModalResult::Confirmed(true)))
        } else if mouse.column >= no_start && mouse.column < no_end {
            // No button clicked
            self.selected = false;
            Ok(Some(ModalResult::Confirmed(false)))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEvent, KeyModifiers};
    use termide_core::KeyChord;

    fn press(modal: &mut ConfirmModal, code: KeyCode) -> Option<ModalResult<bool>> {
        modal
            .handle_key(KeyChord::identity(KeyEvent::new(code, KeyModifiers::NONE)))
            .unwrap()
    }

    #[test]
    fn yes_and_no_keys_answer_on_a_cyrillic_layout_too() {
        let typed = |c: char| {
            KeyChord::new(
                KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE),
                &termide_core::KeyNormalizer::default(),
            )
        };
        // `н` and `т` sit where `y` and `n` do on a Russian layout.
        let mut modal = ConfirmModal::new("Delete", "Sure?");
        assert!(matches!(
            modal.handle_key(typed('н')).unwrap(),
            Some(ModalResult::Confirmed(true))
        ));
        assert!(matches!(
            modal.handle_key(typed('т')).unwrap(),
            Some(ModalResult::Confirmed(false))
        ));
    }

    #[test]
    fn confirmation_defaults_to_yes() {
        let mut modal = ConfirmModal::new("Confirm", "Proceed?");
        assert!(matches!(
            press(&mut modal, KeyCode::Enter),
            Some(ModalResult::Confirmed(true))
        ));
    }

    /// Delete prompts opt into "No" so a stray Enter cannot wipe files.
    #[test]
    fn defaulting_to_no_answers_no_on_enter() {
        let mut modal = ConfirmModal::new("Confirm", "Delete?").defaulting_to_no();
        assert!(matches!(
            press(&mut modal, KeyCode::Enter),
            Some(ModalResult::Confirmed(false))
        ));
    }

    /// The default only moves the starting focus; navigation still works.
    #[test]
    fn defaulting_to_no_still_allows_choosing_yes() {
        let mut modal = ConfirmModal::new("Confirm", "Delete?").defaulting_to_no();
        assert!(press(&mut modal, KeyCode::Left).is_none());
        assert!(matches!(
            press(&mut modal, KeyCode::Enter),
            Some(ModalResult::Confirmed(true))
        ));
    }
}
