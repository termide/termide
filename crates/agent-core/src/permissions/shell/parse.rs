//! Splitting a POSIX or zsh command line into its segments and parts.

use super::classify::{is_shell_name, without_shell_keywords};
use super::words::{globbing_words, ShellWord};
use crate::tool::ShellSyntax;
use std::borrow::Cow;

#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::permissions) struct ParsedShell {
    pub(in crate::permissions) parts: Vec<String>,
    /// Whether the part at the same index expands: a substitution it carries
    /// or a here-document body feeding it. A substitution belongs to the
    /// command that carries it, so it marks that part and not the line, and
    /// a dropped word passes what it expanded to the command that follows.
    pub(in crate::permissions) substituted: Vec<bool>,
    /// Whether any part expands.
    pub(in crate::permissions) has_substitution: bool,
    /// The loops each part runs in, as indices into `loops`, outermost
    /// first.
    pub(super) enclosing: Vec<Vec<usize>>,
    /// Every `for`, `select`, `while` and `until` loop of the line, each
    /// with the variable a `for NAME in WORDS` header binds and its words,
    /// their quotes taken off; `None` for the rest, and for a header whose
    /// words expand other than as paths.
    pub(super) loops: Vec<Option<(String, Vec<ShellWord>)>>,
    /// The loops open where the reading has got to.
    open_loops: Vec<usize>,
    /// Every segment of the line between two separators, in order, the
    /// ones that leave no part (`done`, a `for` header) included.
    pub(super) segments: Vec<Segment>,
    /// How deep in compound commands and subshells the reading has got.
    depth: usize,
    /// How deep in compound commands alone.
    blocks: usize,
    /// The subshells the segment being read opens and closes.
    opening: usize,
    closing: usize,
    /// The separator that ended the last segment.
    last_join: Join,
    /// Whether the line has a `case`, whose clauses run or not by its
    /// patterns.
    pub(super) has_case: bool,
    /// The `case` commands open where the reading has got to.
    open_cases: usize,
    /// Whether the line stops short of a whole command: a quote, a
    /// substitution, a here-document, a compound command or a subshell left
    /// open, a trailing `\`, `|`, `&&` or `||`. A shell reads on for the
    /// rest, from wherever it comes next, so what this line runs cannot be
    /// told from it.
    incomplete: bool,
}

/// Whether a `)` after `current`, the segment read so far, ends a `case`
/// pattern: the header's (`case $x in a)`) or, with `in_case`, a later
/// clause's, its first word.
fn in_case_pattern(current: &str, in_case: bool) -> bool {
    let mut rest = current.trim_start();
    loop {
        let word = rest.split_whitespace().next().unwrap_or("");
        if !matches!(
            word,
            "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!" | "{" | "time"
        ) {
            break;
        }
        rest = rest[word.len()..].trim_start();
    }
    let header = rest.split_whitespace().next() == Some("case") && !rest.contains(')');
    header
        || (in_case && !current.trim().is_empty() && !current.trim().contains(char::is_whitespace))
}

/// The command a segment of a `case` runs: what follows the pattern's `)`
/// in its header (`case $x in a) rm x`) or in a later clause (`b) rm y`,
/// with `in_case`); the segment itself otherwise. A header without a
/// clause runs nothing.
fn case_command(segment: &str, in_case: bool) -> &str {
    let mut rest = segment.trim_start();
    loop {
        let word = rest.split_whitespace().next().unwrap_or("");
        if !matches!(
            word,
            "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!" | "{" | "time"
        ) {
            break;
        }
        rest = rest[word.len()..].trim_start();
    }
    let first = rest.split_whitespace().next().unwrap_or("");
    if first == "case" {
        return rest.split_once(')').map_or("", |(_, clause)| clause.trim());
    }
    if first == "esac" {
        return segment;
    }
    let first = segment.split_whitespace().next().unwrap_or("");
    if in_case && first.ends_with(')') && !first.contains('$') {
        return segment.trim_start()[first.len()..].trim();
    }
    segment
}

/// What joins a segment of a shell line to the one before it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Join {
    /// The line starts with it.
    #[default]
    Start,
    /// `;` or a newline: it runs whatever came before did.
    Sequence,
    And,
    Or,
    Pipe,
    /// A lone `&` sent the one before to the background.
    Background,
}

