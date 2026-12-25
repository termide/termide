//! The words of a simple command: quotes, expansions and globs.

use super::classify::is_shell_name;
use super::places::home;
use std::borrow::Cow;
use std::path::Path;

/// The words of a simple command with their quotes taken off, or `None`
/// where a word would expand (a parameter, a substitution, a backquote; a
/// glob in double quotes is fine) or a quote is left open. A `$` that starts
/// no expansion, as in `rg "foo$"`, is the character itself.
pub(in crate::permissions) fn shell_words(part: &str) -> Option<Vec<String>> {
    shell_words_with(part, &[])
}

/// [`shell_words`] with the variables in `values` expanded, `$NAME` and
/// `${NAME}` alike, to the value given (the last one for a name given
/// twice); any other expansion still gives `None`.
fn shell_words_with(part: &str, values: &[(&str, &str)]) -> Option<Vec<String>> {
    Some(
        globbing_words(part, values)?
            .into_iter()
            .map(|word| word.text)
            .collect(),
    )
}

/// A word of a simple command: its text with the quotes taken off and,
/// when an unquoted `*`, `?` or `[` makes the shell expand it into the
/// paths it matches, the pattern it is matched as — every quoted character
/// escaped, a run of `*` taken for one (no `globstar`), `[^…]` for `[!…]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellWord {
    pub text: String,
    pub glob: Option<String>,
}

impl ShellWord {
    /// A word the shell takes as written.
    #[must_use]
    pub fn literal(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            glob: None,
        }
    }
}

/// A [`ShellWord`] being read.
#[derive(Default)]
struct WordBuilder {
    text: String,
    pattern: String,
    globbed: bool,
    /// The last character, when it was unquoted.
    last_unquoted: Option<char>,
}

impl WordBuilder {
    fn quoted(&mut self, c: char) {
        self.text.push(c);
        self.pattern
            .push_str(&glob::Pattern::escape(c.encode_utf8(&mut [0; 4])));
        self.last_unquoted = None;
    }

    fn unquoted(&mut self, c: char) {
        self.text.push(c);
        match c {
            '*' if self.last_unquoted == Some('*') => {}
            '^' if self.last_unquoted == Some('[') => self.pattern.push('!'),
            c => self.pattern.push(c),
        }
        self.globbed |= matches!(c, '*' | '?' | '[');
        self.last_unquoted = Some(c);
    }

    fn finish(self) -> ShellWord {
        ShellWord {
            text: self.text,
            glob: self.globbed.then_some(self.pattern),
        }
    }
}

/// [`shell_words_with`] keeping, for each word, the pattern it expands as.
/// A variable's value counts as unquoted where the `$` is, as the shell
/// expands it.
pub(in crate::permissions) fn globbing_words(
    part: &str,
    values: &[(&str, &str)],
) -> Option<Vec<ShellWord>> {
    let mut words = Vec::new();
    let mut word: Option<WordBuilder> = None;
    let mut chars = part.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => words.extend(word.take().map(WordBuilder::finish)),
            '\'' => {
                let current = word.get_or_insert_with(WordBuilder::default);
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => current.quoted(c),
                    }
                }
            }
            '"' => {
                let current = word.get_or_insert_with(WordBuilder::default);
                loop {
                    match chars.next()? {
                        '"' => break,
                        '$' if starts_expansion(chars.peek().copied(), true) => {
                            expand_variable(&mut chars, values)?
                                .chars()
                                .for_each(|c| current.quoted(c));
                        }
                        '`' => return None,
                        '\\' => current.quoted(chars.next()?),
                        c => current.quoted(c),
                    }
                }
            }
            '$' if starts_expansion(chars.peek().copied(), false) => {
                let current = word.get_or_insert_with(WordBuilder::default);
                expand_variable(&mut chars, values)?
                    .chars()
                    .for_each(|c| current.unquoted(c));
            }
            '`' => return None,
            '\\' => word
                .get_or_insert_with(WordBuilder::default)
                .quoted(chars.next()?),
            c => word.get_or_insert_with(WordBuilder::default).unquoted(c),
        }
    }
    words.extend(word.map(WordBuilder::finish));
    Some(words)
}

