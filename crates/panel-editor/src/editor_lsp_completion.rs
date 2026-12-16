//! LSP completion for the Editor: request/accept/filter, auto-completion scheduling, and text-edit application.

use unicode_segmentation::UnicodeSegmentation;

use termide_buffer::{columns, Cursor};

use crate::completion_popup;

use super::{CompletionTriggerKind, Editor, LspManager};

impl Editor {
    // =========================================================================
    // LSP Completion
    // =========================================================================

    /// Trigger completion popup request.
    ///
    /// This marks that completion is requested. The actual LSP request
    /// should be made by the app layer which has access to LspManager.
    pub fn trigger_completion(&mut self) {
        // Mark that completion is requested - will be picked up by app layer
        // The actual request requires LspManager which we don't have here
        self.lsp.completion_requested = true;

        // Save the start of the word as trigger column for prefix calculation
        self.lsp.completion_trigger_column = self.find_word_start_column();
    }

    /// Find the column position of the start of the current word.
    ///
    /// Used to determine the prefix when triggering completion.
    fn find_word_start_column(&self) -> usize {
        let line_text = self.buffer.line_cow(self.cursor.line).unwrap_or_default();
        word_start_column(&line_text, self.cursor.column)
    }

    /// Check if completion was requested and clear the flag.
    pub fn take_completion_request(&mut self) -> Option<(usize, usize)> {
        if self.lsp.completion_requested {
            self.lsp.completion_requested = false;
            Some((self.cursor.line, self.cursor.column))
        } else {
            None
        }
    }

    /// Request completion from LSP at current cursor position.
    pub fn request_completion(&mut self, lsp_manager: &LspManager) {
        if let Some(path) = self.buffer.file_path() {
            let character = self
                .buffer
                .utf16_column(self.cursor.line, self.cursor.column);
            self.lsp.request_completion(
                path,
                self.cursor.line,
                character,
                CompletionTriggerKind::INVOKED,
                None,
                lsp_manager,
            );
        }
    }

    /// Poll for completion response and show popup if available.
    pub fn poll_completion(&mut self) {
        if let Some(response) = self.lsp.poll_completion() {
            let mut popup = completion_popup::CompletionPopup::from_response(response);

            // Get the prefix (text between trigger column and cursor)
            let prefix = self.get_completion_prefix();
            if !prefix.is_empty() {
                popup.set_filter(&prefix);
            }

            // The latest answer stands, an empty one too: under an
            // incomplete list it replaces the list asked again for.
            self.lsp.completion_popup = (!popup.is_empty()).then_some(popup);
        }
    }

    /// Ask the server again for an incomplete list whose prefix changed
    /// since (LSP `TriggerForIncompleteCompletions`): it may hold items it
    /// left out. Several keys typed between two ticks make one request.
    /// Returns whether a request went out.
    pub fn requery_incomplete_completion(&mut self, lsp_manager: &LspManager) -> bool {
        if !std::mem::take(&mut self.lsp.completion_requery) {
            return false;
        }
        // Typed back past the start of the word: that completion is over.
        if self.cursor.column < self.lsp.completion_trigger_column {
            return false;
        }
        let Some(path) = self.buffer.file_path().map(|p| p.to_path_buf()) else {
            return false;
        };
        // The server completes the text it has: the keys typed come first.
        self.flush_lsp_changes(lsp_manager);
        let character = self
            .buffer
            .utf16_column(self.cursor.line, self.cursor.column);
        self.lsp.request_completion(
            &path,
            self.cursor.line,
            character,
            CompletionTriggerKind::TRIGGER_FOR_INCOMPLETE_COMPLETIONS,
            None,
            lsp_manager,
        );
        true
    }

    /// Get the prefix text for completion (from trigger column to cursor).
    fn get_completion_prefix(&self) -> String {
        let trigger_col = self.lsp.completion_trigger_column;
        let cursor_col = self.cursor.column;
        if cursor_col > trigger_col
            && cursor_col <= self.buffer.line_len_graphemes(self.cursor.line)
        {
            self.buffer
                .text_range(&Cursor::at(self.cursor.line, trigger_col), &self.cursor)
        } else {
            String::new()
        }
    }

