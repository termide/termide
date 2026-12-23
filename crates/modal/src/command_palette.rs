//! Command Palette modal — fuzzy-searchable list of all app commands.

use anyhow::Result;
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{List, ListItem, Widget},
};
use unicode_width::UnicodeWidthStr;

use crate::base::{render_modal_block, render_text_input};
use crate::input_keys::{handle_input_key, InputKeyResult};
use termide_theme::Theme;
use termide_ui::fuzzy::{highlight, rank, Query};
use termide_ui::path_utils::truncate_right;
use termide_ui::ListCursor;

use crate::{
    calculate_modal_width, centered_rect_with_size, Modal, ModalResult, ModalWidthConfig,
    TextInputHandler,
};

/// A single entry in the command palette.
#[derive(Debug, Clone)]
pub struct CommandEntry {
    /// Short command label shown in the list (e.g. "Open Git Status")
    pub label: String,
    /// Category shown dimmed to the right of the label (e.g. "Git")
    pub category: &'static str,
    /// Configured keybinding string (e.g. "Alt+G"), empty if unbound
    pub keybinding: String,
}

/// Columns the selection mark takes before a label.
const PREFIX_W: usize = 2;

/// The least room between a label and the category column.
const LABEL_GAP: usize = 2;

/// Widths of the right-aligned category and keybinding columns, 0 for one
/// no entry fills.
struct Columns {
    category: usize,
    keybinding: usize,
}

impl Columns {
    fn of<'a>(entries: impl Iterator<Item = &'a CommandEntry>) -> Self {
        entries.fold(
            Self {
                category: 0,
                keybinding: 0,
            },
            |columns, entry| Self {
                category: columns.category.max(entry.category.width()),
                keybinding: columns.keybinding.max(entry.keybinding.width()),
            },
        )
    }

    /// What the columns take, each with the two blanks after it.
    fn width(&self) -> usize {
        [self.category, self.keybinding]
            .into_iter()
            .filter(|&width| width > 0)
            .map(|width| width + 2)
            .sum()
    }
}

/// `text` flush right in `width` columns, with two blanks after it. Padded
/// by display width: `format!` counts characters, which wide ones break.
fn column_text(text: &str, width: usize) -> String {
    format!("{}{text}  ", " ".repeat(width.saturating_sub(text.width())))
}

/// Command palette modal with fuzzy filter.
///
/// Returns `ModalResult<usize>` — the index in the **original** (unfiltered)
/// `entries` list of the command the user confirmed.
#[derive(Debug)]
pub struct CommandPaletteModal {
    /// Screen rect of the modal from the last render, for clicks beside it.
    pub(crate) last_modal_area: Option<Rect>,
    entries: Vec<CommandEntry>,
    /// The filter field; edits like any other text field.
    filter: TextInputHandler,
    filtered_indices: Vec<usize>,
    cursor: ListCursor,
    last_list_area: Option<Rect>,
}

/// Maximum number of items visible at once (single-line items).
const MAX_VISIBLE_ITEMS: usize = 12;

/// Height of empty row + filter row + separator above the list.
const FILTER_ROWS: u16 = 3;

impl CommandPaletteModal {
    /// Create a new command palette modal with the given entries.
    pub fn new(entries: Vec<CommandEntry>) -> Self {
        let filtered_indices = (0..entries.len()).collect();
        Self {
            last_modal_area: None,
            entries,
            filter: TextInputHandler::new(),
            filtered_indices,
            cursor: ListCursor::default(),
            last_list_area: None,
        }
    }

    /// Recompute `filtered_indices` from the current filter value: every
    /// entry whose label, category or keybinding matches, best match first.
    fn apply_filter(&mut self) {
        let mut query = Query::fuzzy(self.filter.text());
        self.filtered_indices = rank(
            self.entries
                .iter()
                .map(|e| query.score_any(&[&e.label, e.category, &e.keybinding])),
        );
        self.cursor.reset();
        self.adjust_scroll();
    }

