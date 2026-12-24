//! Searching the conversation: every block as it reads unfolded, whether or
//! not it is, with the block of the match one is on shown whole.
//!
//! A match is known by its block and its number there, not by its place on
//! the screen: the text of a block does not change as blocks above it fold,
//! while the rows it is drawn on do.

use std::ops::Range;

use ratatui::text::Line;
use regex::Regex;
use termide_core::ThemeColors;
use termide_richtext::{Join, RowCopy};

use super::rows::{render_item, width_of};
use super::{Item, ItemView, Transcript};

/// A match: its block, and which of the block's matches it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Hit {
    pub item: usize,
    pub nth: usize,
}

/// The part of a match on one flattened line, as a `[start, end)` column
/// range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HitSpan {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// Whether it is the match the search is on.
    pub current: bool,
}

/// A search under way.
#[derive(Default)]
pub(super) struct TextSearch {
    /// The width `items` were read at.
    width: u16,
    pattern: Option<Regex>,
    /// What each block says and how many matches it holds, parallel to the
    /// transcript's; `None` until read, and again once the block changes.
    items: Vec<Option<ItemText>>,
    current: Option<Hit>,
}

struct ItemText {
    text: String,
    hits: usize,
}

impl TextSearch {
    /// Block `index` changed: it is read again.
    pub(super) fn forget(&mut self, index: usize) {
        if let Some(slot) = self.items.get_mut(index) {
            *slot = None;
        }
    }

    /// Block `index` is gone.
    pub(super) fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
        }
    }

    /// Every block is gone.
    pub(super) fn clear(&mut self) {
        self.items.clear();
        self.current = None;
    }

    fn hits_of(&self, index: usize) -> usize {
        self.items
            .get(index)
            .and_then(Option::as_ref)
            .map_or(0, |item| item.hits)
    }
}

/// The matches of `pattern` in `text`; an empty one (`a*`) shows nothing.
fn matches<'a>(pattern: &'a Regex, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
    pattern
        .find_iter(text)
        .map(|found| found.range())
        .filter(|range| !range.is_empty())
}