    /// Accept selected completion item.
    ///
    /// Prefers the server-provided `textEdit` (replace its exact range with the
    /// new text) plus any `additionalTextEdits` (e.g. an added `use` import).
    /// Only when the item carries no `textEdit` do we fall back to the
    /// prefix-deletion heuristic — that heuristic mis-handled cases like `$va`
    /// (treats `$` as a word boundary → `$$var`) and produced duplicated text.
    pub fn accept_completion(&mut self) {
        // Pull owned data out first so the popup borrow ends before we mutate
        // the buffer.
        let resolution = self
            .lsp
            .completion_popup
            .as_ref()
            .and_then(|popup| popup.selected_resolution());

        if let Some(resolution) = resolution {
            if let Some(primary) = resolution.primary {
                // Authoritative path: apply the server's edits verbatim.
                let mut edits = Vec::with_capacity(1 + resolution.additional.len());
                edits.push(primary);
                edits.extend(resolution.additional);
                self.apply_completion_text_edits(&edits);
            } else {
                // Fallback: replace the typed prefix with the item text.
                let trigger_col = self.lsp.completion_trigger_column;
                let cursor_col = self.cursor.column;
                let chars_to_delete = cursor_col.saturating_sub(trigger_col);
                for _ in 0..chars_to_delete {
                    let _ = self.backspace();
                }
                for ch in resolution.fallback_text.chars() {
                    let _ = self.insert_char(ch);
                }
                // Side-effect edits (imports) can still accompany a textEdit-less item.
                if !resolution.additional.is_empty() {
                    self.apply_completion_text_edits(&resolution.additional);
                }
            }
        }
        self.lsp.completion_popup = None;
        self.lsp.completion_requery = false;
    }

    /// Apply a set of LSP `TextEdit`s to the buffer.
    ///
    /// Edits are applied bottom-up (descending start position) so that earlier
    /// edits don't invalidate the ranges of later ones. The cursor is placed at
    /// the end of the lowest edit (the one nearest the caret — typically the
    /// completion itself), adjusted for line shifts introduced by edits above
    /// it (e.g. an inserted `use` line).
    fn apply_completion_text_edits(&mut self, edits: &[lsp_types::TextEdit]) {
        let Some(min_line) = edits.iter().map(|e| e.range.start.line as usize).min() else {
            return;
        };

        self.buffer.begin_undo_group();
        let cursor = apply_text_edits(&mut self.buffer, edits);
        self.buffer.end_undo_group();
        if let Some(cursor) = cursor {
            self.cursor = cursor;
        }
        self.clamp_cursor();
        self.invalidate_cache_after_edit(min_line, true);
    }

    /// Apply a server-driven `WorkspaceEdit`'s `TextEdit`s to this editor's
    /// in-memory buffer — the document the language server positioned against.
    ///
    /// Used for command-based code actions (e.g. phpactor "Import class", whose
    /// edit arrives via `workspace/applyEdit`). Editing the buffer rather than
    /// the file on disk preserves unsaved changes and keeps the edit aligned
    /// with the server's coordinates; the buffer is left modified and the caller
    /// sends `didChange`. The caret stays with the text it was at, past the
    /// lines inserted above it and the text changed before it on its line.
    pub fn apply_workspace_edits(&mut self, edits: &[lsp_types::TextEdit]) {
        let Some(min_line) = edits.iter().map(|e| e.range.start.line as usize).min() else {
            return;
        };

        let edits = with_buffer_line_breaks(edits);
        let cursor = caret_after_edits(&self.buffer, &edits, self.cursor);

        // One undo step, however many edits and files the server sent.
        self.buffer.begin_undo_group();
        apply_text_edits(&mut self.buffer, &edits);
        self.buffer.end_undo_group();

        self.cursor = cursor;
        self.clamp_cursor();
        self.invalidate_cache_after_edit(min_line, true);
    }

