//! Whether a command reads, writes or changes something beyond the project.

use super::classify::{
    has_long_option, has_short_flag, is_read_only_command, is_shell_name,
    without_harmless_redirections,
};
use super::words::{expand_braces, expand_glob, globbing_words, ShellWord, MAX_GLOB_MATCHES};
use super::ShellPart;
use crate::permissions::{normalize, real_path, relative_to_project, Project};
use std::collections::HashMap;
use std::path::Path;

/// The look-only commands that read the files their arguments name.
const FILE_READERS: [&str; 20] = [
    "ls", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep", "stat", "du", "cut", "sort",
    "tree", "uniq", "rg", "file", "find", "sed", "git", "date",
];

/// Whether a look-only `part` reads beyond `project`, so that it asks where
/// the `read` tool would: a path argument or an input redirection that leads
/// outside it (absolute, `~`, a `..` or a symlink stepping out, a glob that
/// could match `..` or matches such a path — or more paths than
/// [`MAX_GLOB_MATCHES`], or one taken for an option), a file reader run in
/// a directory outside it or in one that cannot be told, a variable whose
/// value cannot be seen, or the whole environment dumped (`env`,
/// `printenv`), secrets and all.
pub(in crate::permissions) fn reads_outside(part: &ShellPart, project: &Project) -> bool {
    let text = without_harmless_redirections(&part.text);
    let Some(text) = expand_braces(&text) else {
        return true;
    };
    let head = text.split_whitespace().next().unwrap_or("");
    let reader = FILE_READERS.contains(&head);
    let dir = part.dir.as_deref();
    let reads_files = reader || text.contains('<');
    // The globs take the paths they match, as the shell expands them, each
    // pattern once however many turns the loops take.
    let mut globs = GlobExpansion::new(dir);
    // A loop variable counts when each word it takes is one the command
    // could name itself: a path inside the project, no option, nothing the
    // shell would split. The command is then judged with every value in.
    let mut loop_values: Vec<(&str, Vec<String>)> = Vec::new();
    for (name, words) in &part.known_values {
        let values: Option<Vec<String>> = words.iter().try_fold(Vec::new(), |mut all, word| {
            all.extend(globs.expand(word)?);
            Some(all)
        });
        let Some(values) = values else { continue };
        let usable = values.iter().all(|value| {
            !value.is_empty()
                && !value.starts_with('-')
                && !value.contains(char::is_whitespace)
                && !path_outside(value, dir, project)
        });
        if usable {
            loop_values.push((name.as_str(), values));
        }
    }
    let turns: usize = loop_values.iter().map(|(_, v)| v.len()).product();
    if turns > MAX_LOOP_TURNS {
        return reads_files;
    }
    (0..turns).any(|turn| {
        let mut rest = turn;
        let values: Vec<(&str, &str)> = loop_values
            .iter()
            .map(|(name, values)| {
                let value = values[rest % values.len()].as_str();
                rest /= values.len();
                (*name, value)
            })
            .collect();
        // A variable expands to a path no one can see beforehand.
        let Some(words) = globbing_words(&text, &values) else {
            return reads_files;
        };
        let mut expanded = Vec::with_capacity(words.len());
        for (index, word) in words.iter().enumerate() {
            if index == 0 || !reads_files {
                expanded.push(word.text.clone());
                continue;
            }
            match globs.expand(word) {
                Some(paths) => expanded.extend(paths),
                None => return true,
            }
        }
        words_read_outside(head, reader, &expanded, dir, project)
    })
}

/// Whether `part` reaches beyond `project`: a look-only command that reads
/// there ([`reads_outside`]), another that names a place there
/// ([`changes_outside`]), or a redirection that writes a file there or to
/// a path no one can see beforehand (`> $OUT`).
pub(in crate::permissions) fn reaches_beyond(part: &ShellPart, project: &Project) -> bool {
    let reaches = if is_read_only_command(&part.text) {
        reads_outside(part, project)
    } else {
        changes_outside(part, project)
    };
    reaches || writes_outside(part, project)
}

