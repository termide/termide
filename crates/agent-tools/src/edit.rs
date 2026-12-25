//! `edit`: search/replace with a unique anchor.
//!
//! Matching runs in three passes of decreasing strictness: exact text, then
//! lines compared without trailing whitespace, then lines compared without
//! any surrounding whitespace (the replacement is re-indented to the file).
//! Each pass only runs when the previous one found nothing, so an exact
//! anchor always behaves exactly. Line endings and a UTF-8 BOM are preserved.

use std::ops::Range;

use serde_json::{json, Value};
use similar::{DiffOp, TextDiff};
use termide_agent_core::ToolText;
use termide_agent_core::{CancelToken, Tool, ToolCall, ToolContext, ToolResultMessage, ToolUpdate};

use crate::args::{ensure_not_special, optional_bool, required_str, resolve_path};

/// Diffs longer than this stay in `details` only.
const INLINE_DIFF_LIMIT: usize = 4 * 1024;

pub struct EditTool;

impl Tool for EditTool {
    fn name(&self) -> &str {
        "edit"
    }

    fn description(&self) -> &str {
        &ToolText::seed("edit").description
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "File path, absolute or relative to the working directory" },
                "old_string": { "type": "string", "description": "Text to find; must be unique in the file unless replace_all is set" },
                "new_string": { "type": "string", "description": "Replacement text" },
                "replace_all": { "type": "boolean", "description": "Replace every occurrence (default false)" }
            },
            "required": ["path", "old_string", "new_string"]
        })
    }

    fn prompt_snippet(&self) -> Option<&str> {
        ToolText::seed("edit").snippet.as_deref()
    }

    fn prompt_guidelines(&self) -> &[String] {
        &ToolText::seed("edit").guidelines
    }

    fn execute(
        &self,
        call: &ToolCall,
        ctx: &ToolContext,
        _on_update: &mut dyn FnMut(ToolUpdate),
        cancel: &CancelToken,
    ) -> ToolResultMessage {
        match edit(call, ctx) {
            Ok((mut text, details)) => {
                if let Some(path) = details["path"].as_str() {
                    let diff = details["diff"].as_str();
                    text.extend(crate::lsp::errors_after_change(path.as_ref(), diff, cancel));
                }
                ToolResultMessage::text(call, text).with_details(details)
            }
            Err(message) => ToolResultMessage::error(call, message),
        }
    }
}

fn edit(call: &ToolCall, ctx: &ToolContext) -> Result<(String, Value), String> {
    let raw_path = required_str(call, "path")?;
    let path = resolve_path(ctx, raw_path)?;
    let old = required_str(call, "old_string")?;
    let new = required_str(call, "new_string")?;
    let replace_all = optional_bool(call, "replace_all")?;

    if old.is_empty() {
        return Err("`old_string` is empty; use `write` to create or replace a file".into());
    }
    if old == new {
        return Err("`old_string` and `new_string` are identical".into());
    }

    ensure_not_special(&path)?;
    let original = std::fs::read_to_string(&path).map_err(|error| {
        format!(
            "cannot read {}: {error}. `edit` needs an existing text file; use `write` for new files",
            path.display()
        )
    })?;

    let (bom, body) = match original.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", original.as_str()),
    };
    // Matching runs on `\n` endings; each line gets its own ending back when
    // the file is written, so a file mixing both keeps them.
    let haystack = normalize(body);
    let needle = normalize(old);
    let replacement = normalize(new);

    let matches = find_matches(&haystack, &needle);
    if matches.is_empty() {
        return Err(format!(
            "`old_string` was not found in {}. Read the file again and copy the text exactly.",
            path.display()
        ));
    }
    if matches.len() > 1 && !replace_all {
        return Err(format!(
            "`old_string` matches {} places in {}. Add surrounding lines to make it unique, or set replace_all.",
            matches.len(),
            path.display()
        ));
    }

    let mut updated = haystack.clone();
    for found in matches.iter().rev() {
        let text = found.replacement(&haystack, &needle, &replacement);
        updated.replace_range(found.range.clone(), &text);
    }

    let diff = TextDiff::from_lines(haystack.as_str(), updated.as_str());
    let first_changed_line = diff
        .ops()
        .iter()
        .find(|op| !matches!(op, DiffOp::Equal { .. }))
        .map(|op| op.old_range().start + 1);
    let unified = diff
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{raw_path}"), &format!("b/{raw_path}"))
        .to_string();

    let mut output = String::from(bom);
    output.push_str(&restore_endings(body, &haystack, &updated));
    termide_fsutil::write_atomic(&path, output.as_bytes())
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;

    let strategy = matches[0].strategy.label();
    let mut text = format!(
        "Edited {} ({} replacement{}{}).",
        path.display(),
        matches.len(),
        if matches.len() == 1 { "" } else { "s" },
        if strategy.is_empty() {
            String::new()
        } else {
            format!(", matched {strategy}")
        }
    );
    if unified.len() <= INLINE_DIFF_LIMIT {
        text.push_str("\n\n");
        text.push_str(&unified);
    } else {
        text.push_str(" The diff is too large to show inline.");
    }

    Ok((
        text,
        json!({
            "path": path,
            "replacements": matches.len(),
            "strategy": strategy,
            "first_changed_line": first_changed_line,
            "diff": unified
        }),
    ))
}

fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// `updated`, the edited `haystack`, with the line endings of `original`
/// (the file before [`normalize`]) put back: a line the edit left alone
/// keeps its own, a line in place of others takes theirs in order (the last
/// one's past their count), and an inserted line takes the one of the line
/// before it, or after it at the start of the file.
fn restore_endings(original: &str, haystack: &str, updated: &str) -> String {
    if !original.contains("\r\n") {
        return updated.to_string();
    }
    if !original.replace("\r\n", "").contains('\n') {
        // CRLF throughout.
        return updated.replace('\n', "\r\n");
    }
    let crlf: Vec<bool> = original
        .split_inclusive('\n')
        .map(|line| line.ends_with("\r\n"))
        .collect();
    let old_lines: Vec<&str> = haystack.split_inclusive('\n').collect();
    let new_lines: Vec<&str> = updated.split_inclusive('\n').collect();
    let ending_at = |index: usize| crlf.get(index).copied().unwrap_or(false);
    let mut out = String::with_capacity(updated.len() + updated.len() / 16);
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, &old_lines, &new_lines) {
        let old = op.old_range();
        for (offset, line) in new_lines[op.new_range()].iter().enumerate() {
            let crlf_here = match op {
                DiffOp::Equal { .. } => ending_at(old.start + offset),
                DiffOp::Replace { .. } => ending_at((old.start + offset).min(old.end - 1)),
                DiffOp::Insert { .. } if old.start > 0 => ending_at(old.start - 1),
                DiffOp::Insert { .. } => ending_at(old.start),
                // A deletion adds no lines.
                DiffOp::Delete { .. } => false,
            };
            match line.strip_suffix('\n') {
                Some(text) if crlf_here => {
                    out.push_str(text);
                    out.push_str("\r\n");
                }
                _ => out.push_str(line),
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strategy {
    Exact,
    TrailingWhitespace,
    Indentation,
}

impl Strategy {
    fn label(self) -> &'static str {
        match self {
            Self::Exact => "",
            Self::TrailingWhitespace => "ignoring trailing whitespace",
            Self::Indentation => "ignoring indentation",
        }
    }
}

#[derive(Debug)]
struct Found {
    range: Range<usize>,
    strategy: Strategy,
}

impl Found {
    fn replacement(&self, haystack: &str, needle: &str, replacement: &str) -> String {
        match self.strategy {
            Strategy::Exact => replacement.to_string(),
            Strategy::TrailingWhitespace | Strategy::Indentation => {
                // Line-based passes drop a trailing newline from the needle,
                // so the replacement must drop it as well.
                let replacement = if needle.ends_with('\n') {
                    replacement.strip_suffix('\n').unwrap_or(replacement)
                } else {
                    replacement
                };
                if self.strategy == Strategy::TrailingWhitespace {
                    return replacement.to_string();
                }
                let matched = &haystack[self.range.clone()];
                let file_indent = leading_whitespace(matched);
                let needle_indent = leading_whitespace(needle);
                reindent(replacement, needle_indent, file_indent)
            }
        }
    }
}

fn leading_whitespace(text: &str) -> &str {
    let end = text
        .find(|c: char| c != ' ' && c != '\t')
        .unwrap_or(text.len());
    &text[..end]
}

/// Swap `from` for `to` at the start of every non-blank line of `text`. A
/// line indented less than `from` keeps its outdent relative to it: a
/// `return` after a block stays out of the block.
fn reindent(text: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if line.trim().is_empty() {
            out.push_str(line);
        } else if let Some(rest) = line.strip_prefix(from) {
            out.push_str(to);
            out.push_str(rest);
        } else {
            let indent = leading_whitespace(line);
            out.push_str(&outdented(indent, from, to));
            out.push_str(&line[indent.len()..]);
        }
    }
    out
}

/// The file's indentation for a line indented `indent` where the needle's
/// first line was indented `from` and the file's `to`, `indent` being less
/// than `from`.
fn outdented(indent: &str, from: &str, to: &str) -> String {
    let Some(dropped) = from.strip_prefix(indent) else {
        // Not on the needle's indentation at all: the first line's it is.
        return to.to_string();
    };
    if let Some(kept) = to.strip_suffix(dropped) {
        return kept.to_string();
    }
    // Different indentation characters (spaces for tabs, or another
    // width): scale the depth, when both are of one character each.
    let uniform = |text: &str| {
        let mut chars = text.chars();
        let first = chars.next()?;
        chars.all(|c| c == first).then_some(first)
    };
    match (uniform(from), uniform(to)) {
        (Some(_), Some(unit)) => {
            let depth = (to.len() * indent.len() + from.len() / 2) / from.len();
            unit.to_string().repeat(depth)
        }
        // Already at the margin, or mixed: the first line's indentation.
        _ => to.to_string(),
    }
}

fn find_matches(haystack: &str, needle: &str) -> Vec<Found> {
    let exact = find_exact(haystack, needle);
    if !exact.is_empty() {
        return exact;
    }
    let lenient = find_by_lines(haystack, needle, Strategy::TrailingWhitespace);
    if !lenient.is_empty() {
        return lenient;
    }
    find_by_lines(haystack, needle, Strategy::Indentation)
}

fn find_exact(haystack: &str, needle: &str) -> Vec<Found> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(index) = haystack[from..].find(needle) {
        let start = from + index;
        found.push(Found {
            range: start..start + needle.len(),
            strategy: Strategy::Exact,
        });
        from = start + needle.len();
    }
    found
}

