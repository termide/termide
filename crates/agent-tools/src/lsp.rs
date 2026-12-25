//! What the language server says of a file `edit` or `write` just changed:
//! its errors, appended to the tool's result so the agent sees a mistake in
//! the same step that made it, as opencode, Crush and Claude Code do. The
//! tools hold no LSP machinery: the app installs the check that tells the
//! server and waits for its answer. Without one (headless mode, a test) the
//! result says nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, RwLock};

use serde_json::Value;
use termide_agent_core::late::{self, Late};
use termide_agent_core::{CancelToken, RwLockExt};

/// An error a language server reports in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileError {
    /// 1-based line.
    pub line: u32,
    /// 1-based column.
    pub column: u32,
    pub message: String,
    /// The tool that reports it: `rustc`, `Pyright`...
    pub source: Option<String>,
    pub code: Option<String>,
}

/// The server's answer for a changed file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LspReport {
    /// The file's errors after the change.
    pub errors: Vec<FileError>,
    /// Its errors before the change, when they are known: only the errors
    /// that came with the change are then shown.
    pub before: Option<Vec<FileError>>,
    /// The server was still at work on the file as it was before the change:
    /// an error missing from `before` may be an old one all the same, and is
    /// not called new.
    pub before_unfinished: bool,
}

impl LspReport {
    /// Whether what it adds to `before` is known to be the change's.
    fn tells_new(&self) -> bool {
        self.before.is_some() && !self.before_unfinished
    }
}

/// What a check has to say when its time is up.
#[derive(Debug, Default)]
pub struct LspAnswer {
    pub report: LspReport,
    /// Where the file's errors come from once the server, still at work, is
    /// through with it; closed without any when it never is.
    pub late: Option<Receiver<Vec<FileError>>>,
}

/// Tells the language server the file changed and waits for its errors;
/// `None` when no server answered for it in time.
pub type LspCheck = Arc<dyn Fn(&Path, &CancelToken) -> Option<LspAnswer> + Send + Sync>;

/// Errors listed at most; the rest are counted.
const SHOWN: usize = 20;

static CHECK: RwLock<Option<LspCheck>> = RwLock::new(None);

/// Install the check `edit` and `write` run on the file they changed.
pub fn set_lsp_check(check: LspCheck) {
    *CHECK.write_ok() = Some(check);
}

/// Add to the result of a change — its `text` and `details` — the errors
/// the language server reports in the file, if any. A server still at work
/// may find more: the agent is told, and the rest comes with the result of
/// a later call (see [`termide_agent_core::late`]).
pub(crate) fn add_errors(text: &mut String, details: &mut Value, cancel: &CancelToken) {
    let Some(path) = details["path"].as_str().map(PathBuf::from) else {
        return;
    };
    let Some(check) = CHECK.read_ok().clone() else {
        return;
    };
    let Some(LspAnswer { report, late }) = check(&path, cancel) else {
        return;
    };
    let diff = details["diff"].as_str().unwrap_or_default().to_string();
    text.extend(describe(&report, &diff));
    let Some(late) = late else {
        return;
    };
    text.push_str(
        "\n\nThe language server is still checking this file; the errors it finds are added to \
         the result of a later tool call.",
    );
    let told_new = report.tells_new();
    let told = told(report, &diff);
    details[late::TICKET] = late::promise(Box::new(move || match late.try_recv() {
        Ok(errors) => Late::Ready(describe_late(&path, &told, &errors, told_new)),
        Err(TryRecvError::Empty) => Late::Pending,
        Err(TryRecvError::Disconnected) => Late::Gone,
    }))
    .into();
}

/// What the agent needs no word of any more once it read `report`: the
/// errors the file had, where they are now, and the ones listed.
fn told(report: LspReport, diff: &str) -> Vec<FileError> {
    let Some(before) = report.before else {
        return report.errors;
    };
    let new: Vec<FileError> = (new_errors(&before, &report.errors, diff).into_iter())
        .cloned()
        .collect();
    let mut told = before;
    for error in &mut told {
        error.line = line_after(diff, error.line).unwrap_or(error.line);
    }
    told.extend(new);
    told
}

