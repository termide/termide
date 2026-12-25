use anyhow::{Context, Result};
use ropey::Rope;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use unicode_segmentation::UnicodeSegmentation;

use super::{Action, Cursor, History};
use crate::columns;
use crate::edit_log::{EditLog, EditRevision, SyntaxEdit};
use crate::folds::{Fold, Folds};
use crate::line_marks::{shift_marks, LineEdit};
use crate::LineEnding;

/// Beyond this many undrained changes, resending the whole document is
/// cheaper than tracking more — and while LSP is off for a buffer nothing
/// drains them at all, so the list needs a ceiling either way.
const MAX_PENDING_LSP_CHANGES: usize = 512;

/// A replaced range and its replacement, in LSP coordinates.
///
/// Lines are 0-based and columns count UTF-16 code units, the units LSP
/// positions are stated in. Each change describes the document as it was
/// immediately before that change was applied, which is how a sequence of
/// `didChange` content changes is interpreted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspContentChange {
    pub start_line: u32,
    pub start_character: u32,
    pub end_line: u32,
    pub end_character: u32,
    pub text: String,
}

/// Text buffer based on Rope for efficient work with large files
#[derive(Debug, Clone)]
pub struct TextBuffer {
    /// Rope structure for storing text
    rope: Rope,
    /// File path (if exists)
    file_path: Option<PathBuf>,
    /// Modified flag
    modified: bool,
    /// The content as last loaded or saved. Undo and redo compare against it
    /// to tell whether the buffer is back to that state; cloning a rope
    /// shares its nodes, so keeping it costs only what edits replace.
    /// `None` once nothing saved is known to hold the content: a remote
    /// file whose upload failed.
    saved: Option<Rope>,
    /// Line ending type (for saving)
    line_ending: LineEnding,
    /// Edit history for undo/redo
    history: History,
    /// Monotonic counter incremented on every mutation (insert/delete/backspace/undo/redo).
    /// Used by outline panel to detect content changes without hashing.
    edit_version: u64,
    /// Ranges replaced since the last drain, for LSP incremental sync.
    lsp_changes: Vec<LspContentChange>,
    /// The recorded ranges no longer describe this document, so the next sync
    /// has to resend the whole text.
    lsp_needs_full_sync: bool,
    /// Lines carrying a mark (a breakpoint), 0-based; they move with edits.
    line_marks: BTreeSet<usize>,
    /// Incremented whenever `line_marks` changes.
    line_marks_version: u64,
    /// Folded line ranges; they move with edits like the line marks.
    folds: Folds,
    /// Incremented whenever `folds` changes.
    folds_version: u64,
    /// Recent edits in byte/point terms, for incremental syntax parsing.
    edit_log: EditLog,
}

impl TextBuffer {
    /// Create a new empty buffer
    pub fn new() -> Self {
        Self {
            rope: Rope::new(),
            file_path: None,
            modified: false,
            saved: Some(Rope::new()),
            line_ending: LineEnding::LF,
            history: History::new(),
            edit_version: 0,
            lsp_changes: Vec::new(),
            lsp_needs_full_sync: false,
            line_marks: BTreeSet::new(),
            line_marks_version: 0,
            folds: Folds::default(),
            folds_version: 0,
            edit_log: EditLog::new(),
        }
    }

    /// Create buffer from Rope (for use from Editor::from_text)
    pub fn from_rope(rope: Rope) -> Self {
        Self {
            saved: Some(rope.clone()),
            rope,
            file_path: None,
            modified: false,
            line_ending: LineEnding::LF,
            history: History::new(),
            edit_version: 0,
            lsp_changes: Vec::new(),
            lsp_needs_full_sync: false,
            line_marks: BTreeSet::new(),
            line_marks_version: 0,
            folds: Folds::default(),
            folds_version: 0,
            edit_log: EditLog::new(),
        }
    }

    /// Create buffer from text string.
    pub fn from_text(text: &str) -> Self {
        let rope = Rope::from_str(text);
        Self {
            saved: Some(rope.clone()),
            rope,
            file_path: None,
            modified: false,
            line_ending: LineEnding::LF,
            history: History::new(),
            edit_version: 0,
            lsp_changes: Vec::new(),
            lsp_needs_full_sync: false,
            line_marks: BTreeSet::new(),
            line_marks_version: 0,
            folds: Folds::default(),
            folds_version: 0,
            edit_log: EditLog::new(),
        }
    }