/// The places beyond the project a command may change unasked: the
/// system's temporary directories, as real paths, and the devices that
/// hold no data.
fn scratch_places() -> Vec<std::path::PathBuf> {
    let mut places: Vec<std::path::PathBuf> = ["/tmp", "/var/tmp"]
        .iter()
        .map(|p| real_path(Path::new(p)))
        .collect();
    if let Some(tmp) = std::env::var_os("TMPDIR").filter(|t| !t.is_empty()) {
        let tmp = real_path(Path::new(&tmp));
        // A `TMPDIR` set to the home directory or above it is no scratch
        // place.
        if tmp.parent().is_some() && !home().is_some_and(|h| real_path(&h).starts_with(&tmp)) {
            places.push(tmp);
        }
    }
    places
}

/// The devices a command may name beyond the project: they hold no data.
const HARMLESS_DEVICES: [&str; 8] = [
    "/dev/null",
    "/dev/zero",
    "/dev/random",
    "/dev/urandom",
    "/dev/stdin",
    "/dev/stdout",
    "/dev/stderr",
    "/dev/tty",
];

/// Whether `part`, a command that is not look-only, names a place beyond
/// `project` and the temporary directories that it may read or change:
/// it runs in a directory there or one that cannot be told, or one of its
/// words — a path, an option's `=value`, an input redirection's target —
/// leads there: absolute, from a home directory, stepping out with `..` or
/// through a symlink, or through a variable whose value cannot be seen.
/// Words a program takes as data are not paths ([`data_words`]): an
/// `awk` program, a commit message, a forge's API path. What a program
/// reaches on its own (its configuration, its caches) is not seen.
fn changes_outside(part: &ShellPart, project: &Project) -> bool {
    let line = part
        .text
        .trim_start_matches(|c: char| c == '(' || c.is_whitespace());
    let Some(line) = expand_braces(line) else {
        return true;
    };
    let Some(mut raw) = raw_words(&line) else {
        return true;
    };
    // A `)` that ends a subshell is no word of the command.
    if let Some(last) = raw.last_mut() {
        *last = last.trim_end_matches(')');
    }
    raw.retain(|w| !w.is_empty());
    // The assignments before the program set its environment, not paths
    // it acts on.
    let raw: Vec<&str> = raw
        .into_iter()
        .skip_while(|w| {
            w.split_once('=')
                .is_some_and(|(name, _)| is_shell_name(name))
        })
        .collect();
    let Some(&head) = raw.first() else {
        return false;
    };
    if PLACELESS.contains(&head) {
        return false;
    }
    // Each value a loop variable takes, the paths a pattern among them
    // matches; a variable whose values cannot be told stays unknown.
    let mut globs = GlobExpansion::new(part.dir.as_deref());
    let mut known: Vec<(&str, Vec<String>)> = Vec::new();
    for (name, words) in &part.known_values {
        let values = words.iter().try_fold(Vec::new(), |mut all, word| {
            all.extend(globs.expand(word)?);
            Some(all)
        });
        if let Some(values) = values.filter(|v| !v.is_empty()) {
            known.push((name.as_str(), values));
        }
    }
    let turns: usize = known.iter().map(|(_, v)| v.len()).product();
    if turns > MAX_LOOP_TURNS {
        return true;
    }
    (0..turns).any(|turn| {
        let mut rest = turn;
        let values: Vec<(&str, &str)> = known
            .iter()
            .map(|(name, values)| {
                let value = values[rest % values.len()].as_str();
                rest /= values.len();
                (*name, value)
            })
            .collect();
        let words: Vec<Option<String>> = raw.iter().map(|w| expand_known(w, &values)).collect();
        words_change_outside(head, &words, part.dir.as_deref(), project)
    })
}

