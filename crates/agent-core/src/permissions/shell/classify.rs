//! Whether a command only looks, delegates, or destroys.

use super::words::{expand_braces, shell_words};
use crate::permissions::normalize;
use std::path::Path;

/// Whether `word` can name a shell variable.
pub(super) fn is_shell_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `part` without the shell's reserved words, which run nothing of their
/// own: after `if`, `then`, `do`, `!` and the like, the command that follows
/// is what runs, while a closing word (`fi`, `done`, `esac`, `}`) or a
/// `for`/`select`/`case` header runs nothing — a substitution in a header
/// still marks the whole line. `None` when nothing is left to judge.
pub(super) fn without_shell_keywords(part: &str) -> Option<&str> {
    const LEADING: [&str; 10] = [
        "if", "then", "else", "elif", "do", "while", "until", "!", "{", "time",
    ];
    let mut rest = part;
    loop {
        let (word, tail) = rest
            .split_once(char::is_whitespace)
            .map_or((rest, ""), |(word, tail)| (word, tail.trim_start()));
        if !LEADING.contains(&word) {
            break;
        }
        rest = tail;
    }
    let head = rest.split_whitespace().next()?;
    let closes = matches!(head, "fi" | "done" | "esac" | "}")
        && without_harmless_redirections(rest).trim() == head;
    if closes || matches!(head, "for" | "select" | "case") {
        return None;
    }
    Some(rest)
}

/// `part` without the redirections that write no file: one stream pointed
/// at another (`2>&1`, `>&2`) or at `/dev/null`, either spelled in one word
/// or with the target apart (`2> /dev/null`).
pub(super) fn without_harmless_redirections(part: &str) -> String {
    let words: Vec<&str> = part.split_whitespace().collect();
    let mut kept = Vec::with_capacity(words.len());
    let mut i = 0;
    while i < words.len() {
        let word = words[i];
        let target = word
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
            .trim_start_matches(">>")
            .trim_start_matches('>');
        let is_redirection = word
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == '&')
            .starts_with('>');
        if is_redirection && target.is_empty() && words.get(i + 1) == Some(&"/dev/null") {
            i += 2;
            continue;
        }
        let harmless = target == "/dev/null"
            || target
                .strip_prefix('&')
                .is_some_and(|fd| !fd.is_empty() && fd.chars().all(|c| c.is_ascii_digit()));
        if !(is_redirection && harmless) {
            kept.push(word);
        }
        i += 1;
    }
    kept.join(" ")
}

/// Whether `part` has a `>` or a `<(` outside quotes and escapes: an output
/// redirection or a process substitution. Quoted, they are text for the
/// program, as in `grep '->'`.
fn redirects_or_substitutes_process(part: &str) -> bool {
    let chars: Vec<char> = part.chars().collect();
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some('"') if c == '\\' => i += 1,
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '\\' => i += 1,
                '\'' | '"' => quote = Some(c),
                '>' => return true,
                '<' if chars.get(i + 1) == Some(&'(') => return true,
                _ => {}
            },
        }
        i += 1;
    }
    false
}

