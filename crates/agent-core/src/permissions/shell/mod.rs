//! The shell reading behind the permission rules: a command line split
//! into the parts the rules see, and what each part does.

use super::normalize;
use crate::tool::ShellSyntax;
use std::borrow::Cow;
use std::path::Path;

use classify::is_shell_name;
use parse::{Join, ParsedShell, Segment};
use places::{change_dir, expand_known, raw_words, resolve_program};

mod classify;
mod parse;
mod places;
mod words;

pub use classify::is_read_only_command;
pub use words::ShellWord;

pub(super) use classify::{
    critical_removal, delegating_command, destructive_command, runs_through_options,
    skip_git_globals,
};
pub(super) use parse::{parse_in, split_shell};
pub(super) use places::{home, names_a_place_outside, reaches_beyond, reads_outside};
pub(super) use words::globbing_words;
#[cfg(test)]
pub(super) use words::shell_words;
#[cfg(test)]
#[cfg(unix)]
pub(super) use words::MAX_GLOB_MATCHES;

/// One part of a command line as the rules see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellPart {
    /// As written.
    pub text: String,
    /// With the program's path resolved against the directory the earlier
    /// `cd`s left — project-relative inside the project, absolute outside —
    /// so a rule means the same program wherever the command started; the
    /// text itself for a program found on `PATH` or in an unknown directory.
    pub resolved: String,
    /// Whether a rule can be recorded for it: not when its program's
    /// directory is unknown, nor when it runs a command substitution.
    pub savable: bool,
    /// Whether the part expands a command substitution of its own. A
    /// substitution asks, but it asks about the part that carries it and not
    /// about the parts beside it, so a `cd && ls && echo $(date)` line asks
    /// about the one unknown command instead of listing all three.
    pub substituted: bool,
    /// The directory it runs in, as the `cd`s before it left it; `None` when
    /// that cannot be told.
    pub dir: Option<std::path::PathBuf>,
    /// The variables of the `for NAME in WORDS` loops it runs in, innermost
    /// last, with the words each takes in turn — only where nothing else
    /// on the line can give that variable another value or move the loop
    /// to another directory between its turns. A word that is a pattern
    /// takes, as in the shell, the paths it matches.
    pub known_values: Vec<(String, Vec<ShellWord>)>,
}

/// [`shell_parts_in`] for bash and the POSIX shells.
#[must_use]
pub fn shell_parts(command: &str, cwd: &Path) -> Vec<ShellPart> {
    shell_parts_in(command, ShellSyntax::Posix, cwd)
}

/// Split `command`, in the language of `shell`, into its parts, following
/// `cd`, `pushd` and `popd` from `cwd` so each part's program resolves
/// against the directory it runs in. A `cd` that cannot be followed (a
/// variable, `-`, a substitution, a subshell) leaves the directory unknown
/// for the parts after it. A fish command's parts are those of the POSIX it
/// means, in POSIX words; one that cannot be read that way is one part, a
/// substitution no rule can stand for.
#[must_use]
pub fn shell_parts_in(command: &str, shell: ShellSyntax, cwd: &Path) -> Vec<ShellPart> {
    shell_parts_from(command, shell, cwd, Some(cwd))
}

