//! Search and replace operations for the editor.
//!
//! This module provides utilities for searching through text, navigating matches,
//! and performing find-and-replace operations. Both literal and regular-expression
//! matching are supported (`SearchState::use_regex`); in regex mode the
//! replacement string may reference capture groups via `$1` / `${name}`.

use std::borrow::Cow;

use anyhow::Result;
use regex::{Regex, RegexBuilder};
use unicode_segmentation::UnicodeSegmentation;

use termide_buffer::columns::{grapheme_to_byte, trim_line_ending};
use termide_buffer::{Cursor, SearchState, Selection, TextBuffer};

/// Build a regex for `query`, honoring case sensitivity. Returns `None` when
/// the pattern is invalid — callers treat that as "no matches".
fn build_regex(query: &str, case_sensitive: bool) -> Option<Regex> {
    RegexBuilder::new(query)
        .case_insensitive(!case_sensitive)
        .build()
        .ok()
}

/// Perform search through the entire buffer.
///
/// Populates `matches` (start of each hit) and `match_lengths` (grapheme
/// length of each hit, needed because regex matches vary in length).
///
/// Each line is searched without its line ending, so `\s+$` stops before the
/// newline instead of swallowing it, and `foo$` matches on every line.
pub fn perform_search(buffer: &TextBuffer, search: &mut SearchState) {
    search.matches.clear();
    search.match_lengths.clear();

    if search.query.is_empty() {
        return;
    }

    if search.use_regex {
        let Some(re) = build_regex(&search.query, search.case_sensitive) else {
            return;
        };
        for line_idx in 0..buffer.line_count() {
            if let Some(line_cow) = buffer.line_cow(line_idx) {
                let line_text = trim_line_ending(&line_cow);
                let mut columns = Columns::new(line_text);
                for m in re.find_iter(line_text) {
                    // Skip zero-width matches (e.g. `a*` against "") — they
                    // can't be replaced meaningfully and add noise.
                    if m.start() == m.end() {
                        continue;
                    }
                    let column = columns.at(m.start());
                    let len = line_text[m.start()..m.end()].graphemes(true).count();
                    search.matches.push(Cursor {
                        line: line_idx,
                        column,
                    });
                    search.match_lengths.push(len);
                }
            }
        }
        return;
    }

    // Literal search, case-insensitive by folding both sides (see
    // [`CaseFolded`]); match bytes are then mapped back to the line.
    let query = if search.case_sensitive {
        search.query.clone()
    } else {
        CaseFolded::new(&search.query).text
    };
    for line_idx in 0..buffer.line_count() {
        let Some(line_cow) = buffer.line_cow(line_idx) else {
            continue;
        };
        let line_text = trim_line_ending(&line_cow);
        let folded = (!search.case_sensitive).then(|| CaseFolded::new(line_text));
        let haystack = folded.as_ref().map_or(line_text, |f| f.text.as_str());
        let mut columns = Columns::new(line_text);

        let mut byte_col = 0;
        while let Some(byte_pos) = haystack[byte_col..].find(&query) {
            let match_start = byte_col + byte_pos;
            let match_end = match_start + query.len();
            let range = match &folded {
                Some(folded) => folded.original_range(match_start, match_end),
                None => Some((match_start, match_end)),
            };
            if let Some((start, end)) = range {
                // Columns and lengths are in graphemes of the line itself,
                // the unit cursors and deletions use, so `नमस्ते` or `👍🏽`
                // count as the clusters they are.
                search.matches.push(Cursor {
                    line: line_idx,
                    column: columns.at(start),
                });
                search
                    .match_lengths
                    .push(line_text[start..end].graphemes(true).count());
            }
            match haystack[match_start..].chars().next() {
                Some(first_char) => byte_col = match_start + first_char.len_utf8(),
                None => break,
            }
        }
    }
}

/// Grapheme columns of byte offsets in one line, asked in increasing
/// order: one pass over the line serves all its matches, where counting
/// from the line start for each was quadratic in a long line with many.
struct Columns<'a> {
    graphemes: std::iter::Peekable<unicode_segmentation::GraphemeIndices<'a>>,
    column: usize,
}