/// Commands that only read state; a redirection into a file disqualifies a
/// command, while pointing one stream at another (`2>&1`) or at `/dev/null`
/// does not. A command that can write a file or run another program through
/// its arguments counts only when those arguments are absent.
#[must_use]
pub fn is_read_only_command(part: &str) -> bool {
    let part = without_harmless_redirections(part);
    if redirects_or_substitutes_process(&part) {
        return false;
    }
    // `-{depth,exec}` reaches `find` as `-exec` too.
    let Some(part) = expand_braces(&part) else {
        return false;
    };
    // An array subscript is arithmetic in bash, and arithmetic runs the
    // substitutions in it however they were quoted: `test -v 'a[$(rm x)]'`.
    if part.contains('[') && (part.contains("$(") || part.contains('`')) {
        return false;
    }
    if evaluates_a_value(&part) {
        return false;
    }
    // Quotes and backslashes only join a word for the program: `-del''ete`
    // reaches `find` as `-delete`. Without them an option is seen as the
    // program gets it; a quoted space splitting a word in two can only make
    // a command look less read-only.
    let bare: String = part
        .chars()
        .filter(|c| !matches!(c, '\'' | '"' | '\\'))
        .collect();
    let words: Vec<&str> = bare.split_whitespace().collect();
    let Some((&head, args)) = words.split_first() else {
        return false;
    };
    // Commands no argument turns into a write. `cd`, `pushd` and `popd`
    // only move the rest of the one command line.
    const PLAIN: [&str; 29] = [
        "ls", "cat", "head", "tail", "wc", "pwd", "echo", "grep", "egrep", "fgrep", "which",
        "stat", "du", "cut", "tr", "basename", "dirname", "realpath", "printenv", "whoami",
        "uname", "true", "false", "cd", "pushd", "popd", "[", "[[", "test",
    ];
    if matches!(head, "[" | "[[" | "test") && evaluates_an_operand(args) {
        return false;
    }
    if PLAIN.contains(&head) {
        return true;
    }
    // Not `cargo` or `rustc`: rustup runs them from the toolchain a
    // project's `rust-toolchain.toml` names, which may be a path into the
    // project itself.
    const VERSIONED: [&str; 24] = [
        "rustup", "node", "npm", "pnpm", "yarn", "bun", "deno", "python", "python3", "pip", "pip3",
        "uv", "ruby", "java", "gcc", "clang", "make", "cmake", "git", "docker", "kubectl", "gh",
        "brew", "tsc",
    ];
    match head {
        // `env <command>` runs that command.
        "env" => args.is_empty(),
        "date" => !args.iter().any(|a| *a == "-s" || a.starts_with("--set")),
        // `--compress-program` runs a program on the temporary files.
        "sort" => {
            !has_short_flag(args, 'o')
                && !has_long_option(args, "output")
                && !has_long_option(args, "compress-program")
        }
        // `-o` writes the listing to a file, `-R` writes one per directory.
        "tree" => !has_short_flag(args, 'o') && !has_short_flag(args, 'R'),
        // A second operand is the file `uniq` writes to.
        "uniq" => args.iter().filter(|a| !a.starts_with('-')).count() <= 1,
        // `--pre` runs a program on every file searched (`--pre-glob` picks
        // the files), `--hostname-bin` one to name the host for hyperlinks.
        // ripgrep takes no abbreviated long options.
        "rg" => !args.iter().any(|a| {
            let name = a.split_once('=').map_or(*a, |(name, _)| name);
            matches!(name, "--pre" | "--pre-glob" | "--hostname-bin")
        }),
        // `-C` compiles a magic file next to the source.
        "file" => !args.iter().any(|a| *a == "-C" || *a == "--compile"),
        "find" => !["-delete", "-exec", "-ok", "-fprint", "-fls"]
            .iter()
            .any(|action| bare.contains(action)),
        // A toolchain's version: none of these reads a project file or runs
        // a script to answer it.
        _ if args == ["--version"] && VERSIONED.contains(&head) => true,
        // `-v` assigns the output to a variable a later command reads.
        "printf" => !args.iter().any(|a| a.starts_with("-v")),
        // `command NAME` runs NAME; `-v` and `-V` only say what it is.
        "command" => matches!(args.first().copied(), Some("-v" | "-V")),
        "type" => true,
        "rustup" => matches!(
            args,
            ["show", ..] | ["toolchain" | "target" | "component", "list", ..]
        ),
        "go" => args == ["version"],
        // `git config key ''` sets the key, though the empty word is gone
        // from `args`.
        "git" => {
            is_read_only_git(args)
                && !(args.contains(&"config") && (part.contains("''") || part.contains("\"\"")))
        }
        "gh" | "glab" | "tea" => is_read_only_forge(head, args),
        "sed" => shell_words(&part).is_some_and(|words| is_print_only_sed(&words[1..])),
        _ => false,
    }
}

/// Whether a `${…}` in `part` takes a variable's value as code: bash
/// evaluates the value of a name in arithmetic — an array subscript
/// (`${a[i]}`) or a substring's offset and length (`${s:i:n}`) — as an
/// expression, running the substitutions in it, and runs them in what
/// `${!x}` names and in the prompt `${x@P}` expands. A session keeps the
/// variables an earlier command set, so the value cannot be told from the
/// command alone. Quotes are not looked at: asking about a `${…}` single
/// quotes keep literal costs little.
fn evaluates_a_value(part: &str) -> bool {
    let mut rest = part;
    while let Some(at) = rest.find("${") {
        rest = &rest[at + 2..];
        let body = &rest[..rest.find('}').unwrap_or(rest.len())];
        if body.starts_with('!') {
            return true;
        }
        let name = body.strip_prefix('#').unwrap_or(body);
        let name_end = name
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(name.len());
        let mut after = &name[name_end..];
        if let Some(index) = after.strip_prefix('[') {
            let end = index.find(']').unwrap_or(index.len());
            let index_is_code = !(index[..end] == *"@"
                || index[..end] == *"*"
                || index[..end].chars().all(|c| c.is_ascii_digit()));
            if index_is_code {
                return true;
            }
            after = index.get(end + 1..).unwrap_or("");
        }
        let offset_is_code = after.strip_prefix(':').is_some_and(|offset| {
            !offset.starts_with(['-', '=', '?', '+'])
                && !offset
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, ':' | ' ' | '-'))
        });
        if after.starts_with('@') || offset_is_code {
            return true;
        }
    }
    false
}

/// Whether a test (`[`, `[[`, `test`) evaluates an operand as code: one
/// beside an arithmetic comparison that is not a number, which bash takes
/// as an expression — a name's value included, and the substitutions in
/// it — or the variable `-v` asks about, given by a value or with a
/// subscript.
fn evaluates_an_operand(args: &[&str]) -> bool {
    let number = |word: &str| {
        let digits = word.strip_prefix(['-', '+']).unwrap_or(word);
        !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
    };
    args.iter().enumerate().any(|(i, word)| match *word {
        "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
            let before = i.checked_sub(1).and_then(|i| args.get(i));
            let after = args.get(i + 1);
            !before.is_some_and(|w| number(w)) || !after.is_some_and(|w| number(w))
        }
        "-v" => args
            .get(i + 1)
            .is_some_and(|name| name.contains(['$', '[', '`'])),
        _ => false,
    })
}