/// Whether the words of a command run by `head` in `dir`, expanded (`None`
/// where that cannot be seen), name a place beyond `project` and the
/// temporary directories: see [`changes_outside`].
fn words_change_outside(
    head: &str,
    words: &[Option<String>],
    dir: Option<&Path>,
    project: &Project,
) -> bool {
    let data = data_words(head, words);
    let scratch = scratch_places();
    let allowed = |path: &Path| {
        let path = real_path(path);
        project.holds(&path) || in_scratch(&path, &scratch)
    };
    let Some(dir) = dir else {
        return true;
    };
    if !allowed(dir) {
        return true;
    }
    let leads_out = |word: &str| {
        let word = word.trim_start_matches(|c: char| c.is_ascii_digit());
        let word = match word.strip_prefix('<') {
            Some(target) if !target.starts_with(['<', '&']) => target,
            Some(_) => return false,
            None => word,
        };
        if word.is_empty() || HARMLESS_DEVICES.contains(&word) {
            return false;
        }
        let path = if word == "~" || word.starts_with("~/") {
            match home() {
                Some(home) => home.join(word[1..].trim_start_matches('/')),
                None => return true,
            }
        } else if word.starts_with('~') {
            return true;
        } else if word.contains('/') || word == ".." {
            dir.join(word)
        } else {
            return false;
        };
        !allowed(&path)
    };
    words.iter().enumerate().skip(1).any(|(index, word)| {
        if data.contains(&index) {
            return false;
        }
        let Some(word) = word else {
            return true;
        };
        // A redirection that writes is judged by `writes_outside`.
        if word
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
            .starts_with('>')
        {
            return false;
        }
        leads_out(word)
            || word
                .split_once('=')
                .is_some_and(|(_, value)| leads_out(value))
    })
}

/// Programs that act on no file of their own; only their redirections
/// reach a place.
const PLACELESS: [&str; 12] = [
    "echo", "printf", "true", "false", ":", "sleep", "kill", "pkill", "export", "test", "[", "wait",
];

/// The indices of the words of a command run by `head` that it takes as
/// data rather than as paths: the program an `awk`, `sed` or `jq` runs,
/// the message, format or search of a `git` command, what a forge CLI
/// (`gh`, `tea`) sends or asks its API for, the command `ssh` runs on the
/// remote host, and every argument of a program that acts on no file.
/// A word whose value cannot be seen is `None`.
fn data_words(head: &str, words: &[Option<String>]) -> Vec<usize> {
    let count = words.len();
    if PLACELESS.contains(&head) {
        return (1..count).collect();
    }
    let word = |i: usize| words[i].as_deref().unwrap_or("");
    // The options whose next word is data.
    let valued: &[&str] = match head {
        "awk" | "gawk" => &["-F", "-v"],
        "sed" => &["-e", "--expression", "-i"],
        "git" => &[
            "-m",
            "--message",
            "--format",
            "--pretty",
            "--grep",
            "-S",
            "-G",
            "--author",
        ],
        "gh" | "tea" => &[
            "--jq",
            "-q",
            "--body",
            "-b",
            "--title",
            "-t",
            "-f",
            "-F",
            "--raw-field",
            "--field",
            "--json",
            "--template",
            "-H",
            "--header",
            "--search",
            "-X",
            "--method",
            "--login",
            "-l",
            "-R",
            "--repo",
        ],
        "jq" => &["--arg", "--argjson"],
        "ssh" => &[
            "-o", "-p", "-l", "-J", "-L", "-R", "-D", "-b", "-B", "-c", "-e", "-I", "-m", "-O",
            "-P", "-Q", "-W", "-w",
        ],
        "curl" => &[
            "-w",
            "--write-out",
            "-H",
            "--header",
            "-X",
            "--request",
            "-A",
        ],
        _ => &[],
    };
    // Whether the first operand is a program rather than a file.
    let mut program_first = matches!(head, "awk" | "gawk" | "jq")
        || (head == "sed"
            && !words
                .iter()
                .any(|w| matches!(w.as_deref(), Some("-e" | "-f" | "--expression"))));
    // The options whose next word is a path, which stays judged.
    let path_valued: &[&str] = match head {
        "ssh" => &["-i", "-F", "-E", "-S"],
        _ => &[],
    };
    let mut data = Vec::new();
    let mut i = 1;
    while i < count {
        let current = word(i);
        if path_valued.contains(&current) {
            i += 2;
            continue;
        }
        if valued.contains(&current) {
            data.push(i + 1);
            if head == "jq" {
                // `--arg NAME VALUE`
                data.push(i + 2);
                i += 1;
            }
            i += 2;
            continue;
        }
        let option = current.split_once('=').map_or(current, |(name, _)| name);
        if current.starts_with("--") && current.contains('=') && valued.contains(&option) {
            data.push(i);
        } else if !current.starts_with('-') {
            if program_first {
                data.push(i);
                program_first = false;
            } else if head == "ssh" {
                // The host, and the command it runs there.
                data.extend(i..count);
                break;
            } else if matches!(head, "gh" | "tea") && current == "api" {
                program_first = true;
            }
        }
        i += 1;
    }
    data
}