    /// Cancel completion popup.
    pub fn cancel_completion(&mut self) {
        self.lsp.completion_popup = None;
        self.lsp.completion_requery = false;
    }

    /// Select next completion item.
    pub fn next_completion(&mut self) {
        if let Some(popup) = &mut self.lsp.completion_popup {
            popup.select_next();
        }
    }

    /// Select previous completion item.
    pub fn prev_completion(&mut self) {
        if let Some(popup) = &mut self.lsp.completion_popup {
            popup.select_prev();
        }
    }

    /// Filter completion with typed character.
    ///
    /// Also inserts the character into the buffer.
    pub fn filter_completion(&mut self, ch: char) {
        // Insert char into buffer
        let _ = self.insert_char(ch);

        // Update popup filter
        if let Some(popup) = &mut self.lsp.completion_popup {
            popup.append_filter(ch);
            if popup.is_incomplete() {
                self.lsp.completion_requery = true;
            }
            // Close popup if no matches; an incomplete list asked again
            // may bring some back.
            if popup.is_empty() {
                self.lsp.completion_popup = None;
            }
        }
    }

    /// Remove last filter character from completion.
    ///
    /// Also performs backspace in the buffer.
    pub fn backspace_completion(&mut self) {
        // Perform backspace in buffer
        let _ = self.backspace();

        // Update popup filter
        if let Some(popup) = &mut self.lsp.completion_popup {
            popup.backspace_filter();
            if popup.is_incomplete() {
                self.lsp.completion_requery = true;
            }
        }
    }

    /// Check if completion popup is open.
    pub fn has_completion_popup(&self) -> bool {
        self.lsp.completion_popup.is_some()
    }

    // =========================================================================
    // Auto-Completion Scheduling
    // =========================================================================

    /// Schedule auto-completion for the inserted character.
    ///
    /// Call this after inserting a character when auto_completion is enabled.
    /// For trigger characters (`.`, `:`, etc.), triggers immediately.
    /// For word characters, schedules delayed completion.
    pub fn schedule_auto_completion(&mut self, ch: char, lsp_manager: &LspManager) {
        // Don't schedule if popup is already open or server is loading
        if self.lsp.completion_popup.is_some() || self.lsp.server_loading {
            return;
        }

        // Prefer the trigger characters the server advertised (e.g. phpactor
        // reports `>` so `->` opens the popup); fall back to a built-in set
        // when the server hasn't reported capabilities yet or advertises none.
        // Read against the same `language_id` used to issue the request so the
        // server lookup matches.
        let server_triggers = match (self.buffer.file_path(), self.lsp.language_id.as_deref()) {
            (Some(path), Some(lang)) => lsp_manager.completion_trigger_characters(lang, path),
            _ => Vec::new(),
        };

        if char_triggers_completion(ch, &server_triggers) {
            self.trigger_completion_with_kind(
                lsp_manager,
                CompletionTriggerKind::TRIGGER_CHARACTER,
                Some(ch.to_string()),
            );
            return;
        }

        // Word characters - schedule delayed completion
        if ch.is_alphanumeric() || ch == '_' {
            self.lsp.schedule_completion();
        }
    }

    /// Trigger completion with specific trigger kind.
    fn trigger_completion_with_kind(
        &mut self,
        lsp_manager: &LspManager,
        trigger_kind: CompletionTriggerKind,
        trigger_character: Option<String>,
    ) {
        let file_path = self.file_path().map(|p| p.to_path_buf());
        if let Some(file_path) = file_path {
            // Store trigger column for prefix calculation
            self.lsp.completion_trigger_column = self.get_word_start_column();
            self.lsp.completion_requested = true;

            let character = self
                .buffer
                .utf16_column(self.cursor.line, self.cursor.column);
            self.lsp.request_completion(
                &file_path,
                self.cursor.line,
                character,
                trigger_kind,
                trigger_character,
                lsp_manager,
            );
        }
    }