/// `sed` that only prints: no in-place edit, no script file, and every
/// script made of addresses and the commands that print, number, stop or
/// skip lines (`p`, `l`, `=`, `q`, `Q`, `d`). Substitution, `w`, `r`, `e`
/// and the rest are left out, so nothing is written or run.
fn is_print_only_sed(args: &[String]) -> bool {
    let mut scripts: Vec<&str> = Vec::new();
    let mut operands: Vec<&str> = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        match arg {
            "-n" | "--quiet" | "--silent" | "-E" | "-r" | "--regexp-extended" | "-u"
            | "--unbuffered" | "-z" | "--null-data" | "-s" | "--separate" | "--posix"
            | "--sandbox" => {}
            "-e" | "--expression" => match args.next() {
                Some(script) => scripts.push(script),
                None => return false,
            },
            _ if arg.starts_with("--expression=") => scripts.push(&arg["--expression=".len()..]),
            _ if arg.starts_with("-e") => scripts.push(&arg[2..]),
            // Bundled short flags, `-nE`; `-i` (in place) and `-f` (a script
            // file) are not among them.
            _ if arg.starts_with('-') && arg.len() > 1 => {
                if arg.starts_with("--") || !arg[1..].chars().all(|c| "nEruzs".contains(c)) {
                    return false;
                }
            }
            _ => operands.push(arg),
        }
    }
    if scripts.is_empty() {
        match operands.first() {
            Some(script) => scripts.push(script),
            None => return false,
        }
    }
    scripts.iter().all(|script| print_only_script(script))
}

/// Whether a `sed` script is only addresses with `p`, `l`, `=`, `q`, `Q` or
/// `d`, separated by `;` or new lines.
fn print_only_script(script: &str) -> bool {
    let chars: Vec<char> = script.chars().collect();
    let mut i = 0;
    let skip_blank = |i: &mut usize| {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
    };
    loop {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ';') {
            i += 1;
        }
        if i == chars.len() {
            return true;
        }
        if sed_address(&chars, &mut i) {
            skip_blank(&mut i);
            if chars.get(i) == Some(&',') {
                i += 1;
                skip_blank(&mut i);
                if !sed_address(&chars, &mut i) {
                    return false;
                }
            }
        }
        skip_blank(&mut i);
        if chars.get(i) == Some(&'!') {
            i += 1;
            skip_blank(&mut i);
        }
        match chars.get(i) {
            Some('p' | 'l' | '=' | 'd') => i += 1,
            Some('q' | 'Q') => {
                i += 1;
                skip_blank(&mut i);
                while chars.get(i).is_some_and(char::is_ascii_digit) {
                    i += 1;
                }
            }
            _ => return false,
        }
        skip_blank(&mut i);
        if !matches!(chars.get(i), None | Some(';')) {
            return false;
        }
    }
}

/// Reads one `sed` address at `i` (a line number, `first~step`, `$`,
/// `+N`, `~N`, or a `/regex/` with an optional `I` or `M`), moving past it;
/// `false`, unmoved, when there is none.
fn sed_address(chars: &[char], i: &mut usize) -> bool {
    let start = *i;
    match chars.get(*i) {
        Some(c) if c.is_ascii_digit() => {
            while chars.get(*i).is_some_and(char::is_ascii_digit) {
                *i += 1;
            }
            if chars.get(*i) == Some(&'~') {
                *i += 1;
                while chars.get(*i).is_some_and(char::is_ascii_digit) {
                    *i += 1;
                }
            }
            true
        }
        Some('$') => {
            *i += 1;
            true
        }
        // GNU's `addr,+N` and `addr,~N`, as the end of a range.
        Some('+' | '~') if chars.get(*i + 1).is_some_and(char::is_ascii_digit) => {
            *i += 1;
            while chars.get(*i).is_some_and(char::is_ascii_digit) {
                *i += 1;
            }
            true
        }
        Some('/') => {
            *i += 1;
            loop {
                match chars.get(*i) {
                    None => {
                        *i = start;
                        return false;
                    }
                    Some('\\') => *i += 2,
                    Some('/') => {
                        *i += 1;
                        break;
                    }
                    Some(_) => *i += 1,
                }
            }
            if matches!(chars.get(*i), Some('I' | 'M')) {
                *i += 1;
            }
            true
        }
        _ => false,
    }
}

/// Whether the command runs a program its own name does not tell: a wrapper
/// taking the program as an argument, an inline script, a script named by a
/// path, or a manager pulling an image or a target. A rule for such a command
/// would vouch for every program it might ever run.
#[must_use]
pub(in crate::permissions) fn delegating_command(part: &str) -> bool {
    let words: Vec<&str> = part.split_whitespace().collect();
    let Some((&head, args)) = words.split_first() else {
        return false;
    };
    delegating_words(head, args) || command_layers(part).len() > 1
}