    /// Load file
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref();
        let contents = std::fs::read_to_string(path)
            .with_context(|| format!("Failed to read file: {}", path.display()))?;
        Ok(Self::loaded(path, contents))
    }

    /// Load a file that may not be valid UTF-8: each invalid sequence
    /// becomes `U+FFFD`. Also returns whether any was replaced, in which
    /// case the buffer no longer holds the file's bytes and saving it would
    /// destroy them.
    pub fn from_file_lossy<P: AsRef<Path>>(path: P) -> Result<(Self, bool)> {
        let path = path.as_ref();
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read file: {}", path.display()))?;
        let (contents, replaced) = match String::from_utf8(bytes) {
            Ok(text) => (text, false),
            Err(e) => (String::from_utf8_lossy(e.as_bytes()).into_owned(), true),
        };
        Ok((Self::loaded(path, contents), replaced))
    }

    fn loaded(path: &Path, contents: String) -> Self {
        let line_ending = dominant_line_ending(&contents);

        // Normalize CRLF to LF for internal storage. The dominant line ending
        // is kept in `line_ending` and used for every line on save, so a
        // mixed file is written with the ending most of its lines had.
        let contents = if contents.contains("\r\n") {
            contents.replace("\r\n", "\n")
        } else {
            contents
        };

        let rope = Rope::from_str(&contents);

        Self {
            saved: Some(rope.clone()),
            rope,
            file_path: Some(path.to_path_buf()),
            modified: false,
            line_ending,
            history: History::new(),
            edit_version: 0,
            lsp_changes: Vec::new(),
            lsp_needs_full_sync: false,
            line_marks: BTreeSet::new(),
            line_marks_version: 0,
            folds: Folds::default(),
            folds_version: 0,
            edit_log: EditLog::new(),
        }
    }

    /// Save file
    pub fn save(&mut self) -> Result<()> {
        if let Some(path) = self.file_path.clone() {
            self.save_to(&path)?;
            self.modified = false;
            Ok(())
        } else {
            anyhow::bail!("No file path set")
        }
    }

    /// Save to specified file
    pub fn save_to<P: AsRef<Path>>(&mut self, path: P) -> Result<()> {
        let path = path.as_ref();
        let mut contents = String::new();

        // Collect text with appropriate line endings
        // rope.lines() returns lines with '\n' at the end (except possibly the last line)
        // We need to replace '\n' with the appropriate line ending
        for line in self.rope.lines() {
            let line_str = line.to_string();

            // If line ends with '\n', replace it with the appropriate line ending
            if line_str.ends_with('\n') {
                let line_without_newline = &line_str[..line_str.len() - 1];
                contents.push_str(line_without_newline);
                match self.line_ending {
                    LineEnding::LF => contents.push('\n'),
                    LineEnding::CRLF => contents.push_str("\r\n"),
                }
            } else {
                // Last line without '\n' - add as is
                contents.push_str(&line_str);
            }
        }

        termide_fsutil::write_atomic(path, contents.as_bytes())
            .with_context(|| format!("Failed to write file: {}", path.display()))?;

        self.file_path = Some(path.to_path_buf());
        self.modified = false;
        self.saved = Some(self.rope.clone());
        Ok(())
    }

    /// Get line count
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// Get line by index
    pub fn line(&self, index: usize) -> Option<String> {
        if index < self.line_count() {
            Some(self.rope.line(index).to_string())
        } else {
            None
        }
    }

    /// Get line as Cow<str> - zero-copy when line is contiguous in memory
    ///
    /// This is more efficient than `line()` for read-only access since it
    /// avoids String allocation when the line is stored contiguously.
    /// Use this in hot paths like rendering.
    #[inline]
    pub fn line_cow(&self, index: usize) -> Option<Cow<'_, str>> {
        if index < self.line_count() {
            let slice = self.rope.line(index);
            // Try to get direct reference (zero-copy)
            // Falls back to String allocation only for non-contiguous chunks
            Some(Cow::from(slice))
        } else {
            None
        }
    }

    /// Get line length in graphemes (without newline character)
    pub fn line_len_graphemes(&self, line_idx: usize) -> usize {
        if let Some(line) = self.line(line_idx) {
            // Remove newline character before counting
            columns::trim_line_ending(&line).graphemes(true).count()
        } else {
            0
        }
    }

    /// LSP `character` offset for a grapheme column on `line`.
    ///
    /// The buffer counts columns in graphemes; LSP counts them in UTF-16 code
    /// units. The two agree for ASCII and for the whole BMP — Cyrillic and CJK
    /// included — and diverge for combining sequences (`e` + U+0301 is one
    /// grapheme, two code units), astral characters (an emoji is one grapheme,
    /// two code units) and ZWJ sequences (a family emoji is one grapheme and
    /// seven). Sending a grapheme column as `character` therefore points a
    /// request at the wrong place once such text sits to its left.
    ///
    /// A column past the end of the line clamps to the line's length, matching
    /// how LSP treats an out-of-range position.
    pub fn utf16_column(&self, line: usize, column: usize) -> usize {
        let Some(text) = self.line(line) else {
            return 0;
        };
        columns::trim_line_ending(&text)
            .graphemes(true)
            .take(column)
            .map(|g| g.encode_utf16().count())
            .sum()
    }

    /// Grapheme column for an LSP `character` offset on `line`.
    ///
    /// The inverse of [`Self::utf16_column`], for server replies that name a
    /// position inside this buffer. An offset landing inside a grapheme rounds
    /// down to that grapheme's start, and one past the end of the line clamps
    /// to the line's length — both cases the LSP specification calls out.
    pub fn grapheme_column(&self, line: usize, utf16_column: usize) -> usize {
        let Some(text) = self.line(line) else {
            return 0;
        };
        let mut consumed = 0;
        for (column, grapheme) in columns::trim_line_ending(&text).graphemes(true).enumerate() {
            if consumed >= utf16_column {
                return column;
            }
            let next = consumed + grapheme.encode_utf16().count();
            if next > utf16_column {
                // The offset lands inside this grapheme — a surrogate half, or
                // a combining mark. Round down to the grapheme's own start so
                // the result stays a column this buffer can address.
                return column;
            }
            consumed = next;
        }
        columns::trim_line_ending(&text).graphemes(true).count()
    }

    /// LSP position for a char index in the rope as it stands right now.
    ///
    /// Works off char indices rather than grapheme arithmetic so it stays
    /// exact for every mutation path, including the ones that delete a single
    /// `char` out of a multi-codepoint grapheme.
    fn lsp_position_at(&self, char_idx: usize) -> (u32, u32) {
        let char_idx = char_idx.min(self.rope.len_chars());
        let line = self.rope.char_to_line(char_idx);
        let line_start = self.rope.line_to_char(line);
        let units: usize = self
            .rope
            .slice(line_start..char_idx)
            .chars()
            .map(|c| c.len_utf16())
            .sum();
        (line as u32, units as u32)
    }

    /// Record that `chars` is about to be replaced with `text`: move the line
    /// marks and queue the change for LSP.
    ///
    /// Must be called *before* the rope is modified: the range is stated in
    /// the pre-edit document, which is what a `didChange` content change
    /// means.
    fn record_change(&mut self, chars: std::ops::Range<usize>, text: &str) {
        if !self.line_marks.is_empty() || !self.folds.is_empty() {
            self.shift_line_marks(chars.clone(), text);
        }
        self.edit_log.record(&self.rope, chars.clone(), text);
        self.record_lsp_change(chars, text);
    }

    fn shift_line_marks(&mut self, chars: std::ops::Range<usize>, text: &str) {
        let at = |idx: usize| {
            let idx = idx.min(self.rope.len_chars());
            let line = self.rope.char_to_line(idx);
            (line, self.rope.line_to_char(line) == idx)
        };
        let (start_line, start_at_line_start) = at(chars.start);
        let (end_line, end_at_line_start) = at(chars.end);
        let edit = LineEdit {
            start_line,
            start_at_line_start,
            end_line,
            end_at_line_start,
            // Count breaks the way the rope does (a lone CR too).
            inserted_breaks: ropey::str_utils::byte_to_line_idx(text, text.len()),
        };
        if !self.line_marks.is_empty() && shift_marks(&mut self.line_marks, edit) {
            self.line_marks_version += 1;
        }
        if self.folds.shift(edit) {
            self.folds_version += 1;
        }
    }

    fn record_lsp_change(&mut self, chars: std::ops::Range<usize>, text: &str) {
        if self.lsp_needs_full_sync {
            return;
        }
        if self.lsp_changes.len() >= MAX_PENDING_LSP_CHANGES {
            self.lsp_changes.clear();
            self.lsp_needs_full_sync = true;
            return;
        }
        let (start_line, start_character) = self.lsp_position_at(chars.start);
        let (end_line, end_character) = self.lsp_position_at(chars.end);
        self.lsp_changes.push(LspContentChange {
            start_line,
            start_character,
            end_line,
            end_character,
            text: text.to_string(),
        });
    }

    /// Demand that the next LSP sync resend the whole document.
    ///
    /// For a change this buffer cannot state as ranges — its text being
    /// replaced wholesale by a reload from disk, for instance.
    pub fn request_full_lsp_sync(&mut self) {
        self.lsp_changes.clear();
        self.lsp_needs_full_sync = true;
    }

    /// Take the changes recorded since the last drain.
    ///
    /// `None` means they can no longer describe the document and the whole
    /// text has to be resent.
    pub fn take_lsp_changes(&mut self) -> Option<Vec<LspContentChange>> {
        if std::mem::take(&mut self.lsp_needs_full_sync) {
            self.lsp_changes.clear();
            return None;
        }
        Some(std::mem::take(&mut self.lsp_changes))
    }

    /// Lines carrying a mark (0-based), kept on their text as it is edited.
    pub fn line_marks(&self) -> &BTreeSet<usize> {
        &self.line_marks
    }

    /// Whether `line` (0-based) carries a mark.
    pub fn has_line_mark(&self, line: usize) -> bool {
        self.line_marks.contains(&line)
    }

    /// Replace the marks; lines past the end of the text are dropped.
    pub fn set_line_marks(&mut self, lines: impl IntoIterator<Item = usize>) {
        let count = self.line_count();
        let marks: BTreeSet<usize> = lines.into_iter().filter(|&l| l < count).collect();
        if marks != self.line_marks {
            self.line_marks = marks;
            self.line_marks_version += 1;
        }
    }

    /// Set the mark on `line` when it has none, remove it otherwise. Returns
    /// whether the line carries a mark now.
    pub fn toggle_line_mark(&mut self, line: usize) -> bool {
        if line >= self.line_count() {
            return false;
        }
        let set = if self.line_marks.remove(&line) {
            false
        } else {
            self.line_marks.insert(line);
            true
        };
        self.line_marks_version += 1;
        set
    }

    /// Incremented whenever the marks change, by a toggle or by an edit that
    /// moved them.
    pub fn line_marks_version(&self) -> u64 {
        self.line_marks_version
    }

    /// The folds, sorted by header line; nested folds included.
    pub fn folds(&self) -> &[Fold] {
        self.folds.all()
    }

    /// The fold headed by `line`.
    pub fn fold_at(&self, line: usize) -> Option<Fold> {
        self.folds.at(line)
    }

    /// Fold `start..=end`: `start` stays on screen, the lines after it hide.
    /// Returns whether anything changed; an empty range or one past the end
    /// of the text folds nothing.
    pub fn add_fold(&mut self, start: usize, end: usize) -> bool {
        let end = end.min(self.line_count().saturating_sub(1));
        let changed = self.folds.add(Fold { start, end });
        if changed {
            self.folds_version += 1;
        }
        changed
    }

    /// Unfold the fold headed by `start`.
    pub fn remove_fold(&mut self, start: usize) -> bool {
        let changed = self.folds.remove(start);
        if changed {
            self.folds_version += 1;
        }
        changed
    }

    /// Unfold every fold that hides `line`, so it shows.
    pub fn reveal_line(&mut self, line: usize) -> bool {
        let changed = self.folds.reveal(line);
        if changed {
            self.folds_version += 1;
        }
        changed
    }

    /// Unfold everything.
    pub fn clear_folds(&mut self) -> bool {
        let changed = self.folds.clear();
        if changed {
            self.folds_version += 1;
        }
        changed
    }

    /// Whether a fold hides `line`.
    pub fn is_line_hidden(&self, line: usize) -> bool {
        self.folds.is_hidden(line)
    }

    /// `line` when it shows, else the first line after the folded run
    /// hiding it (which may be past the end of the text).
    pub fn visible_at_or_after(&self, line: usize) -> usize {
        self.folds.visible_at_or_after(line)
    }

    /// `line` when it shows, else the header of the fold hiding it.
    pub fn visible_at_or_before(&self, line: usize) -> usize {
        self.folds.visible_at_or_before(line)
    }

    /// Hidden lines before `line`.
    pub fn hidden_before(&self, line: usize) -> usize {
        self.folds.hidden_before(line)
    }

    /// The `index`-th line that shows, 0-based.
    pub fn line_at_visible_index(&self, index: usize) -> usize {
        self.folds.line_at_visible_index(index)
    }

    /// Lines that show: the line count less the hidden lines.
    pub fn visible_line_count(&self) -> usize {
        let count = self.line_count();
        count - self.folds.hidden_before(count)
    }

    /// Incremented whenever the folds change, by a fold, an unfold or an
    /// edit that moved or dropped them.
    pub fn folds_version(&self) -> u64 {
        self.folds_version
    }

    /// Get all text
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// The text itself, for readers that walk it in chunks (a parser) rather
    /// than copy it.
    pub fn rope(&self) -> &Rope {
        &self.rope
    }

    /// Where the text stands in its edit history; see
    /// [`TextBuffer::syntax_edits_since`].
    pub fn edit_revision(&self) -> EditRevision {
        self.edit_log.revision()
    }

    /// The edits that turned the text at `since` into the current text,
    /// oldest first, in the coordinates of the text before each.
    ///
    /// `None` when they are no longer all known — `since` belongs to another
    /// buffer (a reload replaces the buffer) or lies further back than the
    /// log keeps — and the consumer has to start over from the whole text.
    pub fn syntax_edits_since(
        &self,
        since: EditRevision,
    ) -> Option<impl Iterator<Item = &SyntaxEdit>> {
        self.edit_log.since(since)
    }

    /// Total length of the buffer in bytes (O(1) via the rope).
    ///
    /// Cheap enough to call every frame; used to gate whole-document syntax
    /// highlighting so large files fall back to the per-line path.
    pub fn len_bytes(&self) -> usize {
        self.rope.len_bytes()
    }

    /// Insert text at cursor position
    pub fn insert(&mut self, cursor: &Cursor, text: &str) -> Result<Cursor> {
        let char_idx = self.cursor_to_char_idx(cursor)?;
        self.record_change(char_idx..char_idx, text);
        self.rope.insert(char_idx, text);
        self.modified = true;
        self.edit_version += 1;

        // Record to history
        self.history.push(Action::Insert {
            position: *cursor,
            text: text.to_string(),
        });

        // Calculate new cursor position after insertion
        let new_cursor = self.advance_cursor(cursor, text);
        Ok(new_cursor)
    }

    /// Delete character at cursor position (delete)
    pub fn delete_char(&mut self, cursor: &Cursor) -> Result<bool> {
        let char_idx = self.cursor_to_char_idx(cursor)?;

        // Check if there is something to delete
        if char_idx >= self.rope.len_chars() {
            return Ok(false);
        }

        // Delete the whole grapheme under the cursor — a flag, an accented
        // letter written with a combining mark, a CRLF — not just its first
        // char, which would leave half a cluster behind.
        let line = self.rope.line(cursor.line).to_string();
        let len = columns::grapheme_at(&line, cursor.column).map_or(1, |g| g.chars().count());
        let end = (char_idx + len).min(self.rope.len_chars());
        let deleted_char = self.rope.slice(char_idx..end).to_string();

        self.record_change(char_idx..end, "");
        self.rope.remove(char_idx..end);
        self.modified = true;
        self.edit_version += 1;

        // Record to history
        self.history.push(Action::Delete {
            position: *cursor,
            text: deleted_char,
        });

        Ok(true)
    }

    /// Delete character before cursor (backspace)
    pub fn backspace(&mut self, cursor: &Cursor) -> Result<Option<Cursor>> {
        if cursor.line == 0 && cursor.column == 0 {
            return Ok(None);
        }

        let char_idx = self.cursor_to_char_idx(cursor)?;

        if char_idx == 0 {
            return Ok(None);
        }

        // Calculate new cursor position, and how many chars the grapheme
        // before the cursor spans: the whole cluster goes, so what undo
        // puts back at the new cursor is what was there.
        let (new_cursor, len) = if cursor.column > 0 {
            let line = self.rope.line(cursor.line).to_string();
            let len =
                columns::grapheme_before(&line, cursor.column).map_or(1, |g| g.chars().count());
            (Cursor::at(cursor.line, cursor.column - 1), len)
        } else {
            // Join with the previous line, removing its whole line ending.
            let prev = self.rope.line(cursor.line - 1).to_string();
            let len = prev
                .graphemes(true)
                .next_back()
                .map_or(1, |g| g.chars().count());
            let prev_line_len = self.line_len_graphemes(cursor.line - 1);
            (Cursor::at(cursor.line - 1, prev_line_len), len)
        };
        let start = char_idx.saturating_sub(len);
        let deleted_char = self.rope.slice(start..char_idx).to_string();

        self.record_change(start..char_idx, "");
        self.rope.remove(start..char_idx);
        self.modified = true;
        self.edit_version += 1;

        // Record to history (position is the new cursor position after deletion)
        self.history.push(Action::Delete {
            position: new_cursor,
            text: deleted_char,
        });

        Ok(Some(new_cursor))
    }

    /// Delete text range
    pub fn delete_range(&mut self, start: &Cursor, end: &Cursor) -> Result<()> {
        let start_idx = self.cursor_to_char_idx(start)?;
        let end_idx = self.cursor_to_char_idx(end)?;

        if start_idx < end_idx {
            // Get deleted text for history
            let deleted_text: String = self.rope.slice(start_idx..end_idx).to_string();

            // Delete text
            self.record_change(start_idx..end_idx, "");
            self.rope.remove(start_idx..end_idx);
            self.modified = true;
            self.edit_version += 1;

            // Record to history
            self.history.push(Action::Delete {
                position: *start,
                text: deleted_text,
            });
        }

        Ok(())
    }

    /// Replace the text from `start` to `end` with `text` as one change:
    /// one edit for the language server and the syntax tree, one undo step.
    /// Returns the cursor after the inserted text.
    pub fn replace_range(&mut self, start: &Cursor, end: &Cursor, text: &str) -> Result<Cursor> {
        let start_idx = self.cursor_to_char_idx(start)?;
        let end_idx = self.cursor_to_char_idx(end)?.max(start_idx);
        if start_idx == end_idx && text.is_empty() {
            return Ok(*start);
        }
        let deleted: String = self.rope.slice(start_idx..end_idx).to_string();

        self.record_change(start_idx..end_idx, text);
        self.rope.remove(start_idx..end_idx);
        self.rope.insert(start_idx, text);
        self.modified = true;
        self.edit_version += 1;

        self.history.begin_group();
        if !deleted.is_empty() {
            self.history.push(Action::Delete {
                position: *start,
                text: deleted,
            });
        }
        if !text.is_empty() {
            self.history.push(Action::Insert {
                position: *start,
                text: text.to_string(),
            });
        }
        self.history.end_group();

        Ok(self.advance_cursor(start, text))
    }

    /// Convert cursor position to character index in Rope
    fn cursor_to_char_idx(&self, cursor: &Cursor) -> Result<usize> {
        if cursor.line >= self.line_count() {
            anyhow::bail!("Line {} out of range", cursor.line);
        }

        let line_start = self.rope.line_to_char(cursor.line);
        let line = self.rope.line(cursor.line);
        let line_str = line.to_string();

        // Calculate position in bytes for column graphemes
        let mut grapheme_count = 0;
        let mut byte_pos = 0;

        #[expect(
            clippy::explicit_counter_loop,
            reason = "an explicit grapheme count kept next to the byte offset it advances with"
        )]
        for grapheme in line_str.graphemes(true) {
            if grapheme_count >= cursor.column {
                break;
            }
            byte_pos += grapheme.len();
            grapheme_count += 1;
        }

        // Convert byte position to character position
        let char_offset = line_str[..byte_pos].chars().count();
        Ok(line_start + char_offset)
    }

    /// Advance cursor after text insertion
    fn advance_cursor(&self, cursor: &Cursor, text: &str) -> Cursor {
        // Count breaks the way the rope does, so text ending in a line break
        // leaves the cursor at the start of the line after it.
        let breaks = ropey::str_utils::byte_to_line_idx(text, text.len());
        match text.rfind(['\n', '\r']) {
            Some(last_break) if breaks > 0 => {
                let last_line = &text[last_break + 1..];
                Cursor::at(cursor.line + breaks, last_line.graphemes(true).count())
            }
            _ => Cursor::at(cursor.line, cursor.column + text.graphemes(true).count()),
        }
    }

    /// The text between two cursor positions, `start` before `end`.
    ///
    /// Columns are graphemes, as everywhere; a column past a line's end
    /// stands for the end of its text, before the line ending.
    pub fn text_range(&self, start: &Cursor, end: &Cursor) -> String {
        let clamp = |c: &Cursor| -> Option<usize> {
            if c.line >= self.line_count() {
                return Some(self.rope.len_chars());
            }
            let column = c.column.min(self.line_len_graphemes(c.line));
            self.cursor_to_char_idx(&Cursor::at(c.line, column)).ok()
        };
        match (clamp(start), clamp(end)) {
            (Some(s), Some(e)) if s < e => self.rope.slice(s..e).to_string(),
            _ => String::new(),
        }
    }

    /// Take the buffer as unsaved again: a save it went through did not
    /// reach where the file lives (a remote upload failed). Undo no longer
    /// finds a saved state to come back to.
    pub fn mark_unsaved(&mut self) {
        self.modified = true;
        self.saved = None;
    }

    /// Check if buffer is modified
    pub fn is_modified(&self) -> bool {
        self.modified
    }

    /// Get file path
    pub fn file_path(&self) -> Option<&Path> {
        self.file_path.as_deref()
    }

    /// Get buffer contents as string
    #[expect(
        clippy::inherent_to_string,
        reason = "an inherent method named like the trait's, kept for callers; Display is not implemented"
    )]
    pub fn to_string(&self) -> String {
        self.rope.to_string()
    }

    /// Append text to the end of buffer (for log viewer, no history tracking)
    pub fn append(&mut self, text: &str) {
        let len = self.rope.len_chars();
        self.edit_log.record(&self.rope, len..len, text);
        self.rope.insert(len, text);
        self.edit_version += 1;
        // Don't mark as modified - this is for internal use (log viewer)
        if !self.modified {
            self.saved = Some(self.rope.clone());
        }
    }

    /// Line ending type detected on file load.
    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    /// Monotonic edit version counter. Incremented on every mutation.
    pub fn edit_version(&self) -> u64 {
        self.edit_version
    }

    /// Record the edits that follow, until [`TextBuffer::end_undo_group`],
    /// as one undo step.
    pub fn begin_undo_group(&mut self) {
        self.history.begin_group();
    }

    /// Close the undo step [`TextBuffer::begin_undo_group`] opened.
    pub fn end_undo_group(&mut self) {
        self.history.end_group();
    }

    /// Undo last action
    pub fn undo(&mut self) -> Result<Option<Cursor>> {
        if let Some(action) = self.history.undo() {
            let cursor = self.apply_action(&action)?;
            // Back at the saved content means nothing is left to save.
            self.modified = self.saved.as_ref() != Some(&self.rope);
            Ok(Some(cursor))
        } else {
            Ok(None)
        }
    }

    /// Redo undone action
    pub fn redo(&mut self) -> Result<Option<Cursor>> {
        if let Some(action) = self.history.redo() {
            let cursor = self.apply_action(&action)?;
            // Back at the saved content means nothing is left to save.
            self.modified = self.saved.as_ref() != Some(&self.rope);
            Ok(Some(cursor))
        } else {
            Ok(None)
        }
    }

    /// Apply action to buffer (for undo/redo)
    fn apply_action(&mut self, action: &Action) -> Result<Cursor> {
        self.edit_version += 1;
        match action {
            Action::Insert { position, text } => {
                let char_idx = self.cursor_to_char_idx(position)?;
                self.record_change(char_idx..char_idx, text);
                self.rope.insert(char_idx, text);
                let new_cursor = self.advance_cursor(position, text);
                Ok(new_cursor)
            }
            Action::Delete { position, text } => {
                let char_idx = self.cursor_to_char_idx(position)?;
                let end_idx = char_idx + text.chars().count();
                self.record_change(char_idx..end_idx, "");
                self.rope.remove(char_idx..end_idx);
                Ok(*position)
            }
            Action::Group(actions) => {
                let mut cursor = Cursor::default();
                for action in actions {
                    cursor = self.apply_action(action)?;
                }
                Ok(cursor)
            }
        }
    }
}

