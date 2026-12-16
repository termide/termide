//! Incremental find-bar search over the rendered document.

use termide_core::PanelEvent;
use termide_modal::{FindBar, FindBarAction, FindBarBtn, FindBarConfig, FindField};

use super::{Pos, Viewer};
use termide_richtext::Join;
use termide_ui::text_utils::{display_to_char_col, find_in_line, slice_chars};

impl Viewer {
    pub fn open_find(&mut self) {
        let mut bar = FindBar::new(FindBarConfig {
            fields: vec![FindField::Find],
            // Same button order as the editor: [Aa] Case, ◄ Prev, Next ►.
            buttons: vec![FindBarBtn::Case, FindBarBtn::Prev, FindBarBtn::Next],
        });
        // Seed the Find field from a single-line selection (the common
        // "Ctrl+F searches the current selection" behavior).
        let seed = self.selection().and_then(|(s, e)| {
            (s.0 == e.0 && s != e).then(|| slice_chars(&self.line_text(s.0), s.1, e.1))
        });
        if let Some(text) = seed {
            bar.set_text(FindField::Find, text);
        }
        bar.focus_first();
        self.find_bar = Some(bar);
        self.clear_matches();
        self.match_idx = 0;
        self.run_search();
    }

    pub fn close_find(&mut self) {
        self.find_bar = None;
        self.clear_matches();
    }

    /// Re-run the search and jump to the first match at/after the cursor.
    pub fn run_search(&mut self) {
        let Some(bar) = self.find_bar.as_ref() else {
            return;
        };
        let query = bar.find_text().to_string();
        let ci = !bar.case_sensitive();
        self.clear_matches();
        self.match_idx = 0;
        if query.is_empty() {
            if let Some(bar) = self.find_bar.as_mut() {
                bar.clear_match_info();
            }
            return;
        }
        let len = query.chars().count();
        // Search each paragraph as one text, rows wrapped from one line
        // joined back as a copy joins them, so a phrase cut by the wrap is
        // found whatever the panel's width.
        let mut text = String::new();
        let mut at: Vec<Pos> = Vec::new();
        for line in 0..self.line_count() {
            let row = self.line_text(line);
            let copy = self.doc.copy.get(line).copied().unwrap_or_default();
            let skip = match copy.join {
                Join::Break => {
                    self.search_paragraph(&text, &at, &query, len, ci);
                    text.clear();
                    at.clear();
                    0
                }
                Join::Space => {
                    while text.ends_with(char::is_whitespace) {
                        text.pop();
                        at.pop();
                    }
                    // The space the row was wrapped at is drawn nowhere: it
                    // stands just past the end of the row above.
                    let end = at.last().map_or((line, 0), |&(l, c)| (l, c + 1));
                    text.push(' ');
                    at.push(end);
                    display_to_char_col(&row, copy.lead)
                }
                Join::Glued => display_to_char_col(&row, copy.lead),
            };
            for (col, ch) in row.chars().enumerate().skip(skip) {
                text.push(ch);
                at.push((line, col));
            }
        }
        self.search_paragraph(&text, &at, &query, len, ci);
        // Overlapping matches across a wrap can leave a span before the one
        // above it; drawing finds each row's spans by binary search.
        self.match_spans.sort_unstable();
        // Prefer the first match at/after the current cursor.
        if let Some(idx) = self.matches.iter().position(|&m| m >= self.cursor) {
            self.match_idx = idx;
        }
        if let Some(bar) = self.find_bar.as_mut() {
            if self.matches.is_empty() {
                bar.set_match_info(0, 0);
            } else {
                bar.set_match_info(self.match_idx + 1, self.matches.len());
            }
        }
        self.jump_to_current_match();
    }

    /// Record the matches of `query` (`len` characters) in one paragraph's
    /// `text`, whose characters are drawn at `at`: each match's start, and
    /// the part of it on each row it covers.
    fn search_paragraph(&mut self, text: &str, at: &[Pos], query: &str, len: usize, ci: bool) {
        for start in find_in_line(text, query, ci) {
            self.matches.push(at[start]);
            for &(line, col) in &at[start..start + len] {
                match self.match_spans.last_mut() {
                    Some(span) if span.0 == line && span.2 == col => span.2 = col + 1,
                    _ => self.match_spans.push((line, col, col + 1)),
                }
            }
        }
    }

    /// Forget the matches, as when the content changes.
    pub fn clear_matches(&mut self) {
        self.matches.clear();
        self.match_spans.clear();
    }

    pub fn step_match(&mut self, forward: bool) {
        if self.matches.is_empty() {
            return;
        }
        let n = self.matches.len();
        self.match_idx = if forward {
            (self.match_idx + 1) % n
        } else {
            (self.match_idx + n - 1) % n
        };
        if let Some(bar) = self.find_bar.as_mut() {
            bar.set_match_info(self.match_idx + 1, n);
        }
        self.jump_to_current_match();
    }

    fn jump_to_current_match(&mut self) {
        if let Some(&(line, col)) = self.matches.get(self.match_idx) {
            self.anchor = None;
            self.cursor = (line, col);
            self.clamp_cursor();
            self.ensure_cursor_visible();
        }
    }

    pub fn handle_find_action(&mut self, action: FindBarAction) -> Vec<PanelEvent> {
        match action {
            FindBarAction::QueryChanged | FindBarAction::Refresh => self.run_search(),
            FindBarAction::Next | FindBarAction::Submit => self.step_match(true),
            FindBarAction::Previous => self.step_match(false),
            FindBarAction::Close => self.close_find(),
            _ => {}
        }
        vec![PanelEvent::NeedsRedraw]
    }
}