/// The words of `line` as written, quotes kept, split where the shell
/// splits them, up to the first line's end outside quotes (a
/// here-document's body is data); `None` for an unclosed quote.
pub(super) fn raw_words(line: &str) -> Option<Vec<&str>> {
    let mut words = Vec::new();
    let mut start = None;
    let mut quote: Option<char> = None;
    let mut chars = line.char_indices();
    while let Some((at, c)) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    chars.next();
                }
            }
            None if c.is_whitespace() => {
                if let Some(from) = start.take() {
                    words.push(&line[from..at]);
                }
                if c == '\n' {
                    return Some(words);
                }
            }
            None => {
                start.get_or_insert(at);
                match c {
                    '\'' | '"' => quote = Some(c),
                    '\\' => {
                        chars.next();
                    }
                    _ => {}
                }
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    words.extend(start.map(|from| &line[from..]));
    Some(words)
}

/// The variables of `part` that hold one known value, a word that is no
/// pattern.
fn single_values(part: &ShellPart) -> Vec<(&str, &str)> {
    part.known_values
        .iter()
        .filter_map(|(name, words)| match words.as_slice() {
            [only] if only.glob.is_none() => Some((name.as_str(), only.text.as_str())),
            _ => None,
        })
        .collect()
}

/// The shell word `raw` as the shell passes it, quotes off and the
/// variables in `values` put in; `None` when it expands to what cannot be
/// seen beforehand, or to more than one word.
pub(super) fn expand_known(raw: &str, values: &[(&str, &str)]) -> Option<String> {
    match globbing_words(raw, values)?.as_slice() {
        [only] => Some(only.text.clone()),
        [] => Some(String::new()),
        _ => None,
    }
}

/// Whether a redirection of `part` writes a file outside `project` and the
/// system's temporary directories. A here-document's body is data, so only
/// the line that opens it counts.
fn writes_outside(part: &ShellPart, project: &Project) -> bool {
    let line = part.text.lines().next().unwrap_or("");
    let line = without_harmless_redirections(line);
    let words: Vec<&str> = line.split_whitespace().collect();
    let scratch = scratch_places();
    words.iter().enumerate().any(|(i, word)| {
        let Some(rest) = word
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
            .strip_prefix('>')
        else {
            return false;
        };
        let rest = rest.trim_start_matches(['>', '|']);
        let target = if rest.is_empty() {
            words.get(i + 1).copied().unwrap_or("")
        } else {
            rest
        };
        let target = target.trim_matches(['"', '\'']);
        if target.starts_with('&') {
            return false;
        }
        match expand_known(target, &single_values(part)) {
            Some(target) => path_leads_beyond(&target, part.dir.as_deref(), |path| {
                project.holds(path) || in_scratch(path, &scratch)
            }),
            None => true,
        }
    })
}

/// Whether the real path `path` lies in one of the `scratch` places.
fn in_scratch(path: &Path, scratch: &[std::path::PathBuf]) -> bool {
    scratch.iter().any(|s| path.starts_with(s))
}

/// Whether a rule's pattern names a place outside the project: a word that
/// is an absolute path, starts at a home directory or steps up with `..`,
/// a redirection's target included.
pub(in crate::permissions) fn names_a_place_outside(pattern: &str) -> bool {
    pattern.split_whitespace().any(|word| {
        let word = word
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
            .trim_start_matches(['>', '<', '|'])
            .trim_matches(['"', '\'']);
        word.starts_with(['/', '~']) || word.split('/').any(|c| c == "..")
    })
}