/// The line ending most lines of `contents` end with: CRLF only when CRLF
/// lines outnumber bare LF lines, LF otherwise (ties and files without line
/// breaks included).
fn dominant_line_ending(contents: &str) -> LineEnding {
    let crlf = contents.matches("\r\n").count();
    let lf = contents.matches('\n').count() - crlf;
    if crlf > lf {
        LineEnding::CRLF
    } else {
        LineEnding::LF
    }
}

impl Default for TextBuffer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backspace_and_delete_remove_whole_graphemes_and_undo_restores_them() {
        let text = "a🇩🇪e\u{301}b";
        let mut buffer = TextBuffer::from_text(text);
        // Backspace after the accented e removes it with its mark.
        assert_eq!(
            buffer.backspace(&Cursor::at(0, 3)).unwrap(),
            Some(Cursor::at(0, 2))
        );
        assert_eq!(buffer.text(), "a🇩🇪b");
        buffer.undo().unwrap();
        assert_eq!(buffer.text(), text);
        buffer.redo().unwrap();
        // Delete on the flag removes both regional indicators.
        assert!(buffer.delete_char(&Cursor::at(0, 1)).unwrap());
        assert_eq!(buffer.text(), "ab");
        buffer.undo().unwrap();
        assert_eq!(buffer.text(), "a🇩🇪b");
        buffer.undo().unwrap();
        assert_eq!(buffer.text(), text);
    }

    #[test]
    fn backspace_at_line_start_removes_a_whole_crlf() {
        let mut buffer = TextBuffer::from_text("ab\r\ncd");
        assert_eq!(buffer.line_len_graphemes(0), 2);
        assert_eq!(
            buffer.backspace(&Cursor::at(1, 0)).unwrap(),
            Some(Cursor::at(0, 2))
        );
        assert_eq!(buffer.text(), "abcd");
    }

    #[test]
    fn inserting_text_that_ends_in_a_newline_puts_the_cursor_on_the_next_line() {
        let mut buffer = TextBuffer::from_text("xy");
        let cursor = buffer.insert(&Cursor::at(0, 1), "one\ntwo\n").unwrap();
        assert_eq!(cursor, Cursor::at(2, 0));
        assert_eq!(buffer.text(), "xone\ntwo\ny");
        let cursor = buffer.insert(&Cursor::at(0, 0), "\n").unwrap();
        assert_eq!(cursor, Cursor::at(1, 0));
        let cursor = buffer.insert(&Cursor::at(0, 0), "a\nbc").unwrap();
        assert_eq!(cursor, Cursor::at(1, 2));
        let cursor = buffer.insert(&Cursor::at(0, 0), "é").unwrap();
        assert_eq!(cursor, Cursor::at(0, 1));
    }

    /// Lines break where LSP and git break them: LF, CRLF and a lone CR, not
    /// form feed, vertical tab, NEL or the Unicode line/paragraph separators.
    #[test]
    fn only_lf_cr_and_crlf_break_lines() {
        let buffer = TextBuffer::from_text("a\u{c}b\u{b}c\u{85}d\u{2028}e\u{2029}f");
        assert_eq!(buffer.line_count(), 1);
        let buffer = TextBuffer::from_text("a\nb\r\nc\rd");
        assert_eq!(buffer.line_count(), 4);
    }

    #[test]
    fn text_range_slices_by_grapheme_columns() {
        let buffer = TextBuffer::from_text("🇩🇪abc\nde");
        assert_eq!(
            buffer.text_range(&Cursor::at(0, 1), &Cursor::at(0, 3)),
            "ab"
        );
        assert_eq!(
            buffer.text_range(&Cursor::at(0, 3), &Cursor::at(1, 1)),
            "c\nd"
        );
        assert_eq!(
            buffer.text_range(&Cursor::at(0, 2), &Cursor::at(0, 99)),
            "bc"
        );
        assert_eq!(buffer.text_range(&Cursor::at(0, 2), &Cursor::at(0, 1)), "");
    }

    #[test]
    fn a_group_of_edits_is_one_undo_step() {
        let mut buffer = TextBuffer::from_text("one two three");
        buffer.begin_undo_group();
        buffer
            .delete_range(&Cursor::at(0, 4), &Cursor::at(0, 7))
            .unwrap();
        buffer.insert(&Cursor::at(0, 4), "2").unwrap();
        buffer.insert(&Cursor::at(0, 0), ">> ").unwrap();
        buffer.end_undo_group();
        assert_eq!(buffer.text(), ">> one 2 three");
        buffer.undo().unwrap();
        assert_eq!(buffer.text(), "one two three");
        buffer.redo().unwrap();
        assert_eq!(buffer.text(), ">> one 2 three");
    }

    /// Every mutation path logs one edit per change, and each edit maps the
    /// text before it onto the text after: same prefix, same suffix, lengths
    /// adding up.
    #[test]
    fn syntax_edits_describe_every_mutation() {
        let mut buf = TextBuffer::from_text("fn main() {\n    let ц = 1;\n}\n");
        let steps: [fn(&mut TextBuffer); 10] = [
            |b| {
                b.insert(&Cursor::at(1, 8), "дё").unwrap();
            },
            |b| {
                b.insert(&Cursor::at(0, 0), "// x\n\n").unwrap();
            },
            |b| {
                b.delete_char(&Cursor::at(2, 0)).unwrap();
            },
            |b| {
                b.backspace(&Cursor::at(3, 0)).unwrap();
            },
            |b| {
                b.delete_range(&Cursor::at(0, 2), &Cursor::at(2, 4))
                    .unwrap();
            },
            |b| {
                b.undo().unwrap();
            },
            |b| {
                b.undo().unwrap();
            },
            |b| {
                b.redo().unwrap();
            },
            |b| b.append("tail\n"),
            |b| {
                b.replace_range(&Cursor::at(0, 1), &Cursor::at(2, 3), "ж\nq")
                    .unwrap();
            },
        ];
        for step in steps {
            let before = buf.text();
            let since = buf.edit_revision();
            step(&mut buf);
            let after = buf.text();
            let edits: Vec<SyntaxEdit> = buf.syntax_edits_since(since).unwrap().copied().collect();
            assert_eq!(edits.len(), 1, "{before:?} -> {after:?}");
            let e = edits[0];
            assert_eq!(before[..e.start_byte], after[..e.start_byte]);
            assert_eq!(before[e.old_end_byte..], after[e.new_end_byte..]);
            let line_of = |text: &str, byte: usize| Rope::from_str(text).byte_to_line(byte);
            assert_eq!(e.start_position.row, line_of(&before, e.start_byte));
            assert_eq!(e.old_end_position.row, line_of(&before, e.old_end_byte));
            assert_eq!(e.new_end_position.row, line_of(&after, e.new_end_byte));
            let column =
                |text: &str, byte: usize| byte - text[..byte].rfind('\n').map_or(0, |n| n + 1);
            assert_eq!(e.old_end_position.column, column(&before, e.old_end_byte));
            assert_eq!(e.new_end_position.column, column(&after, e.new_end_byte));
        }
    }

    #[test]
    fn a_new_buffer_is_a_new_document() {
        let a = TextBuffer::from_text("x");
        let b = TextBuffer::from_text("x");
        assert!(b.syntax_edits_since(a.edit_revision()).is_none());
        assert!(a.clone().syntax_edits_since(a.edit_revision()).is_none());
    }

    #[test]
    fn test_empty_buffer() {
        let buf = TextBuffer::new();
        assert_eq!(buf.line_count(), 1); // Rope always has at least 1 line
        assert!(!buf.is_modified());
    }

    #[test]
    fn test_insert_single_char() {
        let mut buf = TextBuffer::new();
        let cursor = Cursor::at(0, 0);

        let new_cursor = buf.insert(&cursor, "a").unwrap();
        assert_eq!(new_cursor, Cursor::at(0, 1));
        assert_eq!(buf.text(), "a");
        assert!(buf.is_modified());
    }

    #[test]
    fn test_insert_newline() {
        let mut buf = TextBuffer::new();
        let cursor = Cursor::at(0, 0);

        let new_cursor = buf.insert(&cursor, "hello\nworld").unwrap();
        assert_eq!(new_cursor, Cursor::at(1, 5));
        assert_eq!(buf.line_count(), 2);
        assert_eq!(buf.line(0).unwrap(), "hello\n");
        assert_eq!(buf.line(1).unwrap(), "world");
    }

    #[test]
    fn test_backspace() {
        let mut buf = TextBuffer::new();
        buf.insert(&Cursor::at(0, 0), "hello").unwrap();

        let cursor = Cursor::at(0, 5);
        let new_cursor = buf.backspace(&cursor).unwrap().unwrap();

        assert_eq!(new_cursor, Cursor::at(0, 4));
        assert_eq!(buf.text(), "hell");
    }

    #[test]
    fn test_delete_char() {
        let mut buf = TextBuffer::new();
        buf.insert(&Cursor::at(0, 0), "hello").unwrap();

        let cursor = Cursor::at(0, 0);
        let deleted = buf.delete_char(&cursor).unwrap();

        assert!(deleted);
        assert_eq!(buf.text(), "ello");
    }

    #[test]
    fn test_unicode_handling() {
        let mut buf = TextBuffer::new();
        buf.insert(&Cursor::at(0, 0), "hello").unwrap();

        assert_eq!(buf.line_len_graphemes(0), 5);

        let cursor = Cursor::at(0, 3);
        let char_idx = buf.cursor_to_char_idx(&cursor).unwrap();
        assert_eq!(char_idx, 3);
    }

    #[test]
    fn test_save_load_cycle() {
        use std::fs;
        use tempfile::NamedTempFile;

        // Create a temporary file
        let temp_file = NamedTempFile::new().unwrap();
        let temp_path = temp_file.path();

        // Create a buffer with some content
        let mut buf = TextBuffer::new();
        buf.insert(&Cursor::at(0, 0), "line 1\nline 2\nline 3")
            .unwrap();

        // Save the buffer
        buf.save_to(temp_path).unwrap();

        // Read the saved content
        let saved_content = fs::read_to_string(temp_path).unwrap();
        assert_eq!(saved_content, "line 1\nline 2\nline 3");

        // Load the file back
        let mut buf2 = TextBuffer::from_file(temp_path).unwrap();

        // Save it again to a different temp file
        let temp_file2 = NamedTempFile::new().unwrap();
        let temp_path2 = temp_file2.path();
        buf2.save_to(temp_path2).unwrap();

        // Read the re-saved content
        let resaved_content = fs::read_to_string(temp_path2).unwrap();

        // They should be identical
        assert_eq!(
            saved_content, resaved_content,
            "Content changed after save-load-save cycle"
        );
    }

    #[test]
    fn test_save_preserves_line_count() {
        use std::fs;
        use tempfile::NamedTempFile;

        let temp_file = NamedTempFile::new().unwrap();
        let temp_path = temp_file.path();

        // Create buffer with 5 lines
        let mut buf = TextBuffer::new();
        buf.insert(&Cursor::at(0, 0), "1\n2\n3\n4\n5").unwrap();

        // Save
        buf.save_to(temp_path).unwrap();
        let content1 = fs::read_to_string(temp_path).unwrap();
        let lines1: Vec<&str> = content1.lines().collect();
        assert_eq!(lines1.len(), 5, "First save should have 5 lines");

        // Load and save again
        let mut buf2 = TextBuffer::from_file(temp_path).unwrap();
        buf2.save_to(temp_path).unwrap();
        let content2 = fs::read_to_string(temp_path).unwrap();
        let lines2: Vec<&str> = content2.lines().collect();
        assert_eq!(lines2.len(), 5, "Second save should still have 5 lines");

        // Verify content is identical
        assert_eq!(content1, content2, "Content should not change across saves");
    }
}

