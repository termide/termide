//! The find bar over the conversation (`Ctrl+F`): every match in what was
//! said, thought and run, folded or not. On a fresh session's banner the key
//! searches the sessions instead (see [`crate::session_search`]).
//!
//! The bar docks at the bottom, as in every panel, and what is typed in the
//! prompt waits above it. `Enter`, `F3` and the bar's buttons go from match to
//! match, unfolding the block of the one gone to for as long as the search is
//! on it. `Tab` moves the keys on from the bar to the conversation and from
//! there to the prompt and back, `Ctrl+F` brings them back at once, and `Esc`
//! closes the bar, leaving the view on the match.

use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use regex::{Regex, RegexBuilder};
use termide_modal::{FindBar, FindBarAction, FindBarBtn, FindBarConfig, FindField};

use super::*;
use crate::transcript::Hit;

pub(crate) struct ConversationFind {
    bar: FindBar,
    /// The keys go to the bar, not to the conversation or the prompt.
    typing: bool,
    /// The block at the top of the view when the search was opened: it goes
    /// from there to the first match below.
    from: usize,
}

impl AgentPanel {
    /// Whether the find bar has the keyboard.
    pub(crate) fn find_typing(&self) -> bool {
        self.find.as_ref().is_some_and(|find| find.typing)
    }

    /// Open the find bar, or bring the keys back to it. `false` when there is
    /// no conversation to search.
    fn open_find(&mut self) -> bool {
        if self.banner_shown() {
            return false;
        }
        self.completion = None;
        self.rewind_picker = None;
        if self.find.is_none() {
            let mut bar = FindBar::new(FindBarConfig {
                fields: vec![FindField::Find],
                buttons: vec![
                    FindBarBtn::Case,
                    FindBarBtn::Regex,
                    FindBarBtn::Prev,
                    FindBarBtn::Next,
                ],
            });
            bar.focus_first();
            self.find = Some(ConversationFind {
                bar,
                typing: true,
                from: self.transcript.item_at_line(self.top).unwrap_or(0),
            });
            self.transcript.search(None);
        }
        if let Some(find) = &mut self.find {
            find.bar.focus_field(FindField::Find);
        }
        self.focus_find(true);
        true
    }

    /// Give the bar the keys, or take them away.
    pub(crate) fn focus_find(&mut self, typing: bool) {
        if let Some(find) = &mut self.find {
            find.typing = typing;
        }
    }

    /// Close the find bar. The view stays where the search left it.
    pub(crate) fn close_find(&mut self) {
        if self.find.take().is_none() {
            return;
        }
        self.transcript.end_search();
        // Left on the newest line, the view follows it again.
        self.follow |= self.top >= self.max_top();
    }

    /// Look for what the bar holds now, from where the search was opened.
    fn rerun_find(&mut self) {
        let Some(find) = &self.find else {
            return;
        };
        let (pattern, from) = (pattern_of(&find.bar), find.from);
        self.transcript.search(pattern);
        match self.transcript.hit_from(from) {
            Some(hit) => self.show_hit(hit),
            None => self.transcript.reveal(None),
        }
    }

    fn step_find(&mut self, forward: bool) {
        if let Some(hit) = self.transcript.hit_beside(forward) {
            self.show_hit(hit);
        }
    }

    /// Go to `hit`: its block unfolds, is the one selected in the chat, and
    /// the view moves only when the match is out of it.
    fn show_hit(&mut self, hit: Hit) {
        self.selected = hit.item;
        let Some(line) = self.transcript.go_to_hit(hit) else {
            return;
        };
        self.follow = false;
        let height = self.viewport_height();
        if line < self.top || line >= self.top + height {
            // A third down, with what leads to it above.
            self.top = line.saturating_sub(height / 3);
        }
        self.top = self.top.min(self.max_top());
    }

    /// Act on what the bar asked for, by key or by mouse.
    fn find_action(&mut self, action: FindBarAction) {
        match action {
            FindBarAction::QueryChanged | FindBarAction::Refresh => self.rerun_find(),
            FindBarAction::Submit | FindBarAction::Next => self.step_find(true),
            FindBarAction::Previous => self.step_find(false),
            FindBarAction::Close => self.close_find(),
            // The conversation is only read.
            FindBarAction::Replace | FindBarAction::ReplaceAll | FindBarAction::SelectAll => {}
        }
    }