    /// Check and trigger delayed auto-completion if timer expired.
    ///
    /// Call this periodically (e.g., in tick/poll).
    /// Returns true if completion was triggered.
    pub fn check_auto_completion(&mut self, lsp_manager: &LspManager, delay_ms: u64) -> bool {
        // Don't trigger if popup is open
        if self.lsp.completion_popup.is_some() {
            self.lsp.cancel_completion_timer();
            return false;
        }

        if self.lsp.check_completion_timer(delay_ms) {
            self.trigger_completion_with_kind(lsp_manager, CompletionTriggerKind::INVOKED, None);
            true
        } else {
            false
        }
    }

    /// Get the column where current word starts (for completion prefix).
    fn get_word_start_column(&self) -> usize {
        match self.buffer.line_cow(self.cursor.line) {
            Some(line_text) => word_start_column(&line_text, self.cursor.column),
            None => self.cursor.column,
        }
    }

    /// Take the last inserted character (if any) and clear it.
    ///
    /// Used by key_handler to schedule auto-completion after character insertion.
    pub fn take_last_inserted_char(&mut self) -> Option<char> {
        self.lsp.last_inserted_char.take()
    }
}

/// Grapheme column where the identifier ending at grapheme column `column`
/// of `line` starts: identifiers are letters, digits and `_`, a cluster
/// counting as its base char.
fn word_start_column(line: &str, column: usize) -> usize {
    let line = columns::trim_line_ending(line);
    let before = columns::grapheme_slice(line, 0, column);
    let word_len = before
        .graphemes(true)
        .rev()
        .take_while(|g| {
            g.chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
        .count();
    before.graphemes(true).count() - word_len
}

/// Apply LSP `TextEdit`s to `buffer`, returning where the caret should land.
///
/// Edits are applied bottom-up (descending start position) so an earlier edit
/// never shifts the range of a later one. The returned cursor follows the
/// lowest edit (nearest the caret — usually the completion text itself),
/// shifted down by the net lines that edits *above* it inserted (e.g. a `use`
/// import added at the top of the file).
fn apply_text_edits(
    buffer: &mut termide_buffer::TextBuffer,
    edits: &[lsp_types::TextEdit],
) -> Option<Cursor> {
    if edits.is_empty() {
        return None;
    }
    let edits: &[lsp_types::TextEdit] = &with_buffer_line_breaks(edits);

    let primary = edits
        .iter()
        .max_by_key(|e| (e.range.start.line, e.range.start.character))
        .cloned();

    // Apply bottom-up. For edits sharing a start position (e.g. phpactor's
    // "Import class" sends a blank line and a `use` line at the same point),
    // the later array entry is applied first so they stack in array order — the
    // descending original-index tie-break encodes that.
    let mut ordered: Vec<(usize, &lsp_types::TextEdit)> = edits.iter().enumerate().collect();
    ordered.sort_by(|(ia, a), (ib, b)| {
        (b.range.start.line, b.range.start.character, *ib).cmp(&(
            a.range.start.line,
            a.range.start.character,
            *ia,
        ))
    });

    // Every range refers to the document as it was before any edit, and the
    // server states them in UTF-16 code units, so convert them all up front
    // against the untouched buffer rather than after earlier edits have
    // already shifted the lines.
    let converted: Vec<(usize, Cursor, Cursor)> = ordered
        .iter()
        .map(|(index, edit)| {
            let start_line = edit.range.start.line as usize;
            let end_line = edit.range.end.line as usize;
            (
                *index,
                Cursor::at(
                    start_line,
                    buffer.grapheme_column(start_line, edit.range.start.character as usize),
                ),
                Cursor::at(
                    end_line,
                    buffer.grapheme_column(end_line, edit.range.end.character as usize),
                ),
            )
        })
        .collect();

    // The resulting cursor is expressed in the primary edit's coordinates, so
    // its start column has to be read off the untouched buffer too.
    let primary_start_column = primary.as_ref().map(|p| {
        let line = p.range.start.line as usize;
        buffer.grapheme_column(line, p.range.start.character as usize)
    });

    for ((_, edit), (_, start, end)) in ordered.iter().zip(&converted) {
        let _ = buffer.delete_range(start, end);
        if !edit.new_text.is_empty() {
            let _ = buffer.insert(start, &edit.new_text);
        }
    }

    primary.map(|primary| {
        let lines_added_above: i64 = edits
            .iter()
            .filter(|e| e.range.start.line < primary.range.start.line)
            .map(|e| {
                let inserted = e.new_text.matches('\n').count() as i64;
                let removed = (e.range.end.line - e.range.start.line) as i64;
                inserted - removed
            })
            .sum();
        let new_lines = primary.new_text.matches('\n').count();
        let line = (primary.range.start.line as i64 + lines_added_above + new_lines as i64).max(0)
            as usize;
        // Buffer columns are graphemes, so the inserted text is measured in
        // graphemes as well — not the chars this used to count, and not the
        // UTF-16 units the server's range was stated in.
        let column = if new_lines == 0 {
            primary_start_column.unwrap_or(0) + primary.new_text.graphemes(true).count()
        } else {
            primary
                .new_text
                .rsplit('\n')
                .next()
                .map(|s| s.graphemes(true).count())
                .unwrap_or(0)
        };
        Cursor::at(line, column)
    })
}

/// `edits` with their line breaks as the buffer keeps them: a server or a
/// plugin may send `\r\n` or a lone `\r`, which the buffer would keep as
/// text and a CRLF file would save as `\r\r\n`.
fn with_buffer_line_breaks(
    edits: &[lsp_types::TextEdit],
) -> std::borrow::Cow<'_, [lsp_types::TextEdit]> {
    if !edits.iter().any(|e| e.new_text.contains('\r')) {
        return std::borrow::Cow::Borrowed(edits);
    }
    std::borrow::Cow::Owned(
        edits
            .iter()
            .map(|e| lsp_types::TextEdit {
                range: e.range,
                new_text: e.new_text.replace("\r\n", "\n").replace('\r', "\n"),
            })
            .collect(),
    )
}

/// Where `caret` lands once `edits` are applied to `buffer`, read off the
/// buffer before they are. An edit that ends before the caret, or at it,
/// moves it by the lines and, on its own line, the columns it inserts or
/// removes; one that covers it leaves it at the end of the new text; one
/// after it leaves it alone.
fn caret_after_edits(
    buffer: &termide_buffer::TextBuffer,
    edits: &[lsp_types::TextEdit],
    caret: Cursor,
) -> Cursor {
    let column =
        |line: u32, character: u32| buffer.grapheme_column(line as usize, character as usize);
    // Bottom-up, as they are applied: an edit above the ones already
    // accounted for still has its original coordinates.
    let mut ordered: Vec<&lsp_types::TextEdit> = edits.iter().collect();
    ordered.sort_by_key(|e| std::cmp::Reverse((e.range.start.line, e.range.start.character)));
    let mut caret = caret;
    for edit in ordered {
        let start = Cursor::at(
            edit.range.start.line as usize,
            column(edit.range.start.line, edit.range.start.character),
        );
        let end = Cursor::at(
            edit.range.end.line as usize,
            column(edit.range.end.line, edit.range.end.character),
        );
        let before = |a: Cursor, b: Cursor| (a.line, a.column) <= (b.line, b.column);
        if !before(start, caret) || (start != end && caret == start) {
            continue;
        }
        let inserted_lines = edit.new_text.matches('\n').count();
        let last = edit.new_text.rsplit('\n').next().unwrap_or("");
        let text_end = Cursor::at(
            start.line + inserted_lines,
            if inserted_lines == 0 { start.column } else { 0 } + last.graphemes(true).count(),
        );
        caret = if !before(end, caret) {
            text_end
        } else if caret.line == end.line {
            Cursor::at(text_end.line, text_end.column + (caret.column - end.column))
        } else {
            Cursor::at(caret.line + text_end.line - end.line, caret.column)
        };
    }
    caret
}

/// Built-in completion trigger characters, used only when the language server
/// advertises none (or hasn't reported its capabilities yet).
const FALLBACK_TRIGGERS: &[char] = &['.', ':', '<', '('];

/// Whether typing `ch` should immediately open completion.
///
/// The server's advertised `triggerCharacters` take precedence (so e.g.
/// phpactor's `>` opens the popup right after `->`); the built-in
/// [`FALLBACK_TRIGGERS`] are used only when the server advertises none.
fn char_triggers_completion(ch: char, server_triggers: &[String]) -> bool {
    if server_triggers.is_empty() {
        FALLBACK_TRIGGERS.contains(&ch)
    } else {
        server_triggers
            .iter()
            .any(|trigger| trigger.starts_with(ch))
    }
}

#[cfg(test)]
mod incomplete_tests {
    use lsp_types::{CompletionItem, CompletionList, CompletionResponse};

    use crate::completion_popup::CompletionPopup;
    use crate::Editor;

    fn popup(is_incomplete: bool) -> CompletionPopup {
        CompletionPopup::from_response(CompletionResponse::List(CompletionList {
            is_incomplete,
            items: ["foo", "foobar", "fox"]
                .into_iter()
                .map(|label| CompletionItem {
                    label: label.into(),
                    ..Default::default()
                })
                .collect(),
        }))
    }

    /// Typing under an incomplete list asks the server again; under a
    /// complete one it only filters.
    #[test]
    fn typing_under_an_incomplete_list_asks_again() {
        let mut e = Editor::from_text("", "t".into());
        e.lsp.completion_popup = Some(popup(false));
        e.filter_completion('f');
        assert!(!e.lsp.completion_requery);

        e.lsp.completion_popup = Some(popup(true));
        e.filter_completion('o');
        assert!(e.lsp.completion_requery);
        e.lsp.completion_requery = false;
        e.backspace_completion();
        assert!(e.lsp.completion_requery);

        // No match left: the popup closes, the question still goes out.
        e.lsp.completion_requery = false;
        e.filter_completion('z');
        e.filter_completion('z');
        assert!(e.lsp.completion_popup.is_none());
        assert!(e.lsp.completion_requery);

        // Esc ends it.
        e.cancel_completion();
        assert!(!e.lsp.completion_requery);
    }
}

#[cfg(test)]
mod text_edit_tests {
    use super::apply_text_edits;
    use lsp_types::{Position, Range, TextEdit};
    use termide_buffer::TextBuffer;

    fn edit(sl: u32, sc: u32, el: u32, ec: u32, text: &str) -> TextEdit {
        TextEdit {
            range: Range::new(Position::new(sl, sc), Position::new(el, ec)),
            new_text: text.to_string(),
        }
    }

    #[test]
    fn text_edit_replaces_prefix_without_duplication() {
        // Regression for #22: typing `$va`, selecting `$var` must yield `$var`,
        // not `$$var`. The server's textEdit replaces the whole `$va`.
        let mut buffer = TextBuffer::from_text("$va");
        let cursor = apply_text_edits(&mut buffer, &[edit(0, 0, 0, 3, "$var")]);
        assert_eq!(buffer.to_string(), "$var");
        let cursor = cursor.expect("primary edit yields a cursor");
        assert_eq!((cursor.line, cursor.column), (0, 4));
    }

    /// The server states ranges in UTF-16 code units while buffer columns are
    /// graphemes. An emoji earlier on the line puts the two out of step, and
    /// reading the range as a grapheme column would then cut the wrong text.
    #[test]
    fn a_range_after_an_emoji_is_read_as_utf16() {
        // `// 🙂 ` is 5 graphemes but 6 UTF-16 code units, so the server names
        // the `Ord` starting at grapheme column 5 as character 6.
        let mut buffer = TextBuffer::from_text("// 🙂 Ord");
        let cursor = apply_text_edits(&mut buffer, &[edit(0, 6, 0, 9, "Order")]);
        assert_eq!(buffer.to_string(), "// 🙂 Order");
        let cursor = cursor.expect("primary edit yields a cursor");
        // Grapheme column 5, plus the five graphemes of `Order`.
        assert_eq!((cursor.line, cursor.column), (0, 10));
    }

    /// A combining mark diverges the same way, and turns up in source text far
    /// more often than an emoji.
    #[test]
    fn a_range_after_a_combining_accent_is_read_as_utf16() {
        // `// cafe\u{301} ` is 8 graphemes but 9 UTF-16 code units.
        let mut buffer = TextBuffer::from_text("// cafe\u{301} Ord");
        apply_text_edits(&mut buffer, &[edit(0, 9, 0, 12, "Order")]);
        assert_eq!(buffer.to_string(), "// cafe\u{301} Order");
    }

    #[test]
    fn class_prefix_is_replaced_not_appended() {
        // `Ord` -> `Order` must not become `OrdOrder`.
        let mut buffer = TextBuffer::from_text("Ord");
        apply_text_edits(&mut buffer, &[edit(0, 0, 0, 3, "Order")]);
        assert_eq!(buffer.to_string(), "Order");
    }

    #[test]
    fn phpactor_import_two_inserts_at_same_position() {
        // phpactor "Import class" pushes two zero-width inserts at the SAME
        // position (a blank line, then the `use` line). They must stack in array
        // order and leave every other line — notably the usage — untouched.
        let mut buffer = TextBuffer::from_text(
            "<?php\n\nnamespace App;\n\nclass C\n{\n    public function i() { return Order::where(); }\n}\n",
        );
        let edits = vec![
            edit(2, 14, 2, 14, "\n"),
            edit(2, 14, 2, 14, "\nuse App\\Models\\Order\\Order;"),
        ];
        apply_text_edits(&mut buffer, &edits);
        let text = buffer.to_string();
        assert!(
            text.contains("namespace App;\n\nuse App\\Models\\Order\\Order;\n\nclass C"),
            "import misplaced:\n{text}"
        );
        assert!(
            text.contains("return Order::where();"),
            "usage lost:\n{text}"
        );
    }

    #[test]
    fn additional_edits_apply_and_cursor_shifts_below_inserted_lines() {
        // Completion at the bottom plus a `use` import inserted at the top:
        // both land, and the caret follows the completion, shifted down by the
        // line the import added.
        let mut buffer = TextBuffer::from_text("<?php\n\nOrd");
        let edits = vec![
            edit(2, 0, 2, 3, "Order"),             // the completion (line 2)
            edit(1, 0, 1, 0, "use App\\Order;\n"), // import added above (line 1)
        ];
        let cursor = apply_text_edits(&mut buffer, &edits).expect("cursor");
        assert_eq!(buffer.to_string(), "<?php\nuse App\\Order;\n\nOrder");
        // Completion was on line 2; the import added one line above it -> line 3.
        assert_eq!((cursor.line, cursor.column), (3, 5));
    }

    /// A server's `\r\n` or lone `\r` goes into the buffer as the `\n` it
    /// keeps, and the caret counts the lines it made.
    #[test]
    fn the_line_breaks_of_an_edit_become_the_buffers() {
        let mut buffer = TextBuffer::from_text("a\nb");
        let cursor = apply_text_edits(&mut buffer, &[edit(1, 0, 1, 0, "x\r\ny\rz")]).unwrap();
        assert_eq!(buffer.to_string(), "a\nx\ny\nzb");
        assert_eq!((cursor.line, cursor.column), (3, 1));
    }
}

#[cfg(test)]
mod workspace_edit_tests {
    use lsp_types::{Position, Range, TextEdit};
    use termide_buffer::Cursor;

    use crate::Editor;

    fn edit(sl: u32, sc: u32, el: u32, ec: u32, text: &str) -> TextEdit {
        TextEdit {
            range: Range::new(Position::new(sl, sc), Position::new(el, ec)),
            new_text: text.to_string(),
        }
    }

    fn caret_after(
        text: &str,
        caret: (usize, usize),
        edits: &[TextEdit],
    ) -> (String, usize, usize) {
        let mut e = Editor::from_text(text, "t".into());
        e.cursor = Cursor::at(caret.0, caret.1);
        e.apply_workspace_edits(edits);
        (e.buffer.to_string(), e.cursor.line, e.cursor.column)
    }

    /// Text changed before the caret on its line moves it along with the
    /// text it was at, not only lines added above.
    #[test]
    fn the_caret_follows_its_text_on_its_own_line() {
        // `let x=1;` with the caret before `1`: a formatter spacing `=`.
        let (text, line, column) = caret_after("let x=1;", (0, 6), &[edit(0, 5, 0, 6, " = ")]);
        assert_eq!(text, "let x = 1;");
        assert_eq!((line, column), (0, 8));

        // Removed before it: back by as much.
        let (_, line, column) = caret_after("    foo();", (0, 7), &[edit(0, 0, 0, 4, "")]);
        assert_eq!((line, column), (0, 3));

        // After it: left alone.
        let (_, line, column) = caret_after("ab cd", (0, 1), &[edit(0, 3, 0, 5, "xyz")]);
        assert_eq!((line, column), (0, 1));
    }

    /// A line break inserted before the caret on its line takes it to the
    /// new line; lines joined above take it up, its column kept.
    #[test]
    fn the_caret_follows_its_text_across_lines() {
        let (text, line, column) = caret_after("f(a, b)", (0, 5), &[edit(0, 4, 0, 5, "\n  ")]);
        assert_eq!(text, "f(a,\n  b)");
        assert_eq!((line, column), (1, 2));

        let (text, line, column) = caret_after(
            "a\n\n\nxy",
            (3, 1),
            &[edit(0, 1, 2, 0, ""), edit(3, 0, 3, 0, "> ")],
        );
        assert_eq!(text, "a\n> xy");
        assert_eq!((line, column), (1, 3));
    }

    /// Inside a replaced range the caret goes to the end of the new text.
    #[test]
    fn a_caret_inside_a_replaced_range_lands_at_its_end() {
        let (_, line, column) = caret_after("foo(bar)", (0, 5), &[edit(0, 4, 0, 7, "baz, q")]);
        assert_eq!((line, column), (0, 10));
    }

    /// A CRLF file keeps one `\r\n` per line after a server's edit that
    /// spells its line breaks so: they were saved as `\r\r\n`.
    #[test]
    fn a_crlf_file_saved_after_an_edit_keeps_single_line_breaks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let mut e = Editor::open_file_with_config(path.clone(), Default::default()).unwrap();
        e.apply_workspace_edits(&[edit(1, 0, 1, 0, "new\r\n")]);
        e.save().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"one\r\nnew\r\ntwo\r\n");
    }
}