/// What `lines` say, a line the panel wrapped joined back into one as a copy
/// joins it, so a phrase cut by the wrap is found. With `cells`, the cell
/// each character is drawn at, `(line, start, end)`; one drawn nowhere (a
/// line's end, the space a line wrapped at) takes no columns.
fn read_rows(
    lines: &[Line<'_>],
    copy: &[RowCopy],
    mut cells: Option<&mut Vec<(usize, usize, usize)>>,
) -> String {
    let mut text = String::new();
    for (index, line) in lines.iter().enumerate() {
        let row = copy.get(index).copied().unwrap_or_default();
        if index > 0 {
            if row.join != Join::Glued {
                // The padding the row above ends with.
                let kept = text.trim_end_matches(' ').len();
                if let Some(cells) = cells.as_deref_mut() {
                    let dropped = text[kept..].chars().count();
                    cells.truncate(cells.len() - dropped);
                }
                text.truncate(kept);
            }
            let between = match row.join {
                Join::Break => Some('\n'),
                Join::Space => Some(' '),
                Join::Glued => None,
            };
            if let Some(ch) = between {
                text.push(ch);
                if let Some(cells) = cells.as_deref_mut() {
                    cells.push((index, 0, 0));
                }
            }
        }
        let mut col = 0;
        for ch in line.spans.iter().flat_map(|span| span.content.chars()) {
            let end = col + width_of(ch.encode_utf8(&mut [0; 4]));
            if col >= usize::from(row.lead) {
                text.push(ch);
                if let Some(cells) = cells.as_deref_mut() {
                    cells.push((index, col, end));
                }
            }
            col = end;
        }
    }
    text
}

impl Transcript {
    /// Whether item `index` is shown whole for the match in it.
    pub(super) fn is_revealed(&self, index: usize) -> bool {
        self.revealed == Some(index)
    }

    /// Fold item `index` that a search shows whole. `false` when none does.
    pub(super) fn fold_revealed(&mut self, index: usize) -> bool {
        if !self.is_revealed(index) {
            return false;
        }
        self.revealed = None;
        self.collapsed[index] = true;
        self.pin(index);
        self.invalidate(index);
        true
    }

    /// Show item `index` whole, whatever its fold, and the one shown so
    /// before as it was.
    pub(crate) fn reveal(&mut self, index: Option<usize>) {
        if self.revealed == index {
            return;
        }
        let before = std::mem::replace(&mut self.revealed, index);
        for changed in before.into_iter().chain(index) {
            // Shown otherwise, it still says the same: only its rows go.
            if let Some(slot) = self.cache.get_mut(changed) {
                *slot = None;
            }
            self.mark_dirty(changed);
        }
    }

    /// Search for `pattern` from now on (`None`: nothing yet), on no match.
    pub(crate) fn search(&mut self, pattern: Option<Regex>) {
        let search = self.search.get_or_insert_with(TextSearch::default);
        for item in search.items.iter_mut().flatten() {
            item.hits = pattern
                .as_ref()
                .map_or(0, |pattern| matches(pattern, &item.text).count());
        }
        search.pattern = pattern;
        search.current = None;
        self.read_items();
    }

    /// End the search. The block of the match it was on stays unfolded,
    /// until it is folded by hand.
    pub(crate) fn end_search(&mut self) {
        self.search = None;
    }

    /// Carry on the search `old`, which this transcript replaces, was in.
    pub(crate) fn carry_search(&mut self, old: &mut Transcript) {
        self.revealed = old.revealed;
        self.search = old.search.take().map(|search| TextSearch {
            pattern: search.pattern,
            current: search.current,
            ..TextSearch::default()
        });
    }

    /// Read the blocks that changed since they were last read. Called as the
    /// lines are laid out, so what they say is read at the same width.
    pub(super) fn read_items(&mut self) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        if search.width != self.width {
            search.width = self.width;
            search.items.clear();
        }
        search.items.resize_with(self.items.len(), || None);
        // Nothing is laid out yet, or nothing is looked for.
        if self.width == 0 || search.pattern.is_none() {
            return;
        }
        for (index, slot) in search.items.iter_mut().enumerate() {
            if slot.is_some() {
                continue;
            }
            // A block with nothing to fold is laid out in full already,
            // but for a call, whose output is cut to its first lines.
            let laid_out = self.cache[index]
                .as_ref()
                .filter(|cached| cached.width == self.width)
                .filter(|cached| {
                    self.revealed == Some(index)
                        || (!cached.foldable && !matches!(self.items[index], Item::Tool { .. }))
                });
            let text = match laid_out {
                Some(cached) => read_rows(&cached.lines, &cached.copy, None),
                None => {
                    let full = render_item(
                        &self.items[index],
                        ItemView {
                            pictures: self.picture_layout,
                            ..ItemView::whole(self.fold)
                        },
                        self.width,
                        &ThemeColors::SLOTS,
                        false,
                        &mut None,
                    );
                    read_rows(&full.lines, &full.copy, None)
                }
            };
            let hits = search
                .pattern
                .as_ref()
                .map_or(0, |pattern| matches(pattern, &text).count());
            *slot = Some(ItemText { text, hits });
        }
        // The block one was on may have lost matches, or gone.
        if let Some(hit) = search.current {
            search.current = search.hits_of(hit.item).checked_sub(1).map(|last| Hit {
                nth: hit.nth.min(last),
                ..hit
            });
        }
    }

    /// The match the search is on.
    pub(crate) fn current_hit(&self) -> Option<Hit> {
        self.search.as_ref()?.current
    }

    /// The number of the match the search is on, from 1 (0 on none), and how
    /// many there are.
    pub(crate) fn hit_count(&self) -> (usize, usize) {
        let Some(search) = &self.search else {
            return (0, 0);
        };
        let counts = |to: usize| (0..to).map(|index| search.hits_of(index)).sum::<usize>();
        let current = search
            .current
            .map_or(0, |hit| counts(hit.item) + hit.nth + 1);
        (current, counts(search.items.len()))
    }

    /// The first match in item `index` or below it, else the last above.
    pub(crate) fn hit_from(&self, index: usize) -> Option<Hit> {
        let search = self.search.as_ref()?;
        let count = search.items.len();
        let below = (index.min(count)..count)
            .find(|&item| search.hits_of(item) > 0)
            .map(|item| Hit { item, nth: 0 });
        below.or_else(|| {
            (0..index.min(count)).rev().find_map(|item| {
                let nth = search.hits_of(item).checked_sub(1)?;
                Some(Hit { item, nth })
            })
        })
    }

    /// The match after the current one, or before it, around the ends.
    pub(crate) fn hit_beside(&self, forward: bool) -> Option<Hit> {
        let search = self.search.as_ref()?;
        let count = search.items.len();
        let Some(hit) = search.current else {
            return self.hit_from(if forward { 0 } else { count });
        };
        if forward && hit.nth + 1 < search.hits_of(hit.item) {
            return Some(Hit {
                nth: hit.nth + 1,
                ..hit
            });
        }
        if !forward && hit.nth > 0 {
            return Some(Hit {
                nth: hit.nth - 1,
                ..hit
            });
        }
        // Round to the same block again, when no other has any.
        (1..=count).find_map(|step| {
            let item = if forward {
                (hit.item + step) % count
            } else {
                (hit.item + count - step) % count
            };
            let last = search.hits_of(item).checked_sub(1)?;
            Some(Hit {
                item,
                nth: if forward { 0 } else { last },
            })
        })
    }

    /// Go to `hit`, unfolding its block and folding back the one unfolded
    /// for the match before. Returns the flattened line it starts on.
    pub(crate) fn go_to_hit(&mut self, hit: Hit) -> Option<usize> {
        self.search.as_mut()?.current = Some(hit);
        self.reveal(Some(hit.item));
        self.lines(self.width);
        self.spans_of(hit.item)
            .into_iter()
            .find(|span| span.current)
            .map(|span| span.line)
    }

    /// The matches drawn on the flattened lines `rows`.
    pub(crate) fn hits_on(&self, rows: Range<usize>) -> Vec<HitSpan> {
        if rows.is_empty() || self.search.is_none() {
            return Vec::new();
        }
        // The last block that starts at or above the first row.
        let first = self
            .item_start
            .partition_point(|&start| start <= rows.start)
            .saturating_sub(1);
        (first..self.item_start.len())
            .take_while(|&index| self.item_start[index] < rows.end)
            .flat_map(|index| self.spans_of(index))
            .filter(|span| rows.contains(&span.line))
            .collect()
    }

    /// The matches in item `index` as it is drawn now.
    fn spans_of(&self, index: usize) -> Vec<HitSpan> {
        let Some((search, pattern)) = self
            .search
            .as_ref()
            .and_then(|search| Some((search, search.pattern.as_ref()?)))
        else {
            return Vec::new();
        };
        let (Some(&start), Some(Some(cached))) =
            (self.item_start.get(index), self.cache.get(index))
        else {
            return Vec::new();
        };
        // Folded by hand since, the block no longer shows every match, and
        // the numbers of those it shows say nothing.
        let current = search
            .current
            .filter(|hit| hit.item == index && self.is_revealed(index))
            .map(|hit| hit.nth);
        let mut cells = Vec::new();
        let text = read_rows(&cached.lines, &cached.copy, Some(&mut cells));
        let mut spans: Vec<HitSpan> = Vec::new();
        // Matches come in order, so the characters are counted once.
        let (mut byte, mut at) = (0, 0);
        for (nth, range) in matches(pattern, &text).enumerate() {
            at += text[byte..range.start].chars().count();
            byte = range.start;
            let len = text[range].chars().count();
            for &(line, from, to) in &cells[at..at + len] {
                if from == to {
                    continue;
                }
                let current = current == Some(nth);
                let line = start + line;
                match spans.last_mut() {
                    Some(last)
                        if last.line == line && last.end == from && last.current == current =>
                    {
                        last.end = to;
                    }
                    _ => spans.push(HitSpan {
                        line,
                        start: from,
                        end: to,
                        current,
                    }),
                }
            }
        }
        spans
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transcript::{ToolCall, ToolResultMessage};

    fn user(text: &str) -> Item {
        Item::User {
            text: text.into(),
            at: "12:00:00".into(),
            command: None,
            images: Vec::new(),
        }
    }

    fn test_tool(output: &str) -> Item {
        let call = ToolCall {
            id: "t1".into(),
            name: "shell".into(),
            arguments: serde_json::json!({ "command": "ls" }),
            extra_content: None,
        };
        Item::Tool {
            result: Some(ToolResultMessage::text(&call, output)),
            call,
            live: None,
            at: "12:00:00".into(),
            duration_ms: Some(10),
            waited_ms: None,
            waiting: false,
        }
    }

    fn numbered(n: usize) -> String {
        (1..=n)
            .map(|i| format!("row {i}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn literal(query: &str) -> Option<Regex> {
        Some(Regex::new(&regex::escape(query)).unwrap())
    }

    fn text_of(transcript: &Transcript, span: HitSpan) -> String {
        let line: String = transcript.rendered()[span.line]
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect();
        line.chars()
            .skip(span.start)
            .take(span.end - span.start)
            .collect()
    }

    #[test]
    fn a_match_deep_in_folded_output_unfolds_its_block_and_folds_it_back() {
        let mut transcript = Transcript::default();
        transcript.push(user("look for row 150 here"));
        transcript.push(test_tool(&numbered(200)));
        transcript.push(user("done"));
        let folded = transcript.lines(40).len();

        transcript.search(literal("row 150"));
        assert_eq!(transcript.hit_count(), (0, 2));
        let first = transcript.hit_from(0).unwrap();
        assert_eq!(first, Hit { item: 0, nth: 0 });
        transcript.go_to_hit(first);
        assert_eq!(transcript.line_count(), folded);

        // Past the lines an unfolded call shows on its own.
        let next = transcript.hit_beside(true).unwrap();
        let line = transcript.go_to_hit(next).unwrap();
        assert!(transcript.line_count() > folded + 190);
        assert_eq!(transcript.hit_count(), (2, 2));
        let spans = transcript.hits_on(line..line + 1);
        assert_eq!(spans.len(), 1);
        assert!(spans[0].current);
        assert_eq!(text_of(&transcript, spans[0]), "row 150");

        // Around the end, the block folds back.
        let next = transcript.hit_beside(true).unwrap();
        assert_eq!(next, first);
        transcript.go_to_hit(next);
        assert_eq!(transcript.line_count(), folded);
    }

    #[test]
    fn the_block_found_stays_unfolded_after_the_search_until_folded_by_hand() {
        let mut transcript = Transcript::default();
        transcript.push(test_tool(&numbered(200)));
        let folded = transcript.lines(40).len();
        transcript.search(literal("row 150"));
        let hit = transcript.hit_from(0).unwrap();
        transcript.go_to_hit(hit);
        transcript.end_search();
        assert!(transcript.lines(40).len() > 190);
        assert!(transcript.any_expanded());
        assert!(transcript.toggle_expanded(0));
        assert_eq!(transcript.lines(40).len(), folded);
        // Unfolded by hand it shows what an unfolded call does.
        assert!(transcript.toggle_expanded(0));
        assert!(transcript.lines(40).len() < 100);
    }

    #[test]
    fn a_phrase_cut_by_the_wrap_is_found_in_every_kind_of_block() {
        let phrase = "alpha beta gamma delta epsilon";
        let long = format!("some words before {phrase} and after");
        let mut transcript = Transcript::default();
        transcript.push(user(&long));
        transcript.push(Item::Thinking {
            text: long.clone(),
            streaming: false,
            at: String::new(),
            cost: None,
        });
        transcript.push(test_tool(&long));
        transcript.push(Item::Assistant {
            text: long.clone(),
            streaming: false,
            error: None,
            at: String::new(),
            cost: None,
            run_ms: None,
        });
        transcript.lines(24);
        transcript.search(literal(phrase));
        assert_eq!(transcript.hit_count(), (0, 4));
        for item in 0..4 {
            transcript.go_to_hit(Hit { item, nth: 0 }).unwrap();
            let spans: Vec<_> = transcript
                .hits_on(0..transcript.line_count())
                .into_iter()
                .filter(|span| span.current)
                .collect();
            assert!(spans.len() > 1, "item {item} is wrapped");
            let shown: Vec<_> = spans
                .iter()
                .map(|&span| text_of(&transcript, span).trim().to_string())
                .collect();
            assert_eq!(shown.join(" "), phrase, "item {item}");
        }
    }

    #[test]
    fn what_streams_in_is_counted_and_the_match_one_is_on_stays() {
        let mut transcript = Transcript::default();
        transcript.push(user("needle"));
        transcript.lines(40);
        transcript.search(literal("needle"));
        let hit = transcript.hit_from(0).unwrap();
        transcript.go_to_hit(hit);
        assert_eq!(transcript.hit_count(), (1, 1));
        transcript.stream_answer("a needle");
        transcript.lines(40);
        assert_eq!(transcript.hit_count(), (1, 2));
        transcript.stream_answer(" and a needle");
        transcript.lines(40);
        assert_eq!(transcript.hit_count(), (1, 3));
        assert_eq!(transcript.current_hit(), Some(hit));
    }

    #[test]
    fn wide_characters_are_lit_over_all_their_cells() {
        let mut transcript = Transcript::default();
        transcript.push(user("ab 日本 cd"));
        transcript.lines(40);
        transcript.search(literal("本"));
        let hit = transcript.hit_from(0).unwrap();
        let line = transcript.go_to_hit(hit).unwrap();
        let spans = transcript.hits_on(line..line + 1);
        // After `› `, `ab ` and the two cells of the character before.
        assert_eq!((spans[0].start, spans[0].end), (7, 9));
    }
}