/// The server's last word on `path`, whose `told` errors the agent knows.
fn describe_late(path: &Path, told: &[FileError], errors: &[FileError], told_new: bool) -> String {
    let more = new_errors(told, errors, "");
    let path = path.display();
    if more.is_empty() {
        return format!(
            "The language server has checked {path} after your change: no more errors."
        );
    }
    let mut text = format!(
        "The language server has checked {path} after your change and reports {} more {}error{}:",
        more.len(),
        if told_new { "new " } else { "" },
        if more.len() == 1 { "" } else { "s" },
    );
    list(&more, &mut text);
    text
}

/// The errors of `report` as the agent reads them: the new ones when the
/// errors before the change are known, every one otherwise.
fn describe(report: &LspReport, diff: &str) -> Option<String> {
    let (shown, kept) = match &report.before {
        Some(before) => {
            let new = new_errors(before, &report.errors, diff);
            let kept = report.errors.len() - new.len();
            (new, kept)
        }
        None => (report.errors.iter().collect(), 0),
    };
    if shown.is_empty() {
        return None;
    }
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    let mut text = format!(
        "\n\nThe language server reports {} {}error{} in this file:",
        shown.len(),
        if report.tells_new() { "new " } else { "" },
        plural(shown.len())
    );
    list(&shown, &mut text);
    if kept > 0 {
        text.push_str(&format!(
            "\n{kept} error{} that {} there before the change {} not listed.",
            plural(kept),
            if kept == 1 { "was" } else { "were" },
            if kept == 1 { "is" } else { "are" }
        ));
    }
    Some(text)
}

/// Add a line for each of `errors` to `text`, the first [`SHOWN`] of them.
fn list(errors: &[&FileError], text: &mut String) {
    for error in errors.iter().take(SHOWN) {
        let mut lines = error.message.trim_end().lines();
        let first = lines.next().unwrap_or_default();
        text.push_str(&format!("\n  {}:{} {first}", error.line, error.column));
        match (&error.source, &error.code) {
            (Some(source), Some(code)) => text.push_str(&format!(" ({source} {code})")),
            (Some(label), None) | (None, Some(label)) => text.push_str(&format!(" ({label})")),
            (None, None) => {}
        }
        // A message of several lines keeps the rest under its first.
        for line in lines {
            text.push_str(&format!("\n    {line}"));
        }
    }
    if errors.len() > SHOWN {
        text.push_str(&format!("\n  ...and {} more", errors.len() - SHOWN));
    }
}

/// The errors of `after` that `before` did not have. Errors are told apart
/// by what they say, not where: a change moves the lines below it. Only
/// what another tool says of the same place under the same code is the old
/// error too: rust-analyzer finds an error by itself, and rustc words it
/// its own way once its slower check is over.
fn new_errors<'a>(before: &[FileError], after: &'a [FileError], diff: &str) -> Vec<&'a FileError> {
    let key = |e: &FileError| (e.message.clone(), e.source.clone(), e.code.clone());
    let mut old: HashMap<_, usize> = HashMap::new();
    for error in before {
        *old.entry(key(error)).or_default() += 1;
    }
    after
        .iter()
        .filter(|error| match old.get_mut(&key(error)) {
            Some(left) if *left > 0 => {
                *left -= 1;
                false
            }
            _ => true,
        })
        .filter(|error| {
            !before.iter().any(|old| {
                old.code.is_some()
                    && old.code == error.code
                    && old.source != error.source
                    && old.column == error.column
                    && line_after(diff, old.line) == Some(error.line)
            })
        })
        .collect()
}