fn delegating_words(head: &str, args: &[&str]) -> bool {
    // `find -exec` and `fd -x` run the program they are handed.
    if matches!(head, "find" | "fd" | "fdfind") {
        return args.iter().any(|a| {
            matches!(
                a.trim_matches(['\'', '"']),
                "-exec" | "-execdir" | "-ok" | "-okdir" | "-x" | "-X" | "--exec" | "--exec-batch"
            )
        });
    }
    if matches!(
        head,
        "env"
            | "command"
            | "builtin"
            | "exec"
            | "source"
            | "."
            | "npx"
            | "bunx"
            | "pnpx"
            | "stdbuf"
            | "ionice"
            | "xargs"
            | "parallel"
            | "timeout"
            | "watch"
            | "nohup"
            | "eval"
            | "nice"
            | "time"
            | "arch"
            | "script"
    ) {
        return true;
    }
    // A script or an interpreter running a snippet: what runs is in the file
    // or the argument, not in the name.
    if matches!(head, "sh" | "bash" | "zsh" | "fish" | "csh" | "dash") {
        return true;
    }
    if head.contains('/') {
        return true;
    }
    if matches!(
        head,
        "python" | "python2" | "python3" | "ruby" | "perl" | "node" | "php"
    ) {
        // `python -c`, and a bare script path, run code the rule cannot show.
        // `python --version` and the like do not.
        return args.iter().any(|a| *a == "-c" || !a.starts_with('-'));
    }
    // `make` runs the targets its Makefile names, `nix`/`orb` a program pulled
    // from outside; both are code the pattern does not name.
    if matches!(head, "make" | "gmake" | "nix" | "orb") {
        return true;
    }
    // `docker run`, `kubectl run`: the image and its command are the payload.
    matches!(
        head,
        "docker" | "podman" | "kubectl" | "npm" | "pnpm" | "yarn" | "bun" | "uv"
    ) && args
        .iter()
        .any(|a| matches!(*a, "run" | "exec" | "start" | "dlx"))
}

/// A program's name as the shell reads it: `\rm` and `'rm'` both run `rm`.
/// A directory stays: `./venv/bin/pip` is not the `pip` on `PATH`.
fn bare_program(word: &str) -> &str {
    word.trim_start_matches('\\').trim_matches(['\'', '"'])
}

/// Programs whose options make them run or delete what a rule for the
/// program would not name (`find -exec`, `find -delete`, `fd -x`), so no
/// rule is offered for the program as a whole.
pub(in crate::permissions) fn runs_through_options(head: &str) -> bool {
    matches!(bare_program(head), "find" | "fd" | "fdfind")
}

/// What follows git's global options (`-C dir`, `-c key=value`,
/// `--no-pager`…): the subcommand and its arguments.
pub(in crate::permissions) fn skip_git_globals<'a, 'b>(args: &'a [&'b str]) -> &'a [&'b str] {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if !arg.starts_with('-') {
            break;
        }
        i += if matches!(
            *arg,
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--config-env"
                | "--super-prefix"
        ) {
            2
        } else {
            1
        };
    }
    &args[i.min(args.len())..]
}

/// The commands a part runs, outermost first: the part itself with its
/// program's name bared ([`bare_program`]), then the command each wrapper
/// (`env`, `xargs`, `timeout`, `sudo`, `command`…) hands its arguments on
/// to, and what `find -exec` runs, with `find -delete` read as the `rm -r`
/// it amounts to. The checks look at every one, so a wrapper hides nothing.
fn command_layers(part: &str) -> Vec<Vec<String>> {
    let mut layers = Vec::new();
    let mut words: Vec<String> = part.split_whitespace().map(str::to_string).collect();
    // A wrapper can wrap another; the bound keeps a contrived line cheap.
    for _ in 0..8 {
        let Some(head) = words.first_mut() else {
            break;
        };
        *head = bare_program(head).to_string();
        let found = find_payloads(&words);
        let inner = wrapped_command(&words);
        layers.push(words);
        layers.extend(found);
        match inner {
            Some(inner) => words = inner,
            None => break,
        }
    }
    layers
}