/// The glob expansions of the words of one look-only command run in `dir`,
/// remembered by pattern and sharing one [`MAX_GLOB_MATCHES`] budget.
struct GlobExpansion<'d> {
    dir: Option<&'d Path>,
    budget: usize,
    seen: HashMap<String, Option<Vec<String>>>,
}

impl<'d> GlobExpansion<'d> {
    fn new(dir: Option<&'d Path>) -> Self {
        Self {
            dir,
            budget: MAX_GLOB_MATCHES,
            seen: HashMap::new(),
        }
    }

    /// The words `word` becomes (see [`expand_glob`]); `None` when the
    /// command should ask instead: the matches pass the budget, or one
    /// starts with `-` and would be taken for an option. An input
    /// redirection (`<*`, `0<src/*`) expands its target.
    fn expand(&mut self, word: &ShellWord) -> Option<Vec<String>> {
        let Some(pattern) = &word.glob else {
            return Some(vec![word.text.clone()]);
        };
        if let Some(cached) = self.seen.get(pattern) {
            return cached.clone();
        }
        let digits = word.text.len()
            - word
                .text
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .len();
        let redirect = word.text[digits..].starts_with('<')
            && !word.text[digits..].starts_with("<<")
            && !word.text[digits..].starts_with("<&");
        // The prefix holds no glob character, so it is spelled alike in the
        // text and the pattern.
        let prefix = if redirect { digits + 1 } else { 0 };
        let target = ShellWord {
            text: word.text[prefix..].to_string(),
            glob: pattern.get(prefix..).map(str::to_string),
        };
        let expanded = expand_glob(&target, self.dir, &mut self.budget).and_then(|paths| {
            let literal = paths.len() == 1 && paths[0] == target.text;
            if !literal && paths.iter().any(|p| p.starts_with('-')) {
                return None;
            }
            Some(
                paths
                    .into_iter()
                    .map(|path| format!("{}{path}", &word.text[..prefix]))
                    .collect(),
            )
        });
        self.seen.insert(pattern.clone(), expanded.clone());
        expanded
    }
}

/// The most turns of the loops around a command [`reads_outside`] judges it
/// for, one by one; beyond that it asks.
const MAX_LOOP_TURNS: usize = 256;

/// Whether the look-only command `head` with the shell `words` reads beyond
/// `project` (a real path), run in `dir`; `reader` when it is one of
/// [`FILE_READERS`].
fn words_read_outside(
    head: &str,
    reader: bool,
    words: &[String],
    dir: Option<&Path>,
    project: &Project,
) -> bool {
    if matches!(head, "env" | "printenv") && words.len() == 1 {
        return true;
    }
    let outside = |word: &str| path_outside(word, dir, project);
    // The first operand of these is a pattern or a script, not a file,
    // unless an option gives that.
    let patterned = matches!(head, "grep" | "egrep" | "fgrep" | "rg" | "sed");
    let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
    if follows_symlinks(head, &args) {
        return true;
    }
    let mut pattern_pending = patterned
        && !has_short_flag(&args, 'e')
        && !has_short_flag(&args, 'f')
        && !args.iter().any(|a| {
            ["--regexp", "--expression", "--file"]
                .iter()
                .any(|o| a.split_once('=').map_or(*a, |(name, _)| name) == *o)
        });
    // Options whose separate value is a pattern, never a file.
    let pattern_value: &[&str] = match head {
        "grep" | "egrep" | "fgrep" => &["-e", "--regexp"],
        "sed" => &["-e", "--expression"],
        "rg" => &[
            "-e",
            "--regexp",
            "-g",
            "--glob",
            "--iglob",
            "-r",
            "--replace",
            "-t",
            "--type",
            "-T",
            "--type-not",
            "--type-add",
        ],
        _ => &[],
    };
    let mut operands_only = false;
    let mut operands = 0;
    let mut find_words = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let word = args[i];
        i += 1;
        // An input redirection, which any command reads: `< file`, `<file`,
        // `0<file`; `<&3` and here-documents and -strings read no file.
        if let Some(target) = word
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .strip_prefix('<')
        {
            if target.starts_with(['<', '&']) {
                continue;
            }
            let target = if target.is_empty() {
                i += 1;
                args.get(i - 1).copied().unwrap_or("")
            } else {
                target
            };
            if outside(target) {
                return true;
            }
            continue;
        }
        if !reader {
            continue;
        }
        if head == "find" {
            find_words.push(word);
            continue;
        }
        if !operands_only && word == "--" {
            operands_only = true;
            continue;
        }
        if !operands_only && word.starts_with('-') && word.len() > 1 {
            if pattern_value.contains(&word) {
                i += 1;
            } else if let Some((_, value)) = word.strip_prefix("--").and_then(|w| w.split_once('='))
            {
                if outside(value) {
                    return true;
                }
            }
            continue;
        }
        if pattern_pending {
            pattern_pending = false;
            continue;
        }
        if outside(word) {
            return true;
        }
        operands += 1;
    }
    if find_reads_outside(&find_words, outside) {
        return true;
    }
    // Without a file to read the others read standard input; these read
    // the directory they run in, and `git` that repository's config.
    let reads_dir = match head {
        "ls" | "du" | "tree" | "find" | "git" => true,
        "rg" => operands == 0,
        "grep" | "egrep" | "fgrep" => {
            operands == 0
                && (has_short_flag(&args, 'r')
                    || has_short_flag(&args, 'R')
                    || has_long_option(&args, "recursive")
                    || has_long_option(&args, "dereference-recursive"))
        }
        _ => false,
    };
    reads_dir
        && dir.is_none_or(|dir| {
            let dir = real_path(dir);
            !project.holds(&dir) || (head == "git" && in_bare_repository(&dir))
        })
}