/// Where the 1-based `line` of the old text is once the unified `diff` is
/// applied; `None` for a line the change took out or replaced.
fn line_after(diff: &str, line: u32) -> Option<u32> {
    let (mut old, mut new) = (1u32, 1u32);
    let mut in_hunk = false;
    for text in diff.lines() {
        if let Some((old_start, new_start)) = hunk_start(text) {
            if line < old_start {
                break;
            }
            (old, new) = (old_start, new_start);
            in_hunk = true;
        } else if in_hunk {
            match text.as_bytes().first() {
                Some(b'+') => new += 1,
                Some(b'-') if old == line => return None,
                Some(b'-') => old += 1,
                // "\ No newline at end of file" is no line of either text.
                Some(b'\\') => {}
                _ if old == line => return Some(new),
                _ => (old, new) = (old + 1, new + 1),
            }
        }
    }
    // Between hunks and past the last, the lines keep their distance.
    Some(new + (line - old))
}

/// The first line of either text a `@@ -3,7 +3,8 @@` header names. A side
/// without lines names the line before it.
fn hunk_start(header: &str) -> Option<(u32, u32)> {
    let mut sides = header.strip_prefix("@@ -")?.split(' ');
    let start = |side: &str| {
        let (start, count) = side.split_once(',').unwrap_or((side, "1"));
        let start: u32 = start.parse().ok()?;
        Some(if count == "0" { start + 1 } else { start })
    };
    let old = start(sides.next()?)?;
    let new = start(sides.next()?.strip_prefix('+')?)?;
    Some((old, new))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(line: u32, message: &str) -> FileError {
        FileError {
            line,
            column: 5,
            message: message.into(),
            source: Some("rustc".into()),
            code: Some("E0308".into()),
        }
    }

    /// With nothing known of the file before, every error is listed.
    #[test]
    fn every_error_is_listed_when_nothing_was_known_before() {
        let report = LspReport {
            errors: vec![
                error(3, "mismatched types\nexpected `u32`, found `&str`"),
                error(9, "unknown name"),
            ],
            before: None,
            before_unfinished: false,
        };
        assert_eq!(
            describe(&report, "").unwrap(),
            "\n\nThe language server reports 2 errors in this file:\
             \n  3:5 mismatched types (rustc E0308)\
             \n    expected `u32`, found `&str`\
             \n  9:5 unknown name (rustc E0308)"
        );
    }

    /// An error the file had before is not repeated, wherever the change
    /// moved it; one more of the same kind is new.
    #[test]
    fn only_new_errors_are_listed_when_the_old_ones_are_known() {
        let report = LspReport {
            errors: vec![
                error(4, "old trouble"),
                error(7, "mismatched types"),
                error(8, "mismatched types"),
            ],
            before: Some(vec![error(2, "old trouble"), error(5, "mismatched types")]),
            before_unfinished: false,
        };
        assert_eq!(
            describe(&report, "").unwrap(),
            "\n\nThe language server reports 1 new error in this file:\
             \n  8:5 mismatched types (rustc E0308)\
             \n2 errors that were there before the change are not listed."
        );
    }

    /// rust-analyzer reported an error by itself; after the change rustc's
    /// check reports it as well, in other words. It is not the change's.
    #[test]
    fn an_old_error_another_tool_reports_too_is_not_new() {
        let by_analyzer = |line| FileError {
            line,
            source: Some("rust-analyzer".into()),
            ..error(line, "expected bool, found i32")
        };
        let diff =
            "--- a/f\n+++ b/f\n@@ -1,2 +1,3 @@\n+use a;\n fn main() {\n     let flag: bool = 1;\n";
        let report = LspReport {
            errors: vec![error(3, "mismatched types"), error(4, "mismatched types")],
            before: Some(vec![by_analyzer(2)]),
            before_unfinished: false,
        };
        let text = describe(&report, diff).unwrap();
        assert!(text.contains("1 new error in"), "{text}");
        assert!(text.contains("\n  4:5 mismatched types"), "{text}");
        assert!(!text.contains("3:5"), "{text}");

        // The line itself was changed: what is wrong with it now is new.
        let diff = "@@ -2 +2 @@\n-    let flag: bool = 1;\n+    let flag: bool = 2;\n";
        let report = LspReport {
            errors: vec![error(2, "mismatched types")],
            before: Some(vec![by_analyzer(2)]),
            before_unfinished: false,
        };
        assert!(describe(&report, diff).unwrap().contains("1 new error in"));
    }

    /// The server had not finished with the file before the change: what it
    /// had reported is left out, the rest is not claimed to be new.
    #[test]
    fn errors_are_not_called_new_when_the_old_ones_were_not_all_known() {
        let report = LspReport {
            errors: vec![error(2, "old"), error(3, "perhaps old")],
            before: Some(vec![error(2, "old")]),
            before_unfinished: true,
        };
        assert_eq!(
            describe(&report, "").unwrap(),
            "\n\nThe language server reports 1 error in this file:\
             \n  3:5 perhaps old (rustc E0308)\
             \n1 error that was there before the change is not listed."
        );
    }

    /// The server's last word leaves out what the agent knows: the old
    /// errors, moved by the change, and those its result listed.
    #[test]
    fn the_late_errors_are_those_not_told_yet() {
        let native = FileError {
            source: Some("rust-analyzer".into()),
            ..error(3, "expected u32, found &str")
        };
        let report = LspReport {
            errors: vec![native],
            before: Some(vec![error(1, "old")]),
            before_unfinished: false,
        };
        let told = told(report, "@@ -0,0 +1 @@\n+use a;\n");
        assert_eq!((told[0].line, told.len()), (2, 2));
        let all = [
            error(2, "old"),
            error(3, "mismatched types"),
            error(9, "borrowed"),
        ];
        let path = Path::new("/p/a.rs");
        assert_eq!(
            describe_late(path, &told, &all, true),
            "The language server has checked /p/a.rs after your change and reports 1 more new \
             error:\n  9:5 borrowed (rustc E0308)"
        );
        assert!(describe_late(path, &told, &all[..2], true).ends_with("no more errors."));
    }

    /// Lines are followed through what `edit` makes its diffs with.
    #[test]
    fn a_line_is_followed_through_a_diff() {
        let old: Vec<String> = (1..=30).map(|n| format!("line {n}\n")).collect();
        let mut new = old.clone();
        new.splice(24..25, ["x\n".to_string(), "y\n".into(), "z\n".into()]);
        new.remove(9);
        new.insert(0, "top\n".into());
        let diff = similar::TextDiff::from_lines(&old.concat(), &new.concat())
            .unified_diff()
            .context_radius(3)
            .header("a/f", "b/f")
            .to_string();
        for (index, line) in old.iter().enumerate() {
            let now = new.iter().position(|l| l == line).map(|n| n as u32 + 1);
            assert_eq!(line_after(&diff, index as u32 + 1), now, "{line}{diff}");
        }
        assert_eq!(line_after("", 7), Some(7));
        assert_eq!(line_after("@@ -0,0 +1,2 @@\n+a\n+b\n", 1), Some(3));
    }

    /// No new error, nothing to say; a long list is cut.
    #[test]
    fn nothing_new_says_nothing_and_a_long_list_is_cut() {
        let before = vec![error(1, "old")];
        let report = LspReport {
            errors: before.clone(),
            before: Some(before),
            before_unfinished: false,
        };
        assert_eq!(describe(&report, ""), None);
        assert_eq!(describe(&LspReport::default(), ""), None);

        let many = LspReport {
            errors: (1..=25).map(|n| error(n, "bad")).collect(),
            before: None,
            before_unfinished: false,
        };
        let text = describe(&many, "").unwrap();
        assert!(text.contains("25 errors"), "{text}");
        assert!(text.contains("\n  20:5 bad"), "{text}");
        assert!(!text.contains("\n  21:5 bad"), "{text}");
        assert!(text.ends_with("...and 5 more"), "{text}");
    }
}