#[cfg(test)]
mod position_encoding_tests {
    use super::*;

    fn buffer(text: &str) -> TextBuffer {
        TextBuffer::from_text(text)
    }

    #[test]
    fn ascii_and_bmp_columns_are_unchanged() {
        // The units coincide across the whole BMP, so the common case must
        // stay a straight pass-through.
        let b = buffer("let x = 1;\nlet привет = 2;\nlet 日本 = 3;\n");
        for (line, column) in [(0usize, 10usize), (1, 15), (2, 11)] {
            assert_eq!(b.utf16_column(line, column), column, "line {line}");
            assert_eq!(b.grapheme_column(line, column), column, "line {line}");
        }
    }

    #[test]
    fn a_combining_accent_is_one_grapheme_and_two_code_units() {
        // "e" + U+0301
        let b = buffer("x = \"e\u{301}\";\n");
        // Up to and including the accented cluster: 4 ASCII + quote + cluster.
        assert_eq!(b.utf16_column(0, 6), 7);
        assert_eq!(b.grapheme_column(0, 7), 6);
    }

    #[test]
    fn an_astral_character_is_one_grapheme_and_two_code_units() {
        let b = buffer("s = \"🙂\";\n");
        assert_eq!(b.utf16_column(0, 6), 7);
        assert_eq!(b.grapheme_column(0, 7), 6);
    }

