//! The find bar over the conversation (`Ctrl+F`): every match in what was
//! said, thought and run, folded or not. On a fresh session's banner the key
//! searches the sessions instead (see [`crate::session_search`]).
//!
//! The bar takes the prompt's place at the bottom, and what is typed there
//! waits, out of sight, for the search to end. `Enter`, `F3` and the bar's
//! buttons go from match to match, unfolding the block of the one gone to for
//! as long as the search is on it. `Tab` moves the keys between the bar and the
//! conversation, `Ctrl+F` brings them back to the bar, and `Esc` closes it,
//! leaving the view on the match. Whatever goes to the prompt meanwhile — a
//! character typed over the conversation, a paste, a snippet — closes it too:
//! the keys are never in a prompt out of sight.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEventKind};
use regex::{Regex, RegexBuilder};
use termide_modal::{FindBar, FindBarAction, FindBarBtn, FindBarConfig, FindField};

use super::*;
use crate::transcript::Hit;

pub(crate) struct ConversationFind {
    bar: FindBar,
    /// The keys go to the bar, not to the conversation.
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
            let mut bar = self.last_find.take().unwrap_or_else(|| {
                FindBar::new(FindBarConfig {
                    fields: vec![FindField::Find],
                    buttons: vec![
                        FindBarBtn::Case,
                        FindBarBtn::Regex,
                        FindBarBtn::Prev,
                        FindBarBtn::Next,
                    ],
                })
            });
            bar.focus_first();
            // The last query comes back selected, for typing to replace it.
            // Its matches are lit, and the view stays until one is gone to.
            bar.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
            let pattern = pattern_of(&bar);
            self.find = Some(ConversationFind {
                bar,
                typing: true,
                from: self.transcript.item_at_line(self.top).unwrap_or(0),
            });
            self.transcript.search(pattern);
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
        let Some(find) = self.find.take() else {
            return;
        };
        self.last_find = Some(find.bar);
        // The prompt coming back may be taller than the bar.
        let rows = self.top..self.top + self.viewport_height();
        let hits = self.transcript.hits_on(rows);
        self.keep_line = hits.iter().find(|hit| hit.current).map(|hit| hit.line);
        self.transcript.end_search();
        // Left on the newest line, the view follows it again.
        self.follow |= self.top >= self.max_top();
    }

    /// Bring the prompt, and the keys to it, back in place of the find bar,
    /// if it is open.
    pub(crate) fn show_prompt(&mut self) {
        if self.find.is_some() {
            self.close_find();
            self.chat_focus = false;
        }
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
        let hit = match &self.find {
            // On none yet: the first from where the search was opened.
            Some(find) if forward && self.transcript.current_hit().is_none() => {
                self.transcript.hit_from(find.from)
            }
            _ => self.transcript.hit_beside(forward),
        };
        if let Some(hit) = hit {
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
            FindBarAction::Close => self.show_prompt(),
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
            // A question asked, or a list open, has the first claim to these.
            let free =
                self.pending.is_none() && self.completion.is_none() && self.rewind_picker.is_none();
            match shortcut.code {
                KeyCode::Esc if free => self.show_prompt(),
                KeyCode::Tab | KeyCode::BackTab if free => self.focus_find(true),
                _ => return None,
            }
            return Some(vec![PanelEvent::NeedsRedraw]);
        }
        // The query is typed: the bar takes the raw key.
        let key = chord.raw;
        let page = (self.viewport_height() as i32 - 1).max(1);
        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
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
    /// started there. A press elsewhere takes the keys to the conversation.
    pub(crate) fn find_mouse(&mut self, event: MouseEvent) -> Option<Vec<PanelEvent>> {
        let find = self.find.as_mut()?;
        if !find.bar.mouse_hits(event) {
            if matches!(event.kind, MouseEventKind::Down(MouseButton::Left)) {
                find.typing = false;
                self.chat_focus = true;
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

    /// The rows the bar takes in the prompt's place, while it is open.
    pub(crate) fn find_rows(&mut self) -> Option<u16> {
        // A session switched to its banner has nothing to search.
        if self.find.is_some() && self.banner_shown() {
            self.close_find();
        }
        self.find.as_ref().map(|find| find.bar.height())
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
