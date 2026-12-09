//! The words of a simple command: quotes, expansions and globs.

use super::classify::is_shell_name;
use super::places::home;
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