/// [`shell_parts_in`] for a command that starts in `start` rather than in
/// the project's `cwd`, or somewhere unknown for `None`: a terminal
/// session's shell, which keeps the directory its earlier commands left.
#[must_use]
pub fn shell_parts_from(
    command: &str,
    shell: ShellSyntax,
    cwd: &Path,
    start: Option<&Path>,
) -> Vec<ShellPart> {
    let Some((command, parsed)) = parse_in(command, shell) else {
        return vec![ShellPart {
            text: command.to_string(),
            resolved: command.to_string(),
            savable: false,
            substituted: true,
            dir: None,
            known_values: Vec::new(),
        }];
    };
    let command = command.as_ref();
    let mut dir = start.map(normalize);
    let mut stack: Vec<Option<std::path::PathBuf>> = Vec::new();
    // The directory each open subshell started in, which its end restores,
    // with the doubt then on it.
    let mut subshells: Vec<(Option<std::path::PathBuf>, Option<usize>)> = Vec::new();
    // Whether the last change of directory may not have happened — a `cd`
    // that runs only on a condition, or to a directory that does not exist
    // yet — so that only what follows it through `&&` surely runs there:
    // the depth in compound commands it happened at.
    let mut doubt: Option<usize> = None;
    // The segment of the last change of directory that surely happened.
    let mut surely_moved: Option<usize> = None;
    let bindings = loop_bindings(command, &parsed);
    let assigned = assignments(command, &parsed);
    let moving = moving_loops(&parsed);
    let mut parts = Vec::new();
    for (index, segment) in parsed.segments.iter().enumerate() {
        // What a compound command after it runs, entered through `&&`,
        // follows it too.
        if doubt.is_some_and(|at| segment.blocks <= at) && segment.join != Join::And {
            dir = None;
            doubt = None;
        }
        subshells.extend(std::iter::repeat_n((dir.clone(), doubt), segment.opens));
        if let Some(at) = segment.part {
            let text = &parsed.parts[at];
            let enclosing = &parsed.enclosing[at];
            let head = text.split_whitespace().next().unwrap_or("");
            let rest = &text.trim_start()[head.len()..];
            // A subshell's own `cd` counts inside it.
            let mut words = text.trim_start_matches('(').split_whitespace();
            let command_name = words.next().unwrap_or("");
            // A loop that changes directory runs each turn but the first
            // somewhere else, and leaves after any number of turns: from
            // its first part on the directory, and every one `pushd` kept,
            // is unknown until an absolute `cd` after the loop.
            let in_moving_loop = enclosing.iter().any(|&l| moving[l]);
            if in_moving_loop {
                dir = None;
                stack.iter_mut().for_each(|kept| *kept = None);
            }
            let runs_in = dir.clone();
            let (resolved, known) = match resolve_program(head, dir.as_deref(), cwd) {
                Some(program) => (format!("{program}{rest}"), true),
                None if head.contains('/') => (text.clone(), false),
                None => (text.clone(), true),
            };
            let known_values: Vec<(String, Vec<ShellWord>)> = enclosing
                .iter()
                .filter_map(|&l| bindings[l].clone())
                .chain(
                    assigned
                        .iter()
                        .filter(|a| reaches(&parsed, a.segment, index))
                        .map(|a| (a.name.clone(), vec![a.value.clone()])),
                )
                .collect();
            // A `cd` to a variable whose one value is known goes there.
            let target = words.next().map(|target| {
                if !target.contains('$') {
                    return Cow::Borrowed(target);
                }
                let values: Vec<(&str, &str)> = known_values
                    .iter()
                    .filter_map(|(name, words)| match words.as_slice() {
                        [only] if only.glob.is_none() => Some((name.as_str(), only.text.as_str())),
                        _ => None,
                    })
                    .collect();
                match expand_known(target, &values) {
                    // Quoted again, so a space in it is not taken for a
                    // split word.
                    Some(path) if !path.contains(['\'', '$', '`']) => {
                        Cow::Owned(format!("'{path}'"))
                    }
                    _ => Cow::Borrowed(target),
                }
            });
            let moves = matches!(command_name, "cd" | "pushd" | "popd");
            match command_name {
                "cd" => dir = change_dir(dir.as_deref(), target.as_deref()),
                "pushd" => {
                    stack.push(dir.clone());
                    dir = change_dir(dir.as_deref(), target.as_deref());
                }
                "popd" => dir = stack.pop().flatten(),
                _ => {}
            }
            if moves {
                // In a pipeline or the background it runs in a subshell of
                // its own; after `||` or within a compound command, on a
                // condition.
                let alone = segment.blocks == 0
                    && !matches!(segment.ends, Join::Pipe | Join::Background)
                    && (matches!(segment.join, Join::Start | Join::Sequence)
                        || (segment.join == Join::And && surely_moved == index.checked_sub(1)));
                if alone && dir.as_deref().is_some_and(Path::is_dir) {
                    surely_moved = Some(index);
                } else {
                    doubt = Some(segment.blocks);
                }
            }
            if in_moving_loop {
                dir = None;
            }
            let substituted = parsed.substituted[at];
            parts.push(ShellPart {
                savable: known && !substituted,
                substituted,
                text: text.clone(),
                resolved,
                dir: runs_in,
                known_values,
            });
        }
        for _ in 0..segment.closes {
            // A `)` no subshell opened: where it leads is not known.
            (dir, doubt) = subshells.pop().unwrap_or((None, None));
        }
    }
    parts
}