    /// The search's part of a key: `None` leaves it to the panel.
    pub(crate) fn find_key(&mut self, chord: KeyChord) -> Option<Vec<PanelEvent>> {
        let shortcut = chord.canonical;
        if shortcut.code == KeyCode::Char('f') && shortcut.modifiers == KeyModifiers::CONTROL {
            return self.open_find().then(|| vec![PanelEvent::NeedsRedraw]);
        }
        let find = self.find.as_mut()?;
        if !find.typing {
            // A question asked, or a list open, has the first claim to Esc.
            let free =
                self.pending.is_none() && self.completion.is_none() && self.rewind_picker.is_none();
            if free && shortcut.code == KeyCode::Esc {
                self.close_find();
                return Some(vec![PanelEvent::NeedsRedraw]);
            }
            return None;
        }
        // The query is typed: the bar takes the raw key.
        let key = chord.raw;
        let page = (self.viewport_height() as i32 - 1).max(1);
        match key.code {
            KeyCode::Tab => {
                self.focus_find(false);
                self.chat_focus = true;
                self.selected = self
                    .transcript
                    .current_hit()
                    .map(|hit| hit.item)
                    .or_else(|| self.transcript.item_at_line(self.top))
                    .and_then(|index| self.transcript.selectable_near(index))
                    .unwrap_or(0);
            }
            KeyCode::BackTab => {
                self.focus_find(false);
                self.chat_focus = false;
            }
            KeyCode::F(3) => self.step_find(!key.modifiers.contains(KeyModifiers::SHIFT)),
            KeyCode::PageUp => self.scroll_by(-page),
            KeyCode::PageDown => self.scroll_by(page),
            _ => {
                let action = self.find.as_mut()?.bar.handle_key(key);
                if let Some(action) = action {
                    self.find_action(action);
                }
            }
        }
        Some(vec![PanelEvent::NeedsRedraw])
    }

    /// The search's part of a mouse event: a press on the bar and a drag
    /// started there. A press elsewhere takes the keys from it.
    pub(crate) fn find_mouse(&mut self, event: MouseEvent) -> Option<Vec<PanelEvent>> {
        let find = self.find.as_mut()?;
        if !find.bar.mouse_hits(event) {
            if matches!(event.kind, MouseEventKind::Down(MouseButton::Left)) {
                find.typing = false;
            }
            return None;
        }
        find.typing = true;
        if let Some(action) = find.bar.handle_mouse(event) {
            self.find_action(action);
        }
        Some(vec![PanelEvent::NeedsRedraw])
    }

    /// While the bar has the keyboard, the clipboard commands and a terminal
    /// paste edit its field. `None` leaves the command to the panel, a copy
    /// with nothing selected in the bar too.
    pub(crate) fn find_clipboard(&mut self, cmd: &PanelCommand<'_>) -> Option<CommandResult> {
        let bar = &mut self.find.as_mut().filter(|find| find.typing)?.bar;
        let action = match cmd {
            PanelCommand::Copy => {
                return bar.copy_selection().then_some(CommandResult::Handled(true))
            }
            PanelCommand::Cut => bar.cut_selection(),
            PanelCommand::Paste => bar.paste_clipboard(),
            PanelCommand::PasteText { text } => bar.paste(text),
            _ => return None,
        };
        if let Some(action) = action {
            self.find_action(action);
        }
        Some(match cmd {
            PanelCommand::PasteText { .. } => CommandResult::NeedsRedraw(true),
            _ => CommandResult::Handled(true),
        })
    }

    /// Set the bar's rows at the bottom of `area` aside: what is left for the
    /// panel, and the bar's own.
    pub(crate) fn split_find(&mut self, area: Rect) -> (Rect, Option<Rect>) {
        // A session switched to its banner has nothing to search.
        if self.find.is_some() && self.banner_shown() {
            self.close_find();
        }
        let Some(find) = &self.find else {
            return (area, None);
        };
        let rows = find.bar.height().min(area.height);
        let rest = Rect {
            height: area.height - rows,
            ..area
        };
        let bar = Rect {
            y: area.y + rest.height,
            height: rows,
            ..area
        };
        (rest, Some(bar))
    }

    /// Draw the bar, its counter following a conversation still going on.
    pub(crate) fn render_find(&mut self, area: Rect, buf: &mut Buffer, focused: bool) {
        let (Some(find), Some(theme)) = (&mut self.find, &self.theme) else {
            return;
        };
        if find.bar.find_text().is_empty() {
            find.bar.clear_match_info();
        } else {
            let (current, total) = self.transcript.hit_count();
            find.bar.set_match_info(current, total);
        }
        find.bar.render(area, buf, theme, focused && find.typing);
    }
}

/// What `bar` asks for: `None` for nothing typed, or an expression that is
/// not a whole one yet.
fn pattern_of(bar: &FindBar) -> Option<Regex> {
    let query = bar.find_text();
    if query.is_empty() {
        return None;
    }
    let source = if bar.use_regex() {
        query.to_string()
    } else {
        regex::escape(query)
    };
    RegexBuilder::new(&source)
        .case_insensitive(!bar.case_sensitive())
        .multi_line(true)
        .build()
        .ok()
}