/// One segment of a shell line: a simple command, possibly with reserved
/// words or subshell parentheses around it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Segment {
    /// The separator before it, and the one after.
    pub(super) join: Join,
    pub(super) ends: Join,
    /// How deep in compound commands and subshells it starts.
    pub(super) depth: usize,
    /// How deep in compound commands (`if`, loops, `case`, `{ }`) alone.
    pub(super) blocks: usize,
    /// The subshells it opens before its command and closes after it.
    pub(super) opens: usize,
    pub(super) closes: usize,
    /// The index of the part it leaves, if any.
    pub(super) part: Option<usize>,
    /// Whether it is its command alone: no reserved word or parenthesis
    /// before it.
    pub(super) plain: bool,
}

/// `command` as the POSIX reading takes it — the text itself, or the POSIX a
/// fish command means — and what that reading made of it; `None` for a fish
/// command that cannot be read that way, and for a line that stops short of
/// a whole command.
pub(in crate::permissions) fn parse_in(
    command: &str,
    shell: ShellSyntax,
) -> Option<(Cow<'_, str>, ParsedShell)> {
    let (text, parsed) = match shell {
        ShellSyntax::Posix => (Cow::Borrowed(command), split_posix(command, false)),
        ShellSyntax::Zsh => (Cow::Borrowed(command), split_posix(command, true)),
        ShellSyntax::Fish => {
            let posix = crate::fish::as_posix(command)?;
            let parsed = split_posix(&posix, false);
            (Cow::Owned(posix), parsed)
        }
    };
    (!parsed.incomplete).then_some((text, parsed))
}

/// [`split_posix`] for bash and the POSIX shells.
pub(in crate::permissions) fn split_shell(command: &str) -> ParsedShell {
    split_posix(command, false)
}