/// The value an assignment's word `raw` (what follows its `=`) gives, with
/// the variables of `known` put in and a leading `~` taken for the home
/// directory, as the shell does: `None` when that cannot be seen
/// beforehand or is no single plain word — empty, with a space or a
/// pattern character, which an unquoted `$NAME` would split or expand
/// further.
fn assigned_value(raw: &str, known: &[(&str, &str)]) -> Option<String> {
    let (home_prefix, rest) = if raw == "~" || raw.starts_with("~/") {
        (Some(home()?), &raw[1..])
    } else {
        (None, raw)
    };
    if rest.contains('~') {
        return None;
    }
    let value = match globbing_words(rest, known)?.as_slice() {
        [] => String::new(),
        [only] if only.glob.is_none() => only.text.clone(),
        _ => return None,
    };
    let value = match home_prefix {
        Some(home) => home
            .join(value.trim_start_matches('/'))
            .display()
            .to_string(),
        None => value,
    };
    let plain = !value.is_empty()
        && !value.contains(char::is_whitespace)
        && !value.contains(['*', '?', '[']);
    plain.then_some(value)
}

/// A plain assignment `NAME=value` a later part of a line can rely on.
struct Assignment {
    /// The index of its segment.
    segment: usize,
    name: String,
    value: ShellWord,
}