impl<'a> Columns<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            graphemes: line.grapheme_indices(true).peekable(),
            column: 0,
        }
    }

    /// The column of `byte`: the graphemes that begin before it, so an
    /// offset inside a cluster counts that cluster, as counting the
    /// graphemes of `line[..byte]` does. `byte` must not be less than the
    /// one asked before.
    fn at(&mut self, byte: usize) -> usize {
        while self.graphemes.next_if(|&(start, _)| start < byte).is_some() {
            self.column += 1;
        }
        self.column
    }
}

/// A line folded for case-insensitive comparison, char by char, with where
/// each original char's folding starts.
///
/// Folding can change a char's length: `İ` becomes `i̇` (two chars), `ẞ`
/// becomes `ß` (one byte fewer). Positions found in the folded text are
/// therefore mapped back through `starts` rather than used on the line.
/// Folding is per char, unlike `str::to_lowercase`, so a final `ς` and `σ`
/// fold alike wherever they stand.
struct CaseFolded {
    text: String,
    /// `(folded byte, original byte)` at the start of every original char,
    /// and of the end of both texts.
    starts: Vec<(usize, usize)>,
}

impl CaseFolded {
    fn new(original: &str) -> Self {
        let mut text = String::with_capacity(original.len());
        let mut starts = Vec::with_capacity(original.len() + 1);
        for (byte, c) in original.char_indices() {
            starts.push((text.len(), byte));
            for lower in c.to_lowercase() {
                text.push(if lower == 'ς' { 'σ' } else { lower });
            }
        }
        starts.push((text.len(), original.len()));
        Self { text, starts }
    }

    /// The original byte range of the folded range `start..end`, or `None`
    /// when it begins or ends inside the folding of one char, like the `i`
    /// of `İ`'s `i̇`: that is no match for the original text.
    fn original_range(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        let original = |folded: usize| {
            self.starts
                .binary_search_by_key(&folded, |&(f, _)| f)
                .ok()
                .map(|i| self.starts[i].1)
        };
        Some((original(start)?, original(end)?))
    }
}

/// Get selection for a search match.
///
/// Returns (Selection, end_cursor) for highlighting a match of `match_len`
/// graphemes starting at `match_cursor`.
pub fn get_match_selection(match_cursor: &Cursor, match_len: usize) -> (Selection, Cursor) {
    let end_cursor = Cursor::at(match_cursor.line, match_cursor.column + match_len);
    (Selection::new(*match_cursor, end_cursor), end_cursor)
}

/// Compute the text to insert for a single match.
///
/// In regex mode the matched text is re-run through the pattern so `$1` /
/// `${name}` references in `replace_with` resolve. In literal mode the
/// replacement is returned verbatim (`$` has no special meaning).
pub fn expand_replacement(
    buffer: &TextBuffer,
    match_cursor: &Cursor,
    match_len: usize,
    search: &SearchState,
) -> String {
    let replace_with = search.replace_with.clone().unwrap_or_default();
    if !search.use_regex {
        return replace_with;
    }
    let Some(re) = build_regex(&search.query, search.case_sensitive) else {
        return replace_with;
    };
    let Some(line) = buffer.line_cow(match_cursor.line) else {
        return replace_with;
    };
    let line = trim_line_ending(&line);
    let start = grapheme_to_byte(line, match_cursor.column);
    let end = grapheme_to_byte(line, match_cursor.column + match_len);
    let matched = &line[start..end];
    re.replace(matched, replace_with.as_str()).into_owned()
}

/// Replace result information.
pub struct ReplaceResult {
    pub new_cursor: Cursor,
    pub start_line: usize,
}