/// Split a command line into its simple commands, honouring quotes,
/// backslash escapes and here-documents: the text of a `<<EOF` body is data
/// for the command before it, not commands of its own, so it is skipped —
/// though an unquoted delimiter's body still expands substitutions. With
/// `zsh`, a parenthesis inside a command's words expands too: zsh runs code
/// from a glob qualifier `*(e:…:)`, an expansion flag `${(e)…}` and `=(…)`.
fn split_posix(command: &str, zsh: bool) -> ParsedShell {
    let mut parsed = ParsedShell::default();
    let mut current = String::new();
    // Whether the command being read expands; carried to the part it becomes,
    // or to the next one when this segment is not a command at all.
    let mut expands = false;
    let mut quote: Option<char> = None;
    // The substitutions open here, innermost last: `(` for `$(…)`, `` ` ``
    // for a backquoted one. Their operators belong to the substitution, so
    // they are not separators of the line around it. A backquote closes the
    // backquoted substitution it is in and opens one otherwise.
    let mut open: Vec<char> = Vec::new();
    // Here-documents opened on the current line: delimiter, whether tabs
    // are stripped (`<<-`), whether the body expands (unquoted delimiter).
    let mut heredocs: Vec<(String, bool, bool)> = Vec::new();
    let chars: Vec<char> = command.chars().collect();
    let flags = if zsh { "${(" } else { "" };
    // Whether a `${…}` has opened: a `#` in one is text, and how far one
    // reaches through nested quotes is not followed here.
    let mut parameters = false;
    // Where a substitution last closed: a `#` right there goes on the word.
    let mut closed_at = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        parameters |= c == '$' && chars.get(i + 1) == Some(&'{');
        if let Some(q) = quote {
            if c == '\\' && q == '"' && i + 1 < chars.len() {
                // An escaped character inside double quotes, `\"` included.
                current.push(c);
                current.push(chars[i + 1]);
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            } else if q == '"'
                && (c == '`'
                    || (c == '$' && opens_substitution(&chars, i))
                    || (zsh && c == '$' && chars.get(i + 1..i + 3) == Some(&['{', '('])))
            {
                // Double quotes still expand substitutions.
                expands = true;
            }
            current.push(c);
            i += 1;
            continue;
        }
        match c {
            '\\' if i + 1 == chars.len() || (i + 2 == chars.len() && chars[i + 1] == '\n') => {
                // The line goes on in whatever the shell reads next.
                parsed.incomplete = true;
                break;
            }
            '\\' => {
                // An escaped character stands for itself; an escaped newline
                // continues the line.
                if chars[i + 1] != '\n' {
                    current.push(c);
                    current.push(chars[i + 1]);
                }
                i += 1;
            }
            '\'' | '"' => {
                // `$'it\'s'` ends where `'it\'` does not.
                parsed.incomplete |=
                    c == '\'' && i > 0 && chars[i - 1] == '$' && escapes_a_quote(&chars[i + 1..]);
                quote = Some(c);
                current.push(c);
            }
            '#' if closed_at != Some(i) && starts_word(&chars, i) => {
                let end = chars[i..]
                    .iter()
                    .position(|c| *c == '\n')
                    .map_or(chars.len(), |n| i + n);
                if parameters || !open.is_empty() {
                    parsed.incomplete = true;
                }
                if zsh && end == chars.len() {
                    // Typed at a prompt, a comment is words and operators to
                    // zsh; in `zsh -c` and `eval` it is a comment.
                    let comment = &chars[i..];
                    parsed.incomplete |= comment.iter().any(|c| "'\"`$\\;|&<>(){}".contains(*c));
                    current.extend(comment);
                }
                i = end;
                continue;
            }
            '`' => {
                expands = true;
                if open.last() == Some(&'`') {
                    open.pop();
                } else {
                    open.push('`');
                }
                current.push(c);
            }
            '$' if opens_substitution(&chars, i) => {
                expands = true;
                open.push(if chars[i + 1] == '(' { '(' } else { '{' });
                current.push(c);
            }
            ')' if open.last() == Some(&'(') => {
                open.pop();
                closed_at = Some(i + 1);
                current.push(c);
            }
            // A subshell opens where a command starts, and ends at a `)`
            // nothing in the command opened; a `case` pattern's parentheses
            // are no subshell's.
            ')' if open.is_empty() => {
                if !in_case_pattern(&current, parsed.open_cases > 0) {
                    parsed.closing += 1;
                }
                current.push(c);
            }
            '(' if open.is_empty()
                && (current.trim().is_empty()
                    || (!zsh && current.trim().chars().all(|c| c == '('))) =>
            {
                if !(parsed.open_cases > 0 && current.trim().is_empty()) {
                    parsed.opening += 1;
                }
                current.push(c);
            }
            '}' if open.last() == Some(&'{') => {
                open.pop();
                current.push(c);
            }
            // A subshell opens a command; a parenthesis later in it is zsh's.
            '(' if zsh && !current.trim().is_empty() => {
                expands = true;
                open.push('(');
                current.push(c);
            }
            '<' if chars.get(i + 1) == Some(&'<') && chars.get(i + 2) != Some(&'<') => {
                let (heredoc, end) = heredoc_at(&chars, i);
                current.extend(&chars[i..end]);
                heredocs.extend(heredoc);
                i = end;
                continue;
            }
            '&' if chars.get(i + 1) == Some(&'&') && open.is_empty() => {
                expands = !push_part(&mut parsed, &mut current, expands, Join::And) && expands;
                i += 1;
            }
            // A lone `&` sends the command before it to the background and
            // starts the next one, a separator like `;`. It is part of a
            // redirection in `&>`, `&>>`, `>&2`, `2>&1` and `<&0`.
            '&' if open.is_empty()
                && chars.get(i + 1) != Some(&'>')
                && !matches!(i.checked_sub(1).map(|p| chars[p]), Some('>' | '<')) =>
            {
                expands =
                    !push_part(&mut parsed, &mut current, expands, Join::Background) && expands;
            }
            '|' if open.is_empty() => {
                let join = if chars.get(i + 1) == Some(&'|') {
                    Join::Or
                } else {
                    Join::Pipe
                };
                expands = !push_part(&mut parsed, &mut current, expands, join) && expands;
                // `||`, and `|&`, which pipes standard error too.
                if matches!(chars.get(i + 1), Some('|' | '&')) {
                    i += 1;
                }
            }
            '\n' if !heredocs.is_empty() => {
                // The bodies feed the command just ended, so they are read
                // while its segment is still open and mark it when they expand.
                let (end, closed) =
                    skip_heredocs(&chars, i + 1, &mut heredocs, flags, &mut expands);
                parsed.incomplete |= !closed;
                i = end;
                expands = !push_part(&mut parsed, &mut current, expands, Join::Sequence) && expands;
                continue;
            }
            ';' | '\n' if open.is_empty() => {
                expands = !push_part(&mut parsed, &mut current, expands, Join::Sequence) && expands;
            }
            _ => current.push(c),
        }
        i += 1;
    }
    let dangling =
        matches!(parsed.last_join, Join::And | Join::Or | Join::Pipe) && current.trim().is_empty();
    push_part(&mut parsed, &mut current, expands, Join::Sequence);
    parsed.incomplete |=
        quote.is_some() || !open.is_empty() || !heredocs.is_empty() || parsed.depth > 0 || dangling;
    if parsed.parts.is_empty() {
        parsed.parts.push(command.trim().to_string());
        parsed.substituted.push(false);
    }
    parsed.has_substitution = parsed.substituted.iter().any(|e| *e);
    parsed
}