/// The command a wrapper runs, past the wrapper's own options: `None` for a
/// program that wraps nothing, or a wrapper given no command.
fn wrapped_command(words: &[String]) -> Option<Vec<String>> {
    let (head, args) = words.split_first()?;
    // The options that take the next word as their value.
    let takes_value: &[&str] = match head.as_str() {
        // `command -v` looks a program up instead of running it.
        "command" | "builtin" => {
            if args
                .iter()
                .take_while(|a| a.starts_with('-'))
                .any(|a| a.contains(['v', 'V']))
            {
                return None;
            }
            &[]
        }
        "exec" => &["-a"],
        "env" => &["-u", "-C", "--unset", "--chdir"],
        "nice" => &["-n", "--adjustment"],
        "nohup" | "time" => &[],
        "timeout" => &["-s", "-k", "--signal", "--kill-after"],
        "xargs" => &[
            "-n",
            "-L",
            "-P",
            "-s",
            "-I",
            "-d",
            "-E",
            "-a",
            "--max-args",
            "--max-lines",
            "--max-procs",
            "--max-chars",
            "--delimiter",
            "--arg-file",
            "--eof",
        ],
        "sudo" => &[
            "-u",
            "-g",
            "-C",
            "-D",
            "-h",
            "-p",
            "-r",
            "-t",
            "-U",
            "-T",
            "--user",
            "--group",
            "--chdir",
            "--prompt",
            "--host",
            "--close-from",
            "--role",
            "--type",
            "--other-user",
            "--command-timeout",
        ],
        "doas" => &["-u", "-C"],
        "stdbuf" => &["-i", "-o", "-e"],
        "ionice" => &["-c", "-n", "-p", "-P", "-u"],
        "watch" => &["-n", "--interval"],
        _ => return None,
    };
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if arg == "--" {
            i += 1;
            break;
        }
        // `env NAME=value cmd` sets a variable for the command.
        if head == "env" && !arg.starts_with('-') && arg.contains('=') {
            i += 1;
            continue;
        }
        if !arg.starts_with('-') || arg == "-" {
            break;
        }
        i += if takes_value.contains(&arg.as_str()) {
            2
        } else {
            1
        };
    }
    // `timeout DURATION cmd`.
    if head == "timeout" {
        i += 1;
    }
    let inner = args.get(i..)?;
    (!inner.is_empty()).then(|| inner.to_vec())
}

/// What a `find` runs or deletes: each `-exec`/`-execdir`/`-ok`/`-okdir`
/// command, and for `-delete` an `rm -r` of the paths it starts from.
fn find_payloads(words: &[String]) -> Vec<Vec<String>> {
    let Some((head, args)) = words.split_first() else {
        return Vec::new();
    };
    if head.rsplit('/').next() != Some("find") {
        return Vec::new();
    }
    let unquoted = |a: &String| a.trim_matches(['\'', '"']).to_string();
    let mut layers = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match unquoted(&args[i]).as_str() {
            "-exec" | "-execdir" | "-ok" | "-okdir" => {
                let start = i + 1;
                let end = args[start..]
                    .iter()
                    .position(|a| matches!(unquoted(a).as_str(), ";" | "\\;" | "+"))
                    .map_or(args.len(), |at| start + at);
                if start < end {
                    let mut inner = args[start..end].to_vec();
                    inner[0] = bare_program(&inner[0]).to_string();
                    layers.push(inner);
                }
                i = end;
            }
            "-delete" => {
                let mut removal = vec!["rm".to_string(), "-r".to_string()];
                removal.extend(
                    args.iter()
                        .skip_while(|a| matches!(a.as_str(), "-H" | "-L" | "-P"))
                        .take_while(|a| {
                            !a.starts_with('-') && !matches!(a.as_str(), "(" | "\\(" | "!")
                        })
                        .cloned(),
                );
                if removal.len() == 2 {
                    removal.push(".".to_string());
                }
                layers.push(removal);
            }
            _ => {}
        }
        i += 1;
    }
    layers
}

/// Whether a command removes a directory no reviewer should be trusted with:
/// the filesystem root, the home directory, or the working directory or one
/// above it (its contents by a trailing `*` included). `auto` mode always
/// asks the user about these.
#[must_use]
pub(in crate::permissions) fn critical_removal(part: &str, cwd: &Path) -> bool {
    command_layers(part)
        .iter()
        .any(|words| removes_critical(words, cwd))
}