/// The most words the braces of one command may expand to before it asks.
const MAX_BRACE_WORDS: usize = 256;

/// `part` with its braces expanded as bash, zsh and fish expand them before
/// anything else: `-{depth,exec}` is `-depth -exec`, `{a..c}` is `a b c`.
/// The rest, quotes included, stays as written. `None` when they make more
/// than [`MAX_BRACE_WORDS`] words.
pub(super) fn expand_braces(part: &str) -> Option<Cow<'_, str>> {
    if !part.contains('{') {
        return Some(Cow::Borrowed(part));
    }
    let chars: Vec<char> = part.chars().collect();
    let mut out = String::with_capacity(part.len());
    let mut left = MAX_BRACE_WORDS;
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let end = word_end(&chars, i);
        let words = brace_words(&chars[i..end], &mut left)?;
        out.push_str(&words.join(" "));
        i = end;
    }
    Some(Cow::Owned(out))
}

/// Where the word starting at `from` ends: at a blank outside quotes.
fn word_end(chars: &[char], from: usize) -> usize {
    let mut i = from;
    while i < chars.len() && !chars[i].is_whitespace() {
        i = unit_end(chars, i);
    }
    i
}

/// Where what starts at `i` ends when braces are looked for: a quoted
/// string, an escaped character, a `${…}`, or the character alone.
fn unit_end(chars: &[char], i: usize) -> usize {
    let closed_by = |from: usize, close: char, escapes: bool| {
        let mut j = from;
        while j < chars.len() && chars[j] != close {
            j += if escapes && chars[j] == '\\' { 2 } else { 1 };
        }
        (j + 1).min(chars.len())
    };
    match chars[i] {
        '\'' => closed_by(i + 1, '\'', false),
        '"' => closed_by(i + 1, '"', true),
        '\\' => (i + 2).min(chars.len()),
        '$' if chars.get(i + 1) == Some(&'{') => closed_by(i + 2, '}', true),
        _ => i + 1,
    }
}

/// The words `word` becomes, taking them from `left`.
fn brace_words(word: &[char], left: &mut usize) -> Option<Vec<String>> {
    let mut i = 0;
    while i < word.len() {
        if word[i] == '{' {
            if let Some((items, end)) = brace_items(word, i) {
                let before: String = word[..i].iter().collect();
                let after = brace_words(&word[end..], left)?;
                let mut words = Vec::new();
                for item in items {
                    let item: Vec<char> = item.chars().collect();
                    for middle in brace_words(&item, left)? {
                        for tail in &after {
                            *left = left.checked_sub(1)?;
                            words.push(format!("{before}{middle}{tail}"));
                        }
                    }
                }
                return Some(words);
            }
        }
        i = unit_end(word, i);
    }
    Some(vec![word.iter().collect()])
}

/// The items of the braces opening at `open`, and where the braces end;
/// `None` for braces that stay as written (`{}`, `{x}`, an unclosed one).
fn brace_items(word: &[char], open: usize) -> Option<(Vec<String>, usize)> {
    let mut items = Vec::new();
    let mut depth = 0usize;
    let mut from = open + 1;
    let mut i = open + 1;
    loop {
        match word.get(i)? {
            '{' => depth += 1,
            '}' if depth == 0 => break,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                items.push(word[from..i].iter().collect());
                from = i + 1;
            }
            _ => {}
        }
        i = unit_end(word, i);
    }
    let last: String = word[from..i].iter().collect();
    if items.is_empty() {
        return Some((brace_range(&last)?, i + 1));
    }
    items.push(last);
    Some((items, i + 1))
}

/// The items of `{a..e}`, `{1..9}` and `{1..9..2}`, a step taken for one:
/// more words than the shell makes, none of its missing. A range past
/// [`MAX_BRACE_WORDS`] is given long enough to be refused.
fn brace_range(body: &str) -> Option<Vec<String>> {
    let mut ends = body.split("..");
    let (from, to, step) = (ends.next()?, ends.next()?, ends.next());
    if ends.next().is_some() || step.is_some_and(|s| s.parse::<i64>().is_err()) {
        return None;
    }
    if let (Ok(from), Ok(to)) = (from.parse::<i64>(), to.parse::<i64>()) {
        let numbers = from.min(to)..=from.max(to);
        return Some(
            numbers
                .take(MAX_BRACE_WORDS + 1)
                .map(|n| n.to_string())
                .collect(),
        );
    }
    let letter = |s: &str| {
        let mut chars = s.chars();
        chars.next().filter(|_| chars.next().is_none())
    };
    let (from, to) = (letter(from)?, letter(to)?);
    Some(
        (from.min(to)..=from.max(to))
            .map(String::from)
            .take(MAX_BRACE_WORDS + 1)
            .collect(),
    )
}