    fn cursor_up(&mut self) {
        if self.cursor.prev() {
            self.adjust_scroll();
        }
    }

    fn cursor_down(&mut self) {
        if self.cursor.next(self.filtered_indices.len()) {
            self.adjust_scroll();
        }
    }

    fn cursor_home(&mut self) {
        self.cursor.selected = 0;
        self.adjust_scroll();
    }

    fn cursor_end(&mut self) {
        self.cursor.selected = self.filtered_indices.len().saturating_sub(1);
        self.adjust_scroll();
    }

    fn cursor_page_up(&mut self) {
        self.cursor.page_up(MAX_VISIBLE_ITEMS);
        self.adjust_scroll();
    }

    fn cursor_page_down(&mut self) {
        self.cursor
            .page_down(MAX_VISIBLE_ITEMS, self.filtered_indices.len());
        self.adjust_scroll();
    }

    fn adjust_scroll(&mut self) {
        self.cursor.ensure_visible(MAX_VISIBLE_ITEMS);
    }

    fn calculate_modal_width(&self, screen_width: u16) -> u16 {
        // Title
        let title_width = termide_i18n::t().help_desc_command_palette().width() as u16 + 4;

        // The widest of each column, as the rows line them up: the longest
        // label may be another entry's than the longest keybinding.
        let columns = Columns::of(self.entries.iter());
        let label_width = self.entries.iter().map(|e| e.label.width()).max();
        let max_entry_width =
            label_width.map_or(50, |label| PREFIX_W + label + LABEL_GAP + columns.width()) as u16;

        let filter_prefix = crate::base::filter_label().width() as u16;

        calculate_modal_width(
            [title_width, max_entry_width, filter_prefix].into_iter(),
            screen_width,
            ModalWidthConfig::wide(),
        )
    }
}

impl Modal for CommandPaletteModal {
    type Result = usize;