/// Whether the character at `at` starts a word, so that a `#` there starts a
/// comment: the line starts, or a blank or an operator stands before it. An
/// escaped blank is part of the word; an escaped newline is nothing at all.
fn starts_word(chars: &[char], mut at: usize) -> bool {
    while at >= 2 && chars[at - 1] == '\n' && chars[at - 2] == '\\' {
        at -= 2;
    }
    let Some(before) = at.checked_sub(1) else {
        return true;
    };
    let escaped = chars[..before]
        .iter()
        .rev()
        .take_while(|c| **c == '\\')
        .count()
        % 2
        == 1;
    !escaped && (chars[before].is_whitespace() || ";|&()<>".contains(chars[before]))
}

/// Whether the `$'…'` whose text starts `rest` holds an escaped quote, `\'`,
/// which ends plain single quotes.
fn escapes_a_quote(rest: &[char]) -> bool {
    let mut chars = rest.iter();
    while let Some(c) = chars.next() {
        match c {
            '\'' => return false,
            '\\' if chars.next() == Some(&'\'') => return true,
            _ => {}
        }
    }
    false
}

/// Whether the `$` at `at` starts a command substitution: `$(…)`, or the
/// `${ …; }` and `${|…; }` forms of bash 5.3, ksh93 and mksh, which run the
/// command in the shell itself. `${NAME}` is a parameter.
fn opens_substitution(chars: &[char], at: usize) -> bool {
    match chars.get(at + 1) {
        Some('(') => true,
        Some('{') => chars
            .get(at + 2)
            .is_some_and(|c| c.is_whitespace() || *c == '|'),
        _ => false,
    }
}

/// The here-document `<<` at `start` opens, and where its operator and
/// delimiter end: `(delimiter, strip tabs, expands)`, or `None` when no
/// delimiter follows.
fn heredoc_at(chars: &[char], start: usize) -> (Option<(String, bool, bool)>, usize) {
    let mut j = start + 2;
    let strip = chars.get(j) == Some(&'-');
    if strip {
        j += 1;
    }
    while chars.get(j).is_some_and(|c| *c == ' ' || *c == '\t') {
        j += 1;
    }
    let mut delimiter = String::new();
    let mut quoted = false;
    while let Some(&c) = chars.get(j) {
        match c {
            '\'' | '"' => {
                quoted = true;
                j += 1;
                while let Some(&inner) = chars.get(j) {
                    j += 1;
                    if inner == c {
                        break;
                    }
                    delimiter.push(inner);
                }
            }
            '\\' => {
                quoted = true;
                j += 1;
            }
            c if c.is_whitespace() || ";|&<>()".contains(c) => break,
            c => {
                delimiter.push(c);
                j += 1;
            }
        }
    }
    let heredoc = (!delimiter.is_empty()).then_some((delimiter, strip, !quoted));
    (heredoc, j)
}

/// Skip the bodies of the here-documents opened on the line just ended,
/// from `start`, each up to its delimiter line; returns where the commands
/// go on, and whether every body found its delimiter. An unquoted
/// delimiter's body that substitutes marks `expands`, the command being fed
/// by them.
fn skip_heredocs(
    chars: &[char],
    start: usize,
    heredocs: &mut Vec<(String, bool, bool)>,
    flags: &str,
    expands: &mut bool,
) -> (usize, bool) {
    let mut i = start;
    let mut closed = true;
    for (delimiter, strip, body_expands) in heredocs.drain(..) {
        let mut found = false;
        while i < chars.len() {
            let end = chars[i..]
                .iter()
                .position(|c| *c == '\n')
                .map_or(chars.len(), |n| i + n);
            let line: String = chars[i..end].iter().collect();
            i = (end + 1).min(chars.len());
            let line = if strip {
                line.trim_start_matches('\t')
            } else {
                line.as_str()
            };
            if line == delimiter {
                found = true;
                break;
            }
            let line_chars: Vec<char> = line.chars().collect();
            let substitutes = line_chars
                .iter()
                .enumerate()
                .any(|(at, c)| *c == '`' || (*c == '$' && opens_substitution(&line_chars, at)));
            let flagged = !flags.is_empty() && line.contains(flags);
            if body_expands && (substitutes || flagged) {
                *expands = true;
            }
        }
        closed &= found;
    }
    (i, closed)
}