fn removes_critical(words: &[String], cwd: &Path) -> bool {
    let Some((head, args)) = words.split_first() else {
        return false;
    };
    if !matches!(head.rsplit('/').next().unwrap_or(head), "rm" | "rmdir") {
        return false;
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let cwd = normalize(cwd);
    args.iter()
        .map(|arg| arg.trim_matches(['"', '\'']))
        .filter(|arg| !arg.starts_with('-'))
        .any(|arg| {
            // `dir/*` empties `dir`; a bare `*` empties the working directory.
            let arg = arg.trim_end_matches('*');
            let home_rest = ["~", "$HOME", "${HOME}"].iter().find_map(|name| {
                let rest = arg.strip_prefix(name)?;
                (rest.is_empty() || rest.starts_with('/')).then(|| rest.trim_start_matches('/'))
            });
            let path = match (home_rest, &home) {
                (Some(rest), Some(home)) => home.join(rest),
                _ if Path::new(arg).is_absolute() => std::path::PathBuf::from(arg),
                _ => cwd.join(arg),
            };
            let path = normalize(&path);
            path.parent().is_none()
                || home.as_deref() == Some(path.as_path())
                || cwd.starts_with(&path)
        })
}

/// Whether a command destroys what it cannot recover or reaches beyond this
/// machine: the question that decides whether "allow always" is on offer. A
/// rule for a build, an edit or a `git checkout` states its scope and what it
/// changes can be got back; a rule for `rm -rf`, a `git clean`, a force push
/// or a publish cannot be undone or says nothing about what it destroys.
#[must_use]
pub(in crate::permissions) fn destructive_command(part: &str) -> bool {
    command_layers(part).iter().any(|words| {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        destructive_words(&words)
    })
}

fn destructive_words(words: &[&str]) -> bool {
    let Some((&head, args)) = words.split_first() else {
        return false;
    };
    // Deleting or overwriting what no undo reaches, or acting as another
    // account. `chmod`/`chown` are recoverable but open or lock files down.
    // These system tools are themselves wherever they live: `/bin/rm`.
    if matches!(
        head.rsplit('/').next().unwrap_or(head),
        "rm" | "rmdir"
            | "unlink"
            | "shred"
            | "dd"
            | "mkfs"
            | "sudo"
            | "doas"
            | "truncate"
            | "chmod"
            | "chown"
    ) {
        return true;
    }
    // `git -C dir push`: the subcommand comes after git's own options.
    let args = if head == "git" {
        skip_git_globals(args)
    } else {
        args
    };
    let sub = args.first().copied().unwrap_or("");
    match head {
        "git" => match sub {
            // A push leaves the machine; a clean, a stash drop or a gc deletes
            // what the repository cannot bring back.
            "push" | "clean" | "gc" | "filter-branch" | "restore" => true,
            "rebase" | "reset" => {
                args[1..].iter().any(|a| {
                    *a == "--hard"
                        || *a == "-f"
                        || *a == "--force"
                        || *a == "--force-rebase"
                        || *a == "--no-ff"
                }) || matches!(args.get(1).copied(), Some("hard") | Some("--hard"))
            }
            // Listing looks; deleting and rewiring do not.
            "branch" | "tag" => args[1..]
                .iter()
                .any(|a| matches!(*a, "-d" | "-D" | "--delete")),
            "worktree" => !matches!(args.get(1).copied(), None | Some("list")),
            "stash" => matches!(args.get(1).copied(), Some("drop" | "clear")),
            "remote" => !matches!(
                args.get(1).copied(),
                None | Some("show") | Some("get-url") | Some("-v") | Some("--verbose")
            ),
            _ => false,
        },
        // `cargo add` and `cargo remove` only edit the manifest, which the
        // repository gets back, and run nothing they fetch: a build does
        // that, and a rule for it says so.
        "cargo" if matches!(sub, "add" | "remove" | "rm") => false,
        // Installing, removing and publishing change what is on the machine
        // or put something on it from outside.
        "cargo" | "npm" | "pnpm" | "yarn" | "bun" | "uv" | "pip" | "pip3" => matches!(
            sub,
            "install"
                | "uninstall"
                | "remove"
                | "rm"
                | "publish"
                | "unpublish"
                | "yank"
                | "add"
                | "vendor"
        ),
        // `kubectl delete`, `docker rm`, `gh issue close`, `terraform destroy`.
        "kubectl" | "docker" | "podman" | "gh" | "terraform" | "brew" | "apt" | "yum" => {
            words.iter().skip(1).any(|w| {
                matches!(
                    *w,
                    "delete"
                        | "destroy"
                        | "remove"
                        | "rm"
                        | "down"
                        | "purge"
                        | "uninstall"
                        | "close"
                        | "merge"
                        | "kill"
                )
            })
        }
        _ => false,
    }
}

/// Whether a long option `--name`, or an abbreviation of it, is among
/// `args`, alone or with `=value`: GNU tools and git take any unambiguous
/// prefix of a long option's name (`--out=x` for `--output=x`).
pub(super) fn has_long_option(args: &[&str], name: &str) -> bool {
    args.iter().any(|a| {
        a.strip_prefix("--")
            .map(|a| a.split_once('=').map_or(a, |(key, _)| key))
            .is_some_and(|key| !key.is_empty() && name.starts_with(key))
    })
}

/// Whether a short-option word such as `-ro` carries `flag`.
pub(super) fn has_short_flag(args: &[&str], flag: char) -> bool {
    args.iter()
        .any(|a| a.starts_with('-') && !a.starts_with("--") && a[1..].contains(flag))
}

/// Forge CLIs — `gh` (GitHub), `glab` (GitLab), `tea` (Gitea) — in the
/// forms that only read. `--web` is left out, since it starts a browser, and
/// so is each `api`, which sends any request it is given.
fn is_read_only_forge(cli: &str, args: &[&str]) -> bool {
    if args
        .iter()
        .any(|a| *a == "--web" || *a == "-w" || *a == "--show-token")
    {
        return false;
    }
    let words = forge_words(args);
    let (group, action, then) = (
        words.first().copied(),
        words.get(1).copied(),
        words.get(2).copied(),
    );
    let listing = |action: Option<&str>| matches!(action, None | Some("list" | "ls"));
    let index = |action: Option<&str>| action.is_some_and(|a| a.parse::<u64>().is_ok());
    match (cli, group) {
        (_, None) => false,
        ("gh", Some(group)) => match group {
            "issue" => matches!(action, Some("list" | "view" | "status")),
            "pr" => matches!(action, Some("list" | "view" | "status" | "diff" | "checks")),
            "run" | "workflow" | "release" | "repo" => matches!(action, Some("list" | "view")),
            "label" => action == Some("list"),
            "search" => true,
            _ => false,
        },
        // `ci view` is an interactive view that also runs, retries and
        // cancels jobs, and `ci status` offers to retry from its prompt.
        ("glab", Some(group)) => match group {
            "issue" | "release" => matches!(action, Some("list" | "view")),
            "mr" => matches!(
                action,
                Some("list" | "view" | "diff" | "approvers" | "issues")
            ),
            "ci" => matches!(action, Some("list" | "get" | "trace")),
            "repo" => matches!(action, Some("list" | "view" | "search" | "contributors")),
            "label" | "milestone" => matches!(action, Some("list" | "get")),
            _ => false,
        },
        // A bare `tea issues` lists and `tea issues 5` shows one; a bare
        // `tea comments 5 text`, by contrast, posts the text.
        ("tea", Some(group)) => match group {
            "issues" | "issue" | "i" => listing(action) || index(action),
            "pulls" | "pull" | "pr" => {
                listing(action) || index(action) || matches!(action, Some("review-comments" | "rc"))
            }
            "repos" | "repo" => {
                listing(action)
                    || matches!(action, Some("search" | "s"))
                    || action.is_some_and(|a| a.contains('/'))
            }
            "releases" | "release" | "r" | "labels" | "label" | "milestones" | "milestone"
            | "ms" | "branches" | "branch" | "b" | "notifications" | "notification" | "n"
            | "times" | "time" | "t" => listing(action),
            "comments" | "comment" | "c" => matches!(action, Some("list" | "ls")),
            "actions" | "action" => match action {
                Some("runs" | "run") => {
                    matches!(
                        then,
                        Some("list" | "ls" | "view" | "show" | "get" | "logs" | "log")
                    )
                }
                Some("workflows" | "workflow") => {
                    matches!(then, Some("list" | "ls" | "view" | "show" | "get"))
                }
                _ => false,
            },
            "whoami" => true,
            _ => false,
        },
        _ => false,
    }
}

/// The positional words of a forge CLI call: options are dropped, and so is
/// the value of an option that takes one as a word of its own (`-R owner/repo`,
/// `--state closed`), so the value is not taken for a subcommand.
fn forge_words<'a>(args: &[&'a str]) -> Vec<&'a str> {
    // Options that take a value in every CLI that has them.
    const TAKES_VALUE: [&str; 19] = [
        "-R",
        "--repo",
        "-r",
        "-o",
        "--output",
        "-F",
        "-l",
        "--login",
        "--label",
        "--state",
        "-L",
        "--limit",
        "-p",
        "--page",
        "-P",
        "--per-page",
        "-q",
        "--jq",
        "--json",
    ];
    let mut words = Vec::with_capacity(args.len());
    let mut iter = args.iter();
    while let Some(&arg) = iter.next() {
        if TAKES_VALUE.contains(&arg) {
            iter.next();
        } else if !arg.starts_with('-') {
            words.push(arg);
        }
    }
    words
}