    #[test]
    fn a_zwj_sequence_is_one_grapheme_and_many_code_units() {
        let b = buffer("s = \"👨\u{200d}👩\u{200d}👧\";\n");
        // 5 ASCII columns, then one cluster of three astral chars and two ZWJs.
        assert_eq!(b.utf16_column(0, 5), 5);
        assert_eq!(b.utf16_column(0, 6), 13);
        assert_eq!(b.grapheme_column(0, 13), 6);
    }

    #[test]
    fn the_conversions_round_trip_on_every_column() {
        let b = buffer("a\u{301}🙂b日\u{200d}c\n");
        let len = b.line_len_graphemes(0);
        for column in 0..=len {
            assert_eq!(
                b.grapheme_column(0, b.utf16_column(0, column)),
                column,
                "column {column}"
            );
        }
    }

    #[test]
    fn an_offset_inside_a_grapheme_resolves_to_its_start() {
        let b = buffer("🙂x\n");
        // Offset 1 is the emoji's low surrogate — not a position a buffer
        // column can name, so it must not run past the grapheme.
        assert_eq!(b.grapheme_column(0, 1), 0);
        assert_eq!(b.grapheme_column(0, 2), 1);
    }

    #[test]
    fn out_of_range_input_clamps_instead_of_panicking() {
        let b = buffer("ab\n");
        assert_eq!(b.utf16_column(0, 99), 2);
        assert_eq!(b.grapheme_column(0, 99), 2);
        // A line past the end of the buffer has no columns at all.
        assert_eq!(b.utf16_column(99, 3), 0);
        assert_eq!(b.grapheme_column(99, 3), 0);
    }
}