/// Whether git run in `dir` would take a directory laid out as a bare
/// repository for the one it is in, and run what its `config` names
/// (`core.fsmonitor`): a clone can carry one as plain files.
fn in_bare_repository(dir: &Path) -> bool {
    dir.ancestors()
        .take_while(|dir| !dir.join(".git").exists())
        .any(|dir| {
            dir.join("HEAD").exists() && dir.join("objects").is_dir() && dir.join("refs").is_dir()
        })
}

/// Whether `find` with `args` reads beyond the project by `outside`: at
/// its starting points (BSD's `-f path` among them), or at a file one of
/// its tests compares with or takes the starting points from. The rest of
/// the expression is names and patterns (`-path '*/.git*'`), no path.
fn find_reads_outside(args: &[&str], outside: impl Fn(&str) -> bool) -> bool {
    let mut i = 0;
    // Leading options: GNU `-H -L -P -D debug -O3`, BSD `-E -H -L -P -X -d
    // -s -x` and `-f path`.
    while let Some(&arg) = args.get(i) {
        i += 1;
        match arg {
            "-D" => i += 1,
            "-f" => match args.get(i) {
                Some(path) if outside(path) => return true,
                _ => i += 1,
            },
            "--" => break,
            _ if arg.starts_with("-O")
                || arg.len() > 1
                    && arg
                        .strip_prefix('-')
                        .is_some_and(|flags| flags.chars().all(|c| "EHLPXdsx".contains(c))) => {}
            _ => {
                i -= 1;
                break;
            }
        }
    }
    // The starting points, up to the expression.
    while let Some(&arg) = args.get(i) {
        if arg.starts_with('-') || matches!(arg, "(" | ")" | "!" | ",") {
            break;
        }
        if outside(arg) {
            return true;
        }
        i += 1;
    }
    // `-newerXY` compares with a file too, save the `t` form's time.
    let names_file = |test: &str| {
        matches!(test, "-samefile" | "-anewer" | "-cnewer" | "-files0-from")
            || test
                .strip_prefix("-newer")
                .is_some_and(|xy| xy.is_empty() || !xy.ends_with('t'))
    };
    let mut expression = args[i.min(args.len())..].iter();
    while let Some(arg) = expression.next() {
        if names_file(arg) && expression.next().is_some_and(|file| outside(file)) {
            return true;
        }
    }
    false
}