/// The words of a `git branch` or `git tag` listing with the value of each
/// listing option given as a word of its own (`--merged main`,
/// `--sort -committerdate`) left out, so the value is not taken for the name
/// of a branch or tag to create. The options are kept, so they still have to
/// be listing ones.
fn without_flag_values<'a>(args: &[&'a str]) -> Vec<&'a str> {
    const TAKES_VALUE: [&str; 7] = [
        "--contains",
        "--no-contains",
        "--merged",
        "--no-merged",
        "--points-at",
        "--sort",
        "--format",
    ];
    let mut kept = Vec::with_capacity(args.len());
    let mut iter = args.iter().peekable();
    while let Some(&arg) = iter.next() {
        kept.push(arg);
        if TAKES_VALUE.contains(&arg) {
            // `--sort` takes `-committerdate`; the others take a commit.
            iter.next_if(|next| arg == "--sort" || !next.starts_with('-'));
        }
    }
    kept
}

/// Whether `git config` with `args` only reads. Git takes its options in any
/// order, and what it does with `key value --get` depends on its version —
/// some set the key — so only the plain forms count: the options that choose
/// a scope or how to print, the reading action, then what it reads.
fn reads_git_config(args: &[&str]) -> bool {
    fn skip_display<'a, 'b>(mut args: &'a [&'b str]) -> &'a [&'b str] {
        while let [first, rest @ ..] = args {
            let shows = matches!(
                *first,
                "--global"
                    | "--system"
                    | "--local"
                    | "--worktree"
                    | "--includes"
                    | "--no-includes"
                    | "--show-origin"
                    | "--show-scope"
                    | "--name-only"
                    | "--null"
                    | "-z"
                    | "--bool"
                    | "--int"
                    | "--path"
            ) || first.starts_with("--type=");
            if !shows {
                break;
            }
            args = rest;
        }
        args
    }
    // A word the shell may turn into several could bring a value along.
    let plain = |word: &str| !word.starts_with('-') && !word.contains(['$', '`']);
    let is_key = |word: &str| plain(word) && word.contains('.') && !word.contains(['*', '?', '[']);
    match skip_display(args) {
        ["list" | "-l" | "--list", rest @ ..] => skip_display(rest).is_empty(),
        ["get", rest @ ..] => {
            let mut rest = skip_display(rest);
            while let ["--all" | "--regexp" | "--show-names" | "--no-show-names", more @ ..] = rest
            {
                rest = skip_display(more);
            }
            matches!(rest, [key] if plain(key))
        }
        ["--get" | "--get-all" | "--get-regexp" | "--get-urlmatch", rest @ ..] => {
            matches!(skip_display(rest), [key] | [key, _] if plain(key))
                && rest.last().is_some_and(|last| plain(last))
        }
        [key] => is_key(key),
        _ => false,
    }
}