    fn render(&mut self, area: Rect, buf: &mut Buffer, theme: &Theme) {
        let modal_width = self.calculate_modal_width(area.width);

        let visible_items = self.filtered_indices.len().min(MAX_VISIBLE_ITEMS);
        let list_height = visible_items as u16;

        // 2 borders + FILTER_ROWS + list rows
        let modal_height = 2 + FILTER_ROWS + list_height.max(1);

        let modal_area = centered_rect_with_size(modal_width, modal_height, area);
        self.last_modal_area = Some(modal_area);
        let inner = render_modal_block(
            modal_area,
            buf,
            termide_i18n::t().help_desc_command_palette(),
            theme,
        );

        // --- Filter input ---
        let filter_label = crate::base::filter_label();
        let label_width = (filter_label.width() as u16).min(inner.width);
        let label_area = Rect {
            x: inner.x,
            y: inner.y + 1,
            width: label_width,
            height: 1,
        };
        ratatui::widgets::Paragraph::new(filter_label.as_str())
            .style(Style::default().fg(theme.fg))
            .render(label_area, buf);
        let field_area = Rect {
            x: inner.x + label_width,
            y: inner.y + 1,
            width: inner.width.saturating_sub(label_width + 1),
            height: 1,
        };
        render_text_input(buf, field_area, &mut self.filter, true, theme);

        // --- Separator ---
        let sep_y = inner.y + 2;
        for x in inner.x..inner.x + inner.width {
            buf[(x, sep_y)]
                .set_symbol("─")
                .set_style(Style::default().fg(theme.accented_bg));
        }

        // --- Command list ---
        let list_area = Rect {
            x: inner.x,
            y: inner.y + FILTER_ROWS,
            width: inner.width,
            height: inner.height.saturating_sub(FILTER_ROWS),
        };

        let mut list_items: Vec<ListItem> = Vec::new();

        // Compute fixed column widths across all filtered entries for right-alignment
        let columns = Columns::of(self.filtered_indices.iter().map(|&i| &self.entries[i]));
        // A label too long for a narrow window is cut, so the category and
        // the keybinding stay in their columns.
        let label_room =
            (list_area.width as usize).saturating_sub(PREFIX_W + LABEL_GAP + columns.width());
        let mut query = Query::fuzzy(self.filter.text());

        for (pos, &entry_idx) in self
            .filtered_indices
            .iter()
            .enumerate()
            .skip(self.cursor.offset)
            .take(MAX_VISIBLE_ITEMS)
        {
            let entry = &self.entries[entry_idx];
            let is_selected = pos == self.cursor.selected;

            let prefix = if is_selected { "▶ " } else { "  " };

            // Styles
            let label_style = if is_selected {
                Style::default()
                    .fg(theme.fg)
                    .bg(theme.bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.fg)
            };
            let category_style = if is_selected {
                Style::default()
                    .fg(theme.accented_fg)
                    .bg(theme.bg)
                    .add_modifier(Modifier::DIM)
            } else {
                Style::default()
                    .fg(theme.accented_fg)
                    .add_modifier(Modifier::DIM)
            };
            let kb_style = if is_selected {
                Style::default()
                    .fg(theme.accented_bg)
                    .bg(theme.bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.accented_bg)
            };

            // Build spans with fixed right-aligned columns
            let label = truncate_right(&entry.label, label_room);
            let gap = label_room.saturating_sub(label.width()) + LABEL_GAP;

            // A command found by its category or keybinding has no hits in
            // the label.
            let positions = query.positions(&entry.label).unwrap_or_default();
            let hit_style = label_style
                .fg(theme.accented_fg)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED);
            let mut spans = vec![Span::styled(prefix, label_style)];
            spans.extend(highlight(&label, &positions, label_style, hit_style));
            spans.push(Span::styled(" ".repeat(gap), label_style));
            if columns.category > 0 {
                let cat_text = column_text(entry.category, columns.category);
                spans.push(Span::styled(cat_text, category_style));
            }
            if columns.keybinding > 0 {
                let kb_text = column_text(&entry.keybinding, columns.keybinding);
                spans.push(Span::styled(kb_text, kb_style));
            }

            list_items.push(ListItem::new(Line::from(spans)));
        }

        if list_items.is_empty() {
            let hint = Line::from(Span::styled(
                format!("  {}", termide_i18n::t().command_palette_no_commands()),
                Style::default()
                    .fg(theme.accented_bg)
                    .add_modifier(Modifier::DIM),
            ));
            list_items.push(ListItem::new(hint));
        }

        let list = List::new(list_items).style(Style::default().bg(theme.bg));
        list.render(list_area, buf);