/// Push `current` as a part when it is a command, and say whether it was: a
/// dropped word — a `for … in` header in particular — is not a command, but
/// what it expanded is still run, so `expands` is left set for the command
/// that follows it to carry.
fn push_part(parsed: &mut ParsedShell, current: &mut String, expands: bool, ends: Join) -> bool {
    let text = current.trim();
    if text.is_empty() {
        current.clear();
        return false;
    }
    let body = case_command(without_subshell_parens(text, parsed), parsed.open_cases > 0);
    track_loops(parsed, body);
    let kept = match without_shell_keywords(body) {
        Some(part) => {
            parsed.substituted.push(expands);
            parsed.parts.push(part.to_string());
            parsed.enclosing.push(parsed.open_loops.clone());
            true
        }
        None => false,
    };
    // The compound commands it opens and closes, as `track_loops` reads
    // them: reserved words before its command, or a header or closing word
    // as its command.
    let words: Vec<&str> = text.trim_start_matches('(').split_whitespace().collect();
    let leading = words
        .iter()
        .take_while(|w| {
            matches!(
                **w,
                "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!" | "{" | "time"
            )
        })
        .count();
    let mut opened = words[..leading]
        .iter()
        .filter(|w| matches!(**w, "if" | "while" | "until" | "{"))
        .count();
    let mut closed = 0;
    match words.get(leading).copied() {
        Some("for" | "select") => opened += 1,
        Some("case") => {
            opened += 1;
            parsed.has_case = true;
            parsed.open_cases += 1;
        }
        Some("esac") => {
            closed += 1;
            parsed.open_cases = parsed.open_cases.saturating_sub(1);
        }
        Some("fi" | "done" | "}") => closed += 1,
        _ => {}
    }
    let segment = Segment {
        join: parsed.last_join,
        ends,
        depth: parsed.depth,
        blocks: parsed.blocks,
        opens: std::mem::take(&mut parsed.opening),
        closes: std::mem::take(&mut parsed.closing),
        part: kept.then(|| parsed.parts.len() - 1),
        plain: leading == 0 && !text.starts_with('('),
    };
    parsed.depth = (parsed.depth + segment.opens + opened).saturating_sub(segment.closes + closed);
    parsed.blocks = (parsed.blocks + opened).saturating_sub(closed);
    parsed.segments.push(segment);
    parsed.last_join = ends;
    current.clear();
    kept
}

/// `text` without the parentheses of the subshells it opens and closes, so
/// a command in one is judged, and matched against rules, as it runs: the
/// `(`s it starts with and the `)`s it ends with, as many as were counted.
fn without_subshell_parens<'a>(text: &'a str, parsed: &ParsedShell) -> &'a str {
    let mut rest = text;
    for _ in 0..parsed.opening {
        rest = rest.trim_start().strip_prefix('(').unwrap_or(rest);
    }
    for _ in 0..parsed.closing {
        rest = rest.trim_end().strip_suffix(')').unwrap_or(rest);
    }
    rest.trim()
}

/// Open the loops the segment `part` starts — a `while` or `until` among its
/// leading reserved words, a `for` or `select` header — and close the one a
/// `done` ends.
fn track_loops(parsed: &mut ParsedShell, part: &str) {
    let words: Vec<&str> = part.split_whitespace().collect();
    let leading = words
        .iter()
        .take_while(|w| {
            matches!(
                **w,
                "if" | "then" | "else" | "elif" | "do" | "while" | "until" | "!" | "{" | "time"
            )
        })
        .count();
    for word in &words[..leading] {
        if matches!(*word, "while" | "until") {
            parsed.open_loops.push(parsed.loops.len());
            parsed.loops.push(None);
        }
    }
    match words.get(leading) {
        Some(&"done") => {
            parsed.open_loops.pop();
        }
        Some(&head @ ("for" | "select")) => {
            // The reserved words before the header are plain words, so the
            // header's words start where they end.
            let binding = (head == "for")
                .then(|| globbing_words(part, &[]))
                .flatten()
                .and_then(|words| match words.get(leading + 1..)? {
                    [name, keyword, values @ ..]
                        if keyword.text == "in"
                            && is_shell_name(&name.text)
                            && !values.is_empty() =>
                    {
                        Some((name.text.clone(), values.to_vec()))
                    }
                    _ => None,
                });
            parsed.open_loops.push(parsed.loops.len());
            parsed.loops.push(binding);
        }
        _ => {}
    }
}