#[cfg(test)]
mod lsp_change_tests {
    use super::*;

    /// Apply recorded changes to a copy of the text the way a language server
    /// would, so a test can assert the server's document ends up identical to
    /// the buffer's. A wrong range desynchronises the server silently, which
    /// is the whole risk of ranged sync.
    fn replay(original: &str, changes: &[LspContentChange]) -> String {
        let mut text = original.to_string();
        for change in changes {
            let start = utf16_offset(&text, change.start_line, change.start_character);
            let end = utf16_offset(&text, change.end_line, change.end_character);
            text.replace_range(start..end, &change.text);
        }
        text
    }

    /// Byte offset for an LSP position, mirroring a server's own decoding.
    fn utf16_offset(text: &str, line: u32, character: u32) -> usize {
        let mut byte = 0;
        for _ in 0..line {
            byte += text[byte..]
                .find('\n')
                .map(|i| i + 1)
                .expect("line within text");
        }
        let mut units = 0;
        for ch in text[byte..].chars() {
            if units >= character {
                break;
            }
            units += ch.len_utf16() as u32;
            byte += ch.len_utf8();
        }
        byte
    }

    fn drained(buffer: &mut TextBuffer) -> Vec<LspContentChange> {
        buffer
            .take_lsp_changes()
            .expect("changes should be describable as ranges")
    }