/// The most paths the globs of a look-only command may match before it
/// asks instead of judging each.
pub(in crate::permissions) const MAX_GLOB_MATCHES: usize = 1024;

/// The words the shell turns `word` into in `dir`: the paths its pattern
/// matches, sorted and spelled as the shell spells them (relative to `dir`
/// for a relative pattern), or the word itself when it has no pattern or
/// nothing matches, as `shell` leaves it by default. A dotfile matches only
/// a pattern that names its leading `.`. A pattern left as it is: a
/// relative one when `dir` is unknown, one with a component like `.*`
/// (which some shells let match `..`), `~user/…` — [`path_outside`] asks
/// about each. `None` once the matches would pass `budget`, which they
/// take from.
pub(super) fn expand_glob(
    word: &ShellWord,
    dir: Option<&Path>,
    budget: &mut usize,
) -> Option<Vec<String>> {
    let literal = || Some(vec![word.text.clone()]);
    let Some(pattern) = &word.glob else {
        return literal();
    };
    let dotted = word
        .text
        .split('/')
        .any(|c| c.starts_with('.') && c.contains(['*', '?', '[']));
    if dotted {
        return literal();
    }
    let escaped = |path: &Path| path.to_str().map(glob::Pattern::escape);
    let (full, strip) = if Path::new(pattern).is_absolute() {
        (pattern.clone(), None)
    } else if let Some(rest) = pattern.strip_prefix("~/") {
        match home() {
            Some(home) => (format!("{}/{rest}", escaped(&home)?), None),
            None => return literal(),
        }
    } else if pattern.starts_with('~') {
        return literal();
    } else {
        match dir {
            Some(dir) => (format!("{}/{pattern}", escaped(dir)?), Some(dir)),
            None => return literal(),
        }
    };
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: true,
    };
    let Ok(paths) = glob::glob_with(&full, options) else {
        return literal(); // an unclosed `[` is a plain character
    };
    let mut matches = Vec::new();
    for path in paths.flatten() {
        *budget = budget.checked_sub(1)?;
        let shown = strip
            .and_then(|dir| path.strip_prefix(dir).ok())
            .unwrap_or(&path);
        matches.push(shown.to_str()?.to_string());
    }
    if matches.is_empty() {
        return literal();
    }
    matches.sort();
    Some(matches)
}

/// The value in `values` of the variable `chars` names just after a `$`,
/// as `NAME` or `{NAME}`; `None` for any other expansion or a name without
/// a value given.
fn expand_variable<'v>(
    chars: &mut std::iter::Peekable<std::str::Chars>,
    values: &[(&str, &'v str)],
) -> Option<&'v str> {
    let braced = chars.next_if_eq(&'{').is_some();
    let mut name = String::new();
    while let Some(c) = chars.next_if(|c| c.is_ascii_alphanumeric() || *c == '_') {
        name.push(c);
    }
    if !is_shell_name(&name) || (braced && chars.next() != Some('}')) {
        return None;
    }
    values
        .iter()
        .rev()
        .find(|(n, _)| *n == name)
        .map(|(_, value)| *value)
}

/// Whether a `$` followed by `next` expands: a name, a positional or special
/// parameter, `${…}`, `$(…)` or `$[…]`. Outside double quotes `$'…'` and
/// `$"…"` are quotes of their own whose escapes can spell any text.
fn starts_expansion(next: Option<char>, in_double_quotes: bool) -> bool {
    next.is_some_and(|c| {
        c.is_ascii_alphanumeric()
            || "_@*#?$!-{([".contains(c)
            || (!in_double_quotes && (c == '\'' || c == '"'))
    })
}