/// `git` subcommands that only look: `branch`, `tag`, `remote`, `stash`,
/// `worktree`, `reflog` and `config` count only when they list or get, since
/// the same subcommands also delete, rename and rewire.
fn is_read_only_git(mut args: &[&str]) -> bool {
    // Global options that only choose how to look. `-c` is left out, since
    // it can set a pager or an alias that runs a program, and so is `-C`:
    // another repository's config (`core.fsmonitor`, `diff.external`) runs
    // programs of its choosing even on `git status`.
    while let ["--no-pager" | "-P" | "--no-optional-locks", rest @ ..] = args {
        args = rest;
    }
    let Some((&sub, rest)) = args.split_first() else {
        return false;
    };
    match sub {
        "status" | "blame" | "rev-parse" | "ls-files" | "ls-tree" | "cat-file" | "describe"
        | "merge-base" | "for-each-ref" | "show-ref" | "name-rev" | "count-objects" => true,
        // `-O` opens the matches in a pager program of its choosing.
        "grep" => !has_short_flag(rest, 'O') && !has_long_option(rest, "open-files-in-pager"),
        "stash" => matches!(rest.first(), Some(&("list" | "show"))),
        "worktree" => matches!(rest.first(), Some(&"list")),
        // `expire` and `delete` rewrite the log; a ref name shows it, but is
        // left to ask rather than told apart from a future subcommand.
        "reflog" => match rest.first() {
            None => true,
            Some(&first) => matches!(first, "show" | "list" | "exists") || first.starts_with('-'),
        },
        "config" => reads_git_config(rest),
        "diff" | "log" | "show" | "rev-list" | "shortlog" | "cherry" | "range-diff" => {
            !has_long_option(rest, "output")
        }
        // Without `--list`, a bare name creates a tag; `-d`, `-a`, `-s`,
        // `-f` and the rest are left out.
        "tag" => {
            const LISTING: [&str; 16] = [
                "-l",
                "--list",
                "-n",
                "--column",
                "--no-column",
                "-i",
                "--ignore-case",
                "--color",
                "--no-color",
                "--contains",
                "--no-contains",
                "--merged",
                "--no-merged",
                "--points-at",
                "--sort",
                "--format",
            ];
            const LISTING_WITH_VALUE: [&str; 9] = [
                "--sort=",
                "--format=",
                "--color=",
                "--column=",
                "--contains=",
                "--no-contains=",
                "--merged=",
                "--no-merged=",
                "--points-at=",
            ];
            let list = rest.iter().any(|a| *a == "-l" || *a == "--list");
            without_flag_values(rest).iter().all(|a| {
                LISTING.contains(a)
                    || LISTING_WITH_VALUE.iter().any(|p| a.starts_with(p))
                    || a.strip_prefix("-n")
                        .is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))
                    || (list && !a.starts_with('-'))
            })
        }
        "branch" => {
            const LISTING: [&str; 22] = [
                "-a",
                "--all",
                "-r",
                "--remotes",
                "-v",
                "-vv",
                "--verbose",
                "--show-current",
                "--color",
                "--no-color",
                "--column",
                "--no-column",
                "-i",
                "--ignore-case",
                "--contains",
                "--no-contains",
                "--merged",
                "--no-merged",
                "--omit-empty",
                "--points-at",
                "--sort",
                "--format",
            ];
            const LISTING_WITH_VALUE: [&str; 10] = [
                "--sort=",
                "--format=",
                "--color=",
                "--column=",
                "--contains=",
                "--no-contains=",
                "--merged=",
                "--no-merged=",
                "--points-at=",
                "--abbrev=",
            ];
            // Without `--list`, a bare name creates a branch; with it, a
            // name is a pattern to list.
            let list = rest.iter().any(|a| *a == "-l" || *a == "--list");
            without_flag_values(rest).iter().all(|a| {
                *a == "-l"
                    || *a == "--list"
                    || LISTING.contains(a)
                    || LISTING_WITH_VALUE.iter().any(|p| a.starts_with(p))
                    || (list && !a.starts_with('-'))
            })
        }
        "remote" => matches!(rest, [] | ["-v" | "--verbose"] | ["show" | "get-url", ..]),
        _ => false,
    }
}