    /// A replacement across lines is one change for the server, one undo
    /// step, and redone as it was.
    #[test]
    fn a_replaced_range_is_one_change_and_one_undo_step() {
        let original = "ab ц\ncd 👍🏽 ef\ngh";
        let mut buf = TextBuffer::from_text(original);
        let end = buf
            .replace_range(&Cursor::at(0, 1), &Cursor::at(1, 4), "X\nY")
            .unwrap();
        assert_eq!(buf.text(), "aX\nY ef\ngh");
        assert_eq!(end, Cursor::at(1, 1));
        let changes = drained(&mut buf);
        assert_eq!(changes.len(), 1);
        assert_eq!(replay(original, &changes), buf.text());

        buf.undo().unwrap();
        assert_eq!(buf.text(), original);
        assert!(!buf.is_modified());
        buf.redo().unwrap();
        assert_eq!(buf.text(), "aX\nY ef\ngh");
        buf.undo().unwrap();
        assert!(buf.undo().unwrap().is_none(), "one step");
    }

    #[test]
    fn typing_records_one_insertion_per_edit() {
        let mut buf = TextBuffer::from_text("");
        let mut cursor = Cursor::at(0, 0);
        for ch in ["l", "e", "t"] {
            cursor = buf.insert(&cursor, ch).unwrap();
        }
        let changes = drained(&mut buf);
        assert_eq!(changes.len(), 3);
        assert_eq!(replay("", &changes), buf.text());
        // Each insertion is zero-width at the point it happened.
        assert_eq!(
            (changes[2].start_character, changes[2].end_character),
            (2, 2)
        );
    }