#[cfg(test)]
mod word_start_tests {
    use super::word_start_column;

    #[test]
    fn the_word_start_counts_graphemes_not_chars() {
        assert_eq!(word_start_column("foo.bar", 7), 4);
        assert_eq!(word_start_column("🇩🇪 caf", 5), 2);
        assert_eq!(word_start_column("x = cafe\u{301}", 8), 4);
        assert_eq!(word_start_column("abc\n", 99), 0);
        assert_eq!(word_start_column("", 3), 0);
    }
}

#[cfg(test)]
mod completion_trigger_tests {
    use super::char_triggers_completion;

    #[test]
    fn server_trigger_characters_take_precedence() {
        // phpactor-style triggers: `->` (the `>`) and `::` (the `:`).
        let triggers = vec![">".to_string(), ":".to_string()];
        assert!(char_triggers_completion('>', &triggers));
        assert!(char_triggers_completion(':', &triggers));
        // `.` is a fallback trigger but NOT advertised here, so it must not fire.
        assert!(!char_triggers_completion('.', &triggers));
        assert!(!char_triggers_completion('a', &triggers));
    }

    #[test]
    fn falls_back_when_server_advertises_none() {
        let none: Vec<String> = Vec::new();
        assert!(char_triggers_completion('.', &none));
        assert!(char_triggers_completion(':', &none));
        assert!(!char_triggers_completion('>', &none));
        assert!(!char_triggers_completion('a', &none));
    }
}