        self.last_list_area = Some(list_area);
    }

    fn handle_key(
        &mut self,
        chord: termide_core::KeyChord,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        let key = chord.raw;
        match key.code {
            KeyCode::Esc => return Ok(Some(ModalResult::Cancelled)),
            KeyCode::Enter => {
                return Ok(self
                    .filtered_indices
                    .get(self.cursor.selected)
                    .map(|&idx| ModalResult::Confirmed(idx)));
            }
            KeyCode::Up => self.cursor_up(),
            KeyCode::Down => self.cursor_down(),
            KeyCode::PageUp => self.cursor_page_up(),
            KeyCode::PageDown => self.cursor_page_down(),
            // `Home`/`End` belong to the filter field; with `Ctrl` they jump
            // to the first and the last command.
            KeyCode::Home if key.modifiers.contains(KeyModifiers::CONTROL) => self.cursor_home(),
            KeyCode::End if key.modifiers.contains(KeyModifiers::CONTROL) => self.cursor_end(),
            _ => {
                if handle_input_key(&mut self.filter, key) == InputKeyResult::TextModified {
                    self.apply_filter();
                }
            }
        }
        Ok(None)
    }

    fn handle_paste(&mut self, text: &str) -> bool {
        self.filter.paste(text);
        self.apply_filter();
        true
    }

    fn handle_mouse(
        &mut self,
        mouse: MouseEvent,
        _modal_area: Rect,
    ) -> Result<Option<ModalResult<Self::Result>>> {
        use crate::{check_mouse_click_with_item_height, MouseClickResult};

        match mouse.kind {
            MouseEventKind::ScrollUp => {
                for _ in 0..3 {
                    self.cursor_up();
                }
                return Ok(None);
            }
            MouseEventKind::ScrollDown => {
                for _ in 0..3 {
                    self.cursor_down();
                }
                return Ok(None);
            }
            _ => {}
        }

        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return Ok(None);
        }

        match check_mouse_click_with_item_height(
            mouse.column,
            mouse.row,
            None,
            self.last_list_area,
            self.cursor.offset,
            1, // single-line items
        ) {
            MouseClickResult::OutsideModal | MouseClickResult::OutsideList => Ok(None),
            MouseClickResult::OnListItem(clicked_pos) => {
                if clicked_pos < self.filtered_indices.len() {
                    let idx = self.filtered_indices[clicked_pos];
                    self.cursor.selected = clicked_pos;
                    Ok(Some(ModalResult::Confirmed(idx)))
                } else {
                    Ok(None)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyEvent;

    fn entry(label: &str, category: &'static str, keybinding: &str) -> CommandEntry {
        CommandEntry {
            label: label.into(),
            category,
            keybinding: keybinding.into(),
        }
    }

    fn palette() -> CommandPaletteModal {
        CommandPaletteModal::new(vec![
            entry("Open Git Status", "Git", "Alt+G"),
            entry("Toggle Stack", "Layout", "Alt+Backspace"),
            entry("Open Git Log", "Git", "Alt+C"),
            entry("Quit", "App", "Alt+Q"),
        ])
    }

    fn type_text(modal: &mut CommandPaletteModal, text: &str) {
        for ch in text.chars() {
            let key = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE);
            modal
                .handle_key(termide_core::KeyChord::identity(key))
                .unwrap();
        }
    }

    fn labels(modal: &CommandPaletteModal) -> Vec<&str> {
        modal
            .filtered_indices
            .iter()
            .map(|&i| modal.entries[i].label.as_str())
            .collect()
    }

    #[test]
    fn filters_by_subsequence_best_match_first() {
        let mut modal = palette();
        type_text(&mut modal, "gitlog");
        assert_eq!(labels(&modal), ["Open Git Log"]);
    }

    #[test]
    fn matches_category_and_keybinding_too() {
        let mut modal = palette();
        type_text(&mut modal, "layout");
        assert_eq!(labels(&modal), ["Toggle Stack"]);

        let mut modal = palette();
        type_text(&mut modal, "alt+q");
        assert_eq!(labels(&modal)[0], "Quit");
    }

    #[test]
    fn a_new_filter_puts_the_cursor_on_the_best_match() {
        let mut modal = palette();
        modal.cursor_end();
        type_text(&mut modal, "git");
        assert_eq!(modal.cursor.selected, 0);
        assert!(labels(&modal).iter().all(|l| l.contains("Git")));
    }

    #[test]
    fn renders_the_matched_label_graphemes_highlighted() {
        let mut modal = palette();
        type_text(&mut modal, "quit");
        let area = Rect::new(0, 0, 80, 20);
        let mut buf = Buffer::empty(area);
        let theme = Theme::default();
        modal.render(area, &mut buf, &theme);
        let cell = (0..area.height)
            .flat_map(|y| (0..area.width).map(move |x| (x, y)))
            .find(|&(x, y)| buf[(x, y)].symbol() == "Q")
            .map(|(x, y)| buf[(x, y)].clone())
            .expect("the Quit row is drawn");
        assert!(cell.modifier.contains(Modifier::UNDERLINED));
    }

    /// The longest label without the longest keybinding: its own keybinding
    /// once ran off the window and its category out of the column.
    #[test]
    fn every_row_keeps_its_category_and_keybinding_in_their_columns() {
        for width in [120, 50] {
            let mut modal = CommandPaletteModal::new(vec![
                entry(
                    "Open new terminal in current directory",
                    "Terminal",
                    "Alt+T",
                ),
                entry("Toggle Stack", "Layout", "Alt+Backspace"),
                entry("Quit", "アプリ", "Alt+Q"),
            ]);
            let area = Rect::new(0, 0, width, 20);
            let mut buf = Buffer::empty(area);
            modal.render(area, &mut buf, &Theme::default());
            // The column each text ends in.
            let end = |text: &str| {
                (0..area.height)
                    .find_map(|y| {
                        (0..area.width).find_map(|x| {
                            let mut at = x;
                            for ch in text.chars() {
                                let cell = buf.cell((at, y))?;
                                if cell.symbol() != ch.to_string() {
                                    return None;
                                }
                                at += cell.symbol().width() as u16;
                            }
                            Some(at)
                        })
                    })
                    .unwrap_or_else(|| panic!("{text} is not drawn at {width}"))
            };
            assert_eq!(end("Alt+T"), end("Alt+Backspace"));
            assert_eq!(end("Alt+T"), end("Alt+Q"));
            assert_eq!(end("Terminal"), end("Layout"));
            assert_eq!(end("Terminal"), end("アプリ"));
        }
    }

    fn press(modal: &mut CommandPaletteModal, code: KeyCode, modifiers: KeyModifiers) {
        let key = KeyEvent::new(code, modifiers);
        modal
            .handle_key(termide_core::KeyChord::identity(key))
            .unwrap();
    }

    #[test]
    fn the_filter_edits_at_its_cursor_and_refilters() {
        let mut modal = palette();
        type_text(&mut modal, "qit");
        press(&mut modal, KeyCode::Left, KeyModifiers::NONE);
        press(&mut modal, KeyCode::Left, KeyModifiers::NONE);
        type_text(&mut modal, "u");
        assert_eq!(modal.filter.text(), "quit");
        assert_eq!(labels(&modal), ["Quit"]);
    }

    #[test]
    fn a_selection_in_the_filter_is_deleted_as_one() {
        let mut modal = palette();
        type_text(&mut modal, "gitlog");
        press(&mut modal, KeyCode::Left, KeyModifiers::SHIFT);
        press(&mut modal, KeyCode::Left, KeyModifiers::SHIFT);
        press(&mut modal, KeyCode::Left, KeyModifiers::SHIFT);
        press(&mut modal, KeyCode::Backspace, KeyModifiers::NONE);
        assert_eq!(modal.filter.text(), "git");
        assert!(labels(&modal).contains(&"Open Git Status"));
    }

    #[test]
    fn ctrl_v_does_not_type_a_v() {
        let mut modal = palette();
        type_text(&mut modal, "git");
        // A stand-in clipboard, so the user's is never read or written.
        termide_ui::clipboard::use_fake_clipboard("PASTE");
        let clip = "PASTE";
        press(&mut modal, KeyCode::Char('v'), KeyModifiers::CONTROL);
        assert_eq!(modal.filter.text(), format!("git{clip}"));
    }

    #[test]
    fn up_and_down_still_move_the_list_and_ctrl_home_end_jump() {
        let mut modal = palette();
        press(&mut modal, KeyCode::Down, KeyModifiers::NONE);
        assert_eq!(modal.cursor.selected, 1);
        press(&mut modal, KeyCode::End, KeyModifiers::CONTROL);
        assert_eq!(modal.cursor.selected, 3);
        press(&mut modal, KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(modal.cursor.selected, 2);
        press(&mut modal, KeyCode::Home, KeyModifiers::CONTROL);
        assert_eq!(modal.cursor.selected, 0);
    }

    #[test]
    fn a_bracketed_paste_lands_in_the_filter() {
        let mut modal = palette();
        assert!(modal.handle_paste("quit"));
        assert_eq!(labels(&modal), ["Quit"]);
    }
}