/// Whether the look-only command `head` with `args` follows the symlinks it
/// meets while walking a tree: an in-project link can lead it anywhere, so
/// such a walk counts as a read beyond the project. A symlink named as an
/// operand is not meant here — [`path_outside`] already judges where it
/// leads.
fn follows_symlinks(head: &str, args: &[&str]) -> bool {
    match head {
        "rg" => has_short_flag(args, 'L') || has_long_option(args, "follow"),
        "grep" | "egrep" | "fgrep" => {
            has_short_flag(args, 'R') || has_long_option(args, "dereference-recursive")
        }
        "ls" | "du" => has_short_flag(args, 'L') || has_long_option(args, "dereference"),
        "tree" => has_short_flag(args, 'l'),
        // `-H` and `-L` lead the arguments, alone or together (`-HL`);
        // `-follow` is an expression.
        "find" => args.iter().any(|a| {
            *a == "-follow"
                || a.strip_prefix('-').is_some_and(|flags| {
                    !flags.is_empty()
                        && flags.chars().all(|c| matches!(c, 'H' | 'L' | 'P'))
                        && flags.contains(['H', 'L'])
                })
        }),
        _ => false,
    }
}

/// Whether the shell word `word`, a path run from `dir`, leads outside
/// `project` (a real path); `/dev/null` and `-` (standard input) do not.
fn path_outside(word: &str, dir: Option<&Path>, project: &Project) -> bool {
    path_leads_beyond(word, dir, |path| project.holds(path))
}

/// Whether the path `word`, taken in `dir`, leads to a real path `allowed`
/// does not hold, or to one that cannot be told: see [`path_outside`].
fn path_leads_beyond(word: &str, dir: Option<&Path>, allowed: impl Fn(&Path) -> bool) -> bool {
    if word.is_empty() || word == "-" || word == "/dev/null" {
        return false;
    }
    // `.*` and `.?` match `..` in some shells, `{..,x}` spells it out.
    let dotted_glob = word
        .split('/')
        .any(|c| c.starts_with('.') && c.contains(['*', '?', '[']));
    if dotted_glob || (word.contains('{') && word.contains("..")) {
        return true;
    }
    let path = if word == "~" || word.starts_with("~/") {
        match home() {
            Some(home) => home.join(word[1..].trim_start_matches('/')),
            None => return true,
        }
    } else if word.starts_with('~') {
        // Another user's home.
        return true;
    } else if Path::new(word).is_absolute() {
        std::path::PathBuf::from(word)
    } else {
        match dir {
            Some(dir) => dir.join(word),
            None => return true,
        }
    };
    !allowed(&real_path(&path))
}

/// The home directory, for `~`.
pub(in crate::permissions) fn home() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(std::path::PathBuf::from)
}

/// Where `cd target` leads from `dir`; `None` when it cannot be told.
pub(super) fn change_dir(dir: Option<&Path>, target: Option<&str>) -> Option<std::path::PathBuf> {
    let target = target.unwrap_or("~");
    let quoted = target.starts_with(['"', '\'']);
    if quoted && !(target.len() > 1 && target.ends_with(&target[..1])) {
        return None; // a quoted path with spaces, split apart
    }
    let target = target.trim_matches(['"', '\'']);
    if target == "-" || target.contains(['$', '`', '(', '*', '?']) {
        return None;
    }
    let path = if target == "~" {
        home()?
    } else if let Some(rest) = target.strip_prefix("~/") {
        home()?.join(rest)
    } else if Path::new(target).is_absolute() {
        std::path::PathBuf::from(target)
    } else {
        dir?.join(target)
    };
    Some(normalize(&path))
}

/// A program named by a path, resolved from `dir` and shown as file tools
/// show paths: project-relative inside `project`, absolute outside. `None`
/// for a bare name (found on `PATH`) or a relative path from an unknown
/// directory.
pub(super) fn resolve_program(head: &str, dir: Option<&Path>, project: &Path) -> Option<String> {
    if !head.contains('/') {
        return None;
    }
    let head = head.trim_matches(['"', '\'']);
    let path = if Path::new(head).is_absolute() {
        std::path::PathBuf::from(head)
    } else if let Some(rest) = head.strip_prefix("~/") {
        home()?.join(rest)
    } else {
        dir?.join(head)
    };
    Some(relative_to_project(
        &normalize(&path).to_string_lossy(),
        project,
    ))
}