    #[test]
    fn a_deletion_spans_the_removed_range() {
        let original = "hello world";
        let mut buf = TextBuffer::from_text(original);
        buf.delete_range(&Cursor::at(0, 5), &Cursor::at(0, 11))
            .unwrap();
        let changes = drained(&mut buf);
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (changes[0].start_character, changes[0].end_character),
            (5, 11)
        );
        assert!(changes[0].text.is_empty());
        assert_eq!(replay(original, &changes), buf.text());
    }

    #[test]
    fn a_newline_deletion_spans_two_lines() {
        let original = "ab\ncd";
        let mut buf = TextBuffer::from_text(original);
        // Deleting at the end of line 0 removes the newline itself.
        buf.delete_char(&Cursor::at(0, 2)).unwrap();
        let changes = drained(&mut buf);
        assert_eq!(
            (
                changes[0].start_line,
                changes[0].start_character,
                changes[0].end_line,
                changes[0].end_character
            ),
            (0, 2, 1, 0)
        );
        assert_eq!(replay(original, &changes), buf.text());
    }

    #[test]
    fn backspace_records_the_character_it_removed() {
        let original = "ab";
        let mut buf = TextBuffer::from_text(original);
        buf.backspace(&Cursor::at(0, 2)).unwrap();
        let changes = drained(&mut buf);
        assert_eq!(
            (changes[0].start_character, changes[0].end_character),
            (1, 2)
        );
        assert_eq!(replay(original, &changes), buf.text());
    }

    #[test]
    fn columns_are_utf16_not_graphemes() {
        // An emoji to the left makes the two units disagree; a grapheme column
        // here would point the server one unit short and corrupt its copy.
        let original = "🙂ab";
        let mut buf = TextBuffer::from_text(original);
        buf.delete_range(&Cursor::at(0, 1), &Cursor::at(0, 2))
            .unwrap();
        let changes = drained(&mut buf);
        assert_eq!(
            (changes[0].start_character, changes[0].end_character),
            (2, 3)
        );
        assert_eq!(replay(original, &changes), buf.text());
        assert_eq!(buf.text(), "🙂b");
    }

    #[test]
    fn a_multiline_insertion_replays_exactly() {
        let original = "fn main() {}\n";
        let mut buf = TextBuffer::from_text(original);
        buf.insert(&Cursor::at(0, 11), "\n    let x = 1;\n")
            .unwrap();
        let changes = drained(&mut buf);
        assert_eq!(replay(original, &changes), buf.text());
    }

    #[test]
    fn undo_and_redo_are_recorded_too() {
        // Undo mutates the rope directly rather than going through insert or
        // delete, so it needs its own recording or the server drifts.
        let original = "ab";
        let mut buf = TextBuffer::from_text(original);
        buf.insert(&Cursor::at(0, 2), "c").unwrap();
        let after_insert = buf.text();
        assert_eq!(replay(original, &drained(&mut buf)), after_insert);

        buf.undo().unwrap();
        assert_eq!(replay(&after_insert, &drained(&mut buf)), buf.text());

        let after_undo = buf.text();
        buf.redo().unwrap();
        assert_eq!(replay(&after_undo, &drained(&mut buf)), buf.text());
    }

    #[test]
    fn a_reload_demands_the_whole_document() {
        let mut buf = TextBuffer::from_text("a");
        buf.insert(&Cursor::at(0, 1), "b").unwrap();
        buf.request_full_lsp_sync();
        assert!(
            buf.take_lsp_changes().is_none(),
            "a full resync must discard the ranges it supersedes"
        );
        // And the demand is one-shot.
        assert_eq!(buf.take_lsp_changes(), Some(Vec::new()));
    }

    #[test]
    fn an_undrained_backlog_falls_back_to_a_full_document() {
        // Nothing drains the list while LSP is off for a buffer, so it must
        // not grow without bound.
        let mut buf = TextBuffer::from_text("");
        let mut cursor = Cursor::at(0, 0);
        for _ in 0..MAX_PENDING_LSP_CHANGES + 1 {
            cursor = buf.insert(&cursor, "x").unwrap();
        }
        assert!(buf.take_lsp_changes().is_none());
    }

    #[test]
    fn a_line_mark_follows_its_line_through_edits_and_undo() {
        let mut buf = TextBuffer::from_text("a\nb\nc\n");
        assert!(buf.toggle_line_mark(1));
        let v = buf.line_marks_version();

        // A line inserted above pushes the mark down; undo brings it back.
        buf.insert(&Cursor::at(0, 0), "new\n").unwrap();
        assert!(buf.has_line_mark(2));
        assert!(buf.line_marks_version() > v);
        buf.undo().unwrap();
        assert_eq!(buf.line_marks().iter().copied().collect::<Vec<_>>(), [1]);

        // Deleting the marked line removes the mark.
        buf.delete_range(&Cursor::at(1, 0), &Cursor::at(2, 0))
            .unwrap();
        assert!(buf.line_marks().is_empty());
    }

    #[test]
    fn line_marks_past_the_end_are_dropped() {
        let mut buf = TextBuffer::from_text("a\nb");
        buf.set_line_marks([0, 1, 7]);
        assert_eq!(buf.line_marks().iter().copied().collect::<Vec<_>>(), [0, 1]);
        assert!(!buf.toggle_line_mark(9));
        assert!(!buf.toggle_line_mark(1));
        assert!(!buf.has_line_mark(1));
    }

    fn round_trip(disk: &str) -> (LineEnding, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        std::fs::write(&path, disk).unwrap();
        let mut buf = TextBuffer::from_file(&path).unwrap();
        buf.save().unwrap();
        (buf.line_ending(), std::fs::read_to_string(&path).unwrap())
    }

    #[test]
    fn a_mostly_lf_file_stays_lf() {
        let (ending, saved) = round_trip("a\nb\r\nc\nd\n");
        assert_eq!(ending, LineEnding::LF);
        assert_eq!(saved, "a\nb\nc\nd\n");
    }

    #[test]
    fn a_mostly_crlf_file_stays_crlf() {
        let (ending, saved) = round_trip("a\r\nb\nc\r\n");
        assert_eq!(ending, LineEnding::CRLF);
        assert_eq!(saved, "a\r\nb\r\nc\r\n");
    }

    #[test]
    fn pure_files_keep_their_line_endings() {
        assert_eq!(round_trip("a\r\nb"), (LineEnding::CRLF, "a\r\nb".into()));
        assert_eq!(round_trip("a\nb\n"), (LineEnding::LF, "a\nb\n".into()));
    }

    #[test]
    fn undo_back_to_the_loaded_content_of_a_crlf_file_clears_modified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        std::fs::write(&path, "a\r\nb\r\n").unwrap();
        let mut buf = TextBuffer::from_file(&path).unwrap();

        buf.insert(&Cursor::at(0, 1), "x").unwrap();
        assert!(buf.is_modified());
        buf.undo().unwrap();
        assert!(!buf.is_modified());
        buf.redo().unwrap();
        assert!(buf.is_modified());
    }

    #[test]
    fn undo_compares_with_the_last_save_not_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.txt");
        std::fs::write(&path, "one").unwrap();
        let mut buf = TextBuffer::from_file(&path).unwrap();
        buf.insert(&Cursor::at(0, 3), " two").unwrap();
        buf.save().unwrap();

        // The disk changing behind the buffer's back does not matter.
        std::fs::write(&path, "one").unwrap();
        buf.undo().unwrap();
        assert!(buf.is_modified());
        buf.redo().unwrap();
        assert!(!buf.is_modified());
    }

    #[test]
    fn undo_back_to_the_initial_text_of_an_untitled_buffer_clears_modified() {
        let mut buf = TextBuffer::new();
        buf.insert(&Cursor::at(0, 0), "hi").unwrap();
        buf.undo().unwrap();
        assert!(!buf.is_modified());
    }

    #[test]
    fn a_buffer_marked_unsaved_stays_modified_through_undo_and_redo() {
        let mut buf = TextBuffer::new();
        buf.insert(&Cursor::at(0, 0), "hi").unwrap();
        buf.mark_unsaved();
        assert!(buf.is_modified());
        buf.undo().unwrap();
        assert!(buf.is_modified());
        buf.redo().unwrap();
        assert!(buf.is_modified());
    }

    #[test]
    fn a_tie_between_line_endings_is_saved_as_lf() {
        assert_eq!(round_trip("a\r\nb\n").0, LineEnding::LF);
    }
}