/// The assignments of `parsed` whose value the parts after them can rely
/// on: a segment of its own at the top of the line, run in the shell
/// itself (not in a pipeline or in the background), whose value is one
/// word — no pattern, no space, `~` only at its start, no expansion but
/// of a variable assigned so before it — of a variable `command` names
/// nowhere else but as a plain `$NAME` or `${NAME}`. A line that touches `IFS` or reads a script into
/// the shell (`source`, `.`, `eval`) relies on none.
fn assignments(command: &str, parsed: &ParsedShell) -> Vec<Assignment> {
    let opaque = parsed.parts.iter().any(|part| {
        matches!(
            part.split_whitespace().next(),
            Some("source" | "." | "eval")
        )
    });
    if command.contains("IFS") || opaque || parsed.has_case {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (index, segment) in parsed.segments.iter().enumerate() {
        let Some(at) = segment.part else { continue };
        if !segment.plain
            || segment.depth > 0
            || segment.opens > 0
            || matches!(segment.ends, Join::Pipe | Join::Background)
            || parsed.substituted[at]
        {
            continue;
        }
        let Some(raw) = raw_words(&parsed.parts[at]) else {
            continue;
        };
        let mut pairs = Vec::new();
        for raw in raw {
            let Some((name, value)) = raw
                .split_once('=')
                .filter(|(name, _)| is_shell_name(name))
                .and_then(|(name, raw_value)| {
                    let known: Vec<(&str, &str)> = found
                        .iter()
                        .filter(|a: &&Assignment| reaches(parsed, a.segment, index))
                        .filter(|a| names_only_as_assigned(command, &a.name))
                        .map(|a| (a.name.as_str(), a.value.text.as_str()))
                        .collect();
                    Some((name, assigned_value(raw_value, &known)?))
                })
            else {
                pairs.clear();
                break;
            };
            pairs.push((name.to_string(), value));
        }
        for (name, value) in pairs {
            found.push(Assignment {
                segment: index,
                name,
                value: ShellWord {
                    text: value,
                    glob: None,
                },
            });
        }
    }
    let once: Vec<bool> = found
        .iter()
        .map(|a| {
            found.iter().filter(|b| b.name == a.name).count() == 1
                && names_only_as_assigned(command, &a.name)
        })
        .collect();
    found
        .into_iter()
        .zip(once)
        .filter_map(|(a, once)| once.then_some(a))
        .collect()
}

/// Whether the variable `name` appears in `command` only once as an
/// assignment `NAME=` starting a word and otherwise as `$NAME` or
/// `${NAME}`, so nothing else on the line gives it a value.
fn names_only_as_assigned(command: &str, name: &str) -> bool {
    let is_name_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut assignments = 0;
    let plain = command.match_indices(name).all(|(at, _)| {
        let before = &command[..at];
        let after = &command[at + name.len()..];
        if before.ends_with(is_name_char) || after.starts_with(is_name_char) {
            return true; // part of a longer word
        }
        if (before.is_empty() || before.ends_with([' ', '\t', '\n', ';', '&', '|']))
            && after.starts_with('=')
        {
            assignments += 1;
            return true;
        }
        (before.ends_with('$') && !after.starts_with('='))
            || (before.ends_with("${") && after.starts_with('}'))
    });
    plain && assignments == 1
}

/// Whether an assignment in the segment `from` has run whenever the
/// segment `to` runs: it comes first, and either it runs whatever came
/// before — it starts the line, follows a `;`, or follows only `cd`s
/// joined by `&&`, whose success the directory they lead to is taken on
/// already — or every segment at the top of the line from it to `to`
/// follows an `&&`.
fn reaches(parsed: &ParsedShell, from: usize, to: usize) -> bool {
    let segments = &parsed.segments;
    let changes_dir = |segment: &Segment| {
        segment.plain
            && segment.depth == 0
            && segment.part.is_some_and(|at| {
                matches!(
                    parsed.parts[at].split_whitespace().next(),
                    Some("cd" | "pushd")
                )
            })
    };
    let after_cds = || {
        let mut at = from;
        while segments[at].join == Join::And {
            at -= 1;
            if !changes_dir(&segments[at]) {
                return false;
            }
        }
        at < from && matches!(segments[at].join, Join::Start | Join::Sequence)
    };
    from < to
        && (matches!(segments[from].join, Join::Start | Join::Sequence)
            || after_cds()
            || segments[from + 1..=to]
                .iter()
                .filter(|s| s.depth == 0)
                .all(|s| s.join == Join::And))
}

/// Whether each loop of `parsed` runs a `cd`, `pushd` or `popd`, in its
/// header, its body or a loop nested in it.
fn moving_loops(parsed: &ParsedShell) -> Vec<bool> {
    let mut moving = vec![false; parsed.loops.len()];
    for (text, enclosing) in parsed.parts.iter().zip(&parsed.enclosing) {
        let head = text.split_whitespace().next().unwrap_or("");
        if matches!(head, "cd" | "pushd" | "popd") {
            for &l in enclosing {
                moving[l] = true;
            }
        }
    }
    moving
}

/// The binding of each loop of `parsed` that a part in it can rely on: its
/// header's, while no part the loop runs changes directory, expands a
/// substitution, opens a subshell or reads a script into the shell
/// (`source`, `.`, `eval`), and `command` names the
/// variable nowhere but in a `for` header and as a plain `$NAME` or
/// `${NAME}`, so no assignment, `read`, `${NAME:=…}` or function changes
/// it. A line that touches `IFS` binds nothing, its words splitting
/// differently.
fn loop_bindings(command: &str, parsed: &ParsedShell) -> Vec<Option<(String, Vec<ShellWord>)>> {
    parsed
        .loops
        .iter()
        .enumerate()
        .map(|(index, binding)| {
            let (name, _) = binding.as_ref()?;
            let body_looks_only = parsed
                .parts
                .iter()
                .zip(&parsed.substituted)
                .zip(&parsed.enclosing)
                .filter(|(_, enclosing)| enclosing.contains(&index))
                .all(|((text, &substituted), _)| {
                    let head = text.split_whitespace().next().unwrap_or("");
                    !substituted
                        && !matches!(head, "cd" | "pushd" | "popd" | "source" | "." | "eval")
                        && !text.starts_with('(')
                        && !text.ends_with(')')
                });
            (body_looks_only
                && !command.contains("IFS")
                && names_only_as_loop_variable(command, name))
            .then(|| binding.clone())
            .flatten()
        })
        .collect()
}

/// Whether `command` names the variable `name` only in a `for` header and
/// in plain expansions of it.
fn names_only_as_loop_variable(command: &str, name: &str) -> bool {
    let is_name_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    command.match_indices(name).all(|(at, _)| {
        let before = &command[..at];
        let after = &command[at + name.len()..];
        if before.ends_with(is_name_char) || after.starts_with(is_name_char) {
            return true; // part of a longer word
        }
        before.ends_with('$')
            || (before.ends_with("${") && after.starts_with('}'))
            || (before.ends_with(char::is_whitespace)
                && before
                    .trim_end()
                    .strip_suffix("for")
                    .is_some_and(|b| b.is_empty() || b.ends_with(|c: char| !is_name_char(c))))
    })
}