fn find_by_lines(haystack: &str, needle: &str, strategy: Strategy) -> Vec<Found> {
    let compare = |a: &str, b: &str| match strategy {
        Strategy::Exact => a == b,
        Strategy::TrailingWhitespace => a.trim_end() == b.trim_end(),
        Strategy::Indentation => a.trim() == b.trim(),
    };
    let needle = needle.strip_suffix('\n').unwrap_or(needle);
    let needle_lines: Vec<&str> = needle.split('\n').collect();
    if needle_lines.iter().all(|line| line.trim().is_empty()) {
        return Vec::new();
    }

    let mut starts = Vec::new();
    let mut lines = Vec::new();
    let mut position = 0;
    for line in haystack.split('\n') {
        starts.push(position);
        lines.push(line);
        position += line.len() + 1;
    }

    let mut found = Vec::new();
    let window = needle_lines.len();
    let mut index = 0;
    while index + window <= lines.len() {
        let hit = (0..window).all(|offset| compare(lines[index + offset], needle_lines[offset]));
        if hit {
            let last = index + window - 1;
            found.push(Found {
                range: starts[index]..starts[last] + lines[last].len(),
                strategy,
            });
            index += window;
        } else {
            index += 1;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &std::path::Path, args: Value) -> ToolResultMessage {
        let call = ToolCall {
            id: "e".into(),
            name: "edit".into(),
            arguments: args,
            extra_content: None,
        };
        let ctx = ToolContext::new(dir.to_path_buf());
        EditTool.execute(&call, &ctx, &mut |_| {}, &CancelToken::new())
    }

    fn file(dir: &std::path::Path, content: &str) -> std::path::PathBuf {
        let path = dir.join("f.rs");
        std::fs::write(&path, content).unwrap();
        path
    }

    /// An edit replaces the file whole through a symlink and keeps the
    /// target's permissions (an executable script stays executable).
    #[cfg(unix)]
    #[test]
    fn edits_atomically_through_a_symlink_keeping_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let real = file(dir.path(), "echo old\n");
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink("f.rs", dir.path().join("link.rs")).unwrap();
        let result = run(
            dir.path(),
            json!({ "path": "link.rs", "old_string": "old", "new_string": "new" }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "echo new\n");
        assert!(std::fs::symlink_metadata(dir.path().join("link.rs"))
            .unwrap()
            .file_type()
            .is_symlink());
        let mode = std::fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[test]
    fn exact_unique_match_is_replaced_and_diffed() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), "fn a() {}\nfn b() {}\n");
        let result = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "fn b() {}", "new_string": "fn c() {}" }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "fn a() {}\nfn c() {}\n"
        );
        let text = result.plain_text();
        assert!(text.starts_with("Edited"));
        assert!(text.contains("-fn b() {}\n+fn c() {}"));
        let details = result.details.unwrap();
        assert_eq!(details["first_changed_line"], 2);
        assert_eq!(details["strategy"], "");
    }

    #[test]
    fn ambiguous_anchor_is_refused_unless_replace_all() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), "x = 1\ny = 1\n");
        let refused = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "= 1", "new_string": "= 2" }),
        );
        assert!(refused.is_error);
        assert!(refused.plain_text().contains("matches 2 places"));

        let all = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "= 1", "new_string": "= 2", "replace_all": true }),
        );
        assert!(!all.is_error);
        assert_eq!(std::fs::read_to_string(path).unwrap(), "x = 2\ny = 2\n");
        assert_eq!(all.details.unwrap()["replacements"], 2);
    }

    #[test]
    fn missing_anchor_and_degenerate_arguments_are_errors() {
        let dir = tempfile::tempdir().unwrap();
        file(dir.path(), "hello\n");
        let missing = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "bye", "new_string": "x" }),
        );
        assert!(missing.plain_text().contains("was not found"));
        let same = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "hello", "new_string": "hello" }),
        );
        assert!(same.plain_text().contains("identical"));
        let empty = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "", "new_string": "x" }),
        );
        assert!(empty.plain_text().contains("`write`"));
        let absent = run(
            dir.path(),
            json!({ "path": "missing.rs", "old_string": "a", "new_string": "b" }),
        );
        assert!(absent.plain_text().contains("cannot read"));
    }

    #[test]
    fn trailing_whitespace_differences_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), "let a = 1;   \nlet b = 2;\n");
        let result = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "let a = 1;\nlet b = 2;\n", "new_string": "let a = 10;\nlet b = 2;\n" }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "let a = 10;\nlet b = 2;\n"
        );
        assert_eq!(
            result.details.unwrap()["strategy"],
            "ignoring trailing whitespace"
        );
    }

    #[test]
    fn indentation_differences_are_tolerated_and_reindented() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(
            dir.path(),
            "fn main() {\n        if x {\n            go();\n        }\n}\n",
        );
        let result = run(
            dir.path(),
            json!({
                "path": "f.rs",
                "old_string": "if x {\n    go();\n}",
                "new_string": "if x {\n    go();\n    stop();\n}"
            }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "fn main() {\n        if x {\n            go();\n            stop();\n        }\n}\n"
        );
        assert_eq!(result.details.unwrap()["strategy"], "ignoring indentation");
    }

    /// A replacement line indented less than the needle's first line keeps
    /// that outdent in the file: the `return` stays out of the `if`.
    #[test]
    fn a_reindented_replacement_keeps_its_relative_outdent() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(
            dir.path(),
            "def f(xs):\n    for x in xs:\n        if x:\n            go(x)\n",
        );
        let result = run(
            dir.path(),
            json!({
                "path": "f.rs",
                "old_string": "    if x:\n        go(x)",
                "new_string": "    if x:\n        go(x)\nreturn xs"
            }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "def f(xs):\n    for x in xs:\n        if x:\n            go(x)\n    return xs\n"
        );
        // Spaces in the needle, tabs in the file: the depth is scaled.
        assert_eq!(outdented("    ", "        ", "\t\t"), "\t");
        assert_eq!(outdented("", "    ", "\t"), "");
        // Already at the file's margin, the line can go no further out.
        assert_eq!(outdented("", "    ", ""), "");
    }

    #[test]
    fn crlf_and_bom_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), "\u{feff}one\r\ntwo\r\nthree\r\n");
        let result = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "two\n", "new_string": "2\n" }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            "\u{feff}one\r\n2\r\nthree\r\n"
        );
    }

    #[test]
    fn a_mixed_file_keeps_each_lines_ending() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), "one\r\ntwo\nthree\r\nfour\nfive\r\n");
        // A line replaced in place keeps its ending; lines added take the
        // ending of the line they replace or follow; the rest stay as they were.
        let result = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "two\nthree\n", "new_string": "2\n2.5\n3\n" }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "one\r\n2\n2.5\r\n3\r\nfour\nfive\r\n"
        );
        let result = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "four\n", "new_string": "four\nfour and a half\n" }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "one\r\n2\n2.5\r\n3\r\nfour\nfour and a half\nfive\r\n"
        );
    }

    #[test]
    fn an_lf_file_stays_lf_and_a_lone_cr_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = file(dir.path(), "a\rb\nc\n");
        let result = run(
            dir.path(),
            json!({ "path": "f.rs", "old_string": "c", "new_string": "d\ne" }),
        );
        assert!(!result.is_error, "{}", result.plain_text());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\rb\nd\ne\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_is_refused_without_blocking() {
        use crate::args::test_support::{make_fifo, within_seconds};
        let dir = tempfile::tempdir().unwrap();
        make_fifo(&dir.path().join("pipe"));
        let cwd = dir.path().to_path_buf();
        let result = within_seconds(move || {
            run(
                &cwd,
                json!({ "path": "pipe", "old_string": "a", "new_string": "b" }),
            )
        });
        assert!(result.is_error);
        assert!(
            result.plain_text().contains("named pipe"),
            "{}",
            result.plain_text()
        );
    }
}