/// Replace `match_len` graphemes at `match_cursor` with `replace_text`, as
/// one undo step.
///
/// `replace_text` must already be the final text to insert (see
/// [`expand_replacement`] for regex capture-group expansion).
pub fn replace_at_position(
    buffer: &mut TextBuffer,
    match_cursor: &Cursor,
    match_len: usize,
    replace_text: &str,
) -> Result<ReplaceResult> {
    let end_cursor = Cursor {
        line: match_cursor.line,
        column: match_cursor.column + match_len,
    };

    buffer.begin_undo_group();
    let result = buffer
        .delete_range(match_cursor, &end_cursor)
        .and_then(|()| buffer.insert(match_cursor, replace_text));
    buffer.end_undo_group();

    Ok(ReplaceResult {
        new_cursor: result?,
        start_line: match_cursor.line,
    })
}

/// Replace all matches in `search` as one edit and one undo step.
///
/// The text from the first match to the end of the last is rebuilt with
/// every match replaced and put in place in one go, so the buffer, its undo
/// history, the language server and the syntax tree each see one change
/// however many matches there are. Per-match lengths and regex
/// capture-group expansion are honored, the pattern compiled once. A match
/// overlapping one before it (`aa` in `aaa`) is left alone.
/// Returns the number of replacements made.
pub fn replace_all_matches(buffer: &mut TextBuffer, search: &SearchState) -> Result<usize> {
    // Each match as (start, end) bytes in the rope and its end cursor.
    let mut order: Vec<usize> = (0..search.matches.len()).collect();
    order.sort_by_key(|&i| (search.matches[i].line, search.matches[i].column));
    let rope = buffer.rope();
    let mut spans: Vec<(usize, usize, Cursor)> = Vec::with_capacity(order.len());
    let mut current_line: Option<(usize, Cow<'_, str>, usize)> = None;
    let mut bytes = ByteOffsets::default();
    for &idx in &order {
        let start = search.matches[idx];
        let end = Cursor::at(start.line, start.column + search.match_len_at(idx));
        if current_line.as_ref().map(|(line, ..)| *line) != Some(start.line) {
            let Some(text) = buffer.line_cow(start.line) else {
                continue;
            };
            current_line = Some((start.line, text, rope.line_to_byte(start.line)));
            bytes = ByteOffsets::default();
        }
        let (_, text, line_start) = current_line.as_ref().expect("set above");
        let text = trim_line_ending(text);
        let from = bytes.at(text, start.column);
        let to = bytes.peek(text, end.column);
        spans.push((line_start + from, line_start + to, end));
    }
    let (Some(&(first, ..)), Some(&(_, last, last_cursor))) =
        (spans.first(), spans.iter().max_by_key(|&&(_, end, _)| end))
    else {
        return Ok(0);
    };
    let first_cursor = search.matches[order[0]];

    let regex = if search.use_regex {
        build_regex(&search.query, search.case_sensitive)
    } else {
        None
    };
    let replace_with = search.replace_with.as_deref().unwrap_or_default();
    let old = rope.byte_slice(first..last).to_string();
    let mut new = String::with_capacity(old.len());
    let mut done = first;
    let mut count = 0;
    for &(start, end, _) in &spans {
        if start < done {
            continue;
        }
        new.push_str(&old[done - first..start - first]);
        let matched = &old[start - first..end - first];
        match &regex {
            Some(re) => new.push_str(&re.replace(matched, replace_with)),
            None => new.push_str(replace_with),
        }
        done = end;
        count += 1;
    }
    new.push_str(&old[done - first..]);

    buffer.replace_range(&first_cursor, &last_cursor, &new)?;
    Ok(count)
}

/// Byte offsets of grapheme columns in one line, asked in increasing order:
/// one pass over the line serves all its matches.
#[derive(Default)]
struct ByteOffsets {
    /// Bytes and graphemes passed so far.
    byte: usize,
    column: usize,
}

impl ByteOffsets {
    /// The byte offset of `column` in `line`, as [`grapheme_to_byte`] gives
    /// it, moving on to it. `column` must not be less than the one before.
    fn at(&mut self, line: &str, column: usize) -> usize {
        for grapheme in line[self.byte..].graphemes(true) {
            if self.column >= column {
                break;
            }
            self.byte += grapheme.len();
            self.column += 1;
        }
        self.byte
    }

    /// The byte offset of `column`, without moving on: the end of a match
    /// can lie past the start of the next one.
    fn peek(&self, line: &str, column: usize) -> usize {
        let mut ahead = Self {
            byte: self.byte,
            column: self.column,
        };
        ahead.at(line, column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termide_buffer::TextBuffer;

    fn buf(text: &str) -> TextBuffer {
        let mut b = TextBuffer::new();
        b.insert(&Cursor { line: 0, column: 0 }, text).unwrap();
        b
    }

    #[test]
    fn literal_search_records_lengths() {
        let b = buf("foo bar foo");
        let mut s = SearchState::new("foo".to_string(), true);
        perform_search(&b, &mut s);
        assert_eq!(s.matches.len(), 2);
        assert_eq!(s.match_lengths, vec![3, 3]);
    }

    #[test]
    fn regex_search_varies_lengths() {
        let b = buf("ab abc abcd");
        let mut s = SearchState::new("abc?d?".to_string(), true).with_regex(true);
        perform_search(&b, &mut s);
        // "ab", "abc", "abcd"
        assert_eq!(s.matches.len(), 3);
        assert_eq!(s.match_lengths, vec![2, 3, 4]);
    }

    #[test]
    fn regex_replace_expands_capture_groups() {
        let mut b = buf("get_user(id)");
        let mut s =
            SearchState::new_with_replace(r"get_(\w+)".to_string(), "fetch_$1".to_string(), true)
                .with_regex(true);
        perform_search(&b, &mut s);
        assert_eq!(s.matches.len(), 1);
        replace_all_matches(&mut b, &s).unwrap();
        assert_eq!(b.line_cow(0).unwrap(), "fetch_user(id)");
    }

    #[test]
    fn regex_case_insensitive() {
        let b = buf("FOO foo Foo");
        let mut s = SearchState::new("foo".to_string(), false).with_regex(true);
        perform_search(&b, &mut s);
        assert_eq!(s.matches.len(), 3);
    }

    #[test]
    fn literal_replacement_is_verbatim() {
        let mut b = buf("a.b");
        // In literal mode, '.' matches a literal dot and '$1' is verbatim.
        let mut s = SearchState::new_with_replace(".".to_string(), "$1".to_string(), true);
        perform_search(&b, &mut s);
        assert_eq!(s.matches.len(), 1);
        replace_all_matches(&mut b, &s).unwrap();
        assert_eq!(b.line_cow(0).unwrap(), "a$1b");
    }

    #[test]
    fn literal_match_lengths_count_graphemes() {
        let b = buf("x नमस्ते y 👍🏽 z");
        for query in ["नमस्ते", "👍🏽"] {
            let graphemes = query.graphemes(true).count();
            assert!(graphemes < query.chars().count());
            let mut s = SearchState::new(query.to_string(), true);
            perform_search(&b, &mut s);
            assert_eq!(s.match_lengths, vec![graphemes], "{query}");
        }
    }

    #[test]
    fn literal_replace_keeps_the_text_after_a_cluster_match() {
        for (query, expected) in [("नमस्ते", "x hi y 👍🏽 z"), ("👍🏽", "x नमस्ते y hi z")]
        {
            let mut b = buf("x नमस्ते y 👍🏽 z");
            let mut s = SearchState::new_with_replace(query.to_string(), "hi".to_string(), true);
            perform_search(&b, &mut s);
            replace_all_matches(&mut b, &s).unwrap();
            assert_eq!(b.line_cow(0).unwrap(), expected);

            let mut b = buf("x नमस्ते y 👍🏽 z");
            let r = replace_at_position(&mut b, &s.matches[0], s.match_len_at(0), "hi").unwrap();
            assert_eq!(b.line_cow(0).unwrap(), expected);
            assert_eq!(r.new_cursor.column, s.matches[0].column + 2);
        }
    }

    #[test]
    fn regex_search_does_not_see_line_endings() {
        for text in ["a  \nb\t\nc ", "a  \r\nb\t\r\nc "] {
            let mut b = TextBuffer::from_text(text);
            let mut s = SearchState::new_with_replace(r"\s+$".to_string(), String::new(), true)
                .with_regex(true);
            perform_search(&b, &mut s);
            assert_eq!(s.matches.len(), 3, "{text:?}");
            replace_all_matches(&mut b, &s).unwrap();
            assert_eq!(b.line_count(), 3, "{text:?}");
            assert_eq!(b.line_cow(0).unwrap().trim_end_matches(['\r', '\n']), "a");
            assert_eq!(b.line_cow(2).unwrap(), "c");
        }

        let b = TextBuffer::from_text("foo\nfoo\nfoo");
        let mut s = SearchState::new("foo$".to_string(), true).with_regex(true);
        perform_search(&b, &mut s);
        assert_eq!(s.matches.len(), 3);
    }

    #[test]
    fn replace_all_is_one_undo_step() {
        let mut b = TextBuffer::from_text("x y x y x");
        let mut s = SearchState::new_with_replace("x".to_string(), "zz".to_string(), true);
        perform_search(&b, &mut s);
        assert_eq!(replace_all_matches(&mut b, &s).unwrap(), 3);
        assert_eq!(b.text(), "zz y zz y zz");
        b.undo().unwrap();
        assert_eq!(b.text(), "x y x y x");
    }

    #[test]
    fn replacing_one_match_is_one_undo_step_and_lands_after_a_multiline_replacement() {
        let mut b = TextBuffer::from_text("a,b");
        let r = replace_at_position(&mut b, &Cursor::at(0, 1), 1, "\n").unwrap();
        assert_eq!(b.text(), "a\nb");
        assert_eq!(r.new_cursor, Cursor::at(1, 0));
        b.undo().unwrap();
        assert_eq!(b.text(), "a,b");
    }

    /// Thousands of matches over many lines, clusters around them, regex
    /// captures in the replacement: one change for the server, one undo
    /// step, and the text `str::replace` would give.
    #[test]
    fn replace_all_of_many_matches_is_one_change() {
        let line = "👍🏽 get_a नमस्ते get_bc e\u{301}get_d\n";
        let original = line.repeat(500);
        let mut b = TextBuffer::from_text(&original);
        b.take_lsp_changes();
        let mut s =
            SearchState::new_with_replace(r"get_(\w+)".to_string(), "<$1>".to_string(), true)
                .with_regex(true);
        perform_search(&b, &mut s);
        assert_eq!(replace_all_matches(&mut b, &s).unwrap(), 1500);
        let expected = Regex::new(r"get_(\w+)")
            .unwrap()
            .replace_all(&original, "<$1>")
            .into_owned();
        assert_eq!(b.text(), expected);
        assert_eq!(b.take_lsp_changes().map(|c| c.len()), Some(1));

        b.undo().unwrap();
        assert_eq!(b.text(), original);
        assert!(b.undo().unwrap().is_none(), "one undo step");

        let mut b = TextBuffer::from_text(&original);
        let mut s = SearchState::new_with_replace("नमस्ते".to_string(), "hi".to_string(), true);
        perform_search(&b, &mut s);
        assert_eq!(replace_all_matches(&mut b, &s).unwrap(), 500);
        assert_eq!(b.text(), original.replace("नमस्ते", "hi"));
    }

    /// A match overlapping the one before it is not replaced inside the
    /// replacement: `aa` in `aaaaa` is replaced twice, as `str::replace`
    /// does.
    #[test]
    fn replace_all_leaves_an_overlapping_match_alone() {
        let mut b = buf("aaaaa");
        let mut s = SearchState::new_with_replace("aa".to_string(), "X".to_string(), true);
        perform_search(&b, &mut s);
        assert_eq!(s.matches.len(), 4);
        assert_eq!(replace_all_matches(&mut b, &s).unwrap(), 2);
        assert_eq!(b.text(), "XXa");
    }

    /// Many matches in one long line, among clusters of several chars and
    /// bytes: every column is the count of graphemes before the match, as
    /// counting from the line start gives, in every search mode. A match
    /// can begin inside a cluster (`e` of a decomposed `é`).
    #[test]
    fn columns_of_many_matches_in_a_long_line_count_graphemes() {
        let piece = "👍🏽 x नमस्ते e\u{301} X ";
        let line = piece.repeat(300);
        let b = buf(&line);
        for (query, regex, case_sensitive) in [
            ("x", false, true),
            ("x", false, false),
            ("नमस्ते", false, true),
            ("e", false, true),
            ("👍🏽", false, false),
            (r"x|e", true, true),
            (r"[a-z]", true, false),
        ] {
            let mut s = SearchState::new(query.to_string(), case_sensitive).with_regex(regex);
            perform_search(&b, &mut s);
            let expected: Vec<usize> = if regex {
                build_regex(query, case_sensitive)
                    .unwrap()
                    .find_iter(&line)
                    .map(|m| line[..m.start()].graphemes(true).count())
                    .collect()
            } else {
                let (hay, needle) = if case_sensitive {
                    (line.clone(), query.to_string())
                } else {
                    (line.to_lowercase(), query.to_lowercase())
                };
                hay.match_indices(&needle)
                    .map(|(i, _)| hay[..i].graphemes(true).count())
                    .collect()
            };
            let columns: Vec<usize> = s.matches.iter().map(|m| m.column).collect();
            assert!(columns.len() >= 300, "{query}");
            assert_eq!(columns, expected, "{query}");
        }
    }

    /// Case-insensitive matches of `query` in `text`: (column, length).
    fn found(text: &str, query: &str) -> Vec<(usize, usize)> {
        let mut s = SearchState::new(query.to_string(), false);
        perform_search(&buf(text), &mut s);
        s.matches
            .iter()
            .map(|m| m.column)
            .zip(s.match_lengths)
            .collect()
    }

    /// `İ` folds to two chars, `i̇`: a plain `i` is not found inside it,
    /// and what follows it is found where it stands.
    #[test]
    fn case_insensitive_search_maps_a_dotted_capital_i_back() {
        assert_eq!(found("İi İ", "i"), [(1, 1)]);
        assert_eq!(found("İi İ", "İ"), [(0, 1), (3, 1)]);
        assert_eq!(found("İi İ", "i\u{307}"), [(0, 1), (3, 1)]);
        assert_eq!(found("İİx İX", "x"), [(2, 1), (5, 1)]);
    }

    /// `ẞ` folds to `ß`, a byte shorter, which must not shift what follows.
    #[test]
    fn case_insensitive_search_maps_a_capital_sharp_s_back() {
        let text = "STRAẞE straße Straße";
        assert_eq!(found(text, "straße"), [(0, 6), (7, 6), (14, 6)]);
        assert_eq!(found(text, "STRAẞE"), [(0, 6), (7, 6), (14, 6)]);
        assert_eq!(found(text, "e"), [(5, 1), (12, 1), (19, 1)]);
    }

    /// Greek, Cyrillic and Latin on one line; a final `ς` and `σ` fold
    /// alike wherever they stand.
    #[test]
    fn case_insensitive_search_across_scripts_and_final_sigma() {
        let text = "ΟΔΟΣ Улица οδος ΣΟΦΙΑ";
        assert_eq!(found(text, "οδοσ"), [(0, 4), (11, 4)]);
        assert_eq!(found(text, "ΟΔΟΣ"), [(0, 4), (11, 4)]);
        assert_eq!(found(text, "σ"), [(3, 1), (14, 1), (16, 1)]);
        assert_eq!(found(text, "УЛИЦА"), [(5, 5)]);
    }

    #[test]
    fn case_insensitive_replace_all_keeps_the_text_around_folded_chars() {
        for (query, expected) in [
            ("İSTANBUL", "X istanbul X ẞ"),
            ("istanbul", "İstanbul X İSTANBUL ẞ"),
            ("ß", "İstanbul istanbul İSTANBUL X"),
            ("i", "İstanbul Xstanbul İSTANBUL ẞ"),
        ] {
            let mut b = buf("İstanbul istanbul İSTANBUL ẞ");
            let mut s = SearchState::new_with_replace(query.to_string(), "X".to_string(), false);
            perform_search(&b, &mut s);
            replace_all_matches(&mut b, &s).unwrap();
            assert_eq!(b.line_cow(0).unwrap(), expected, "{query}");
        }
    }
}
