//! Shell commands: how a line splits, which parts only look, and where they read and write.

use super::*;

#[test]
fn shell_commands_are_split_and_each_part_judged() {
    let mut rules = PermissionRules::default();
    rules.add("shell", "cargo *", Decision::Allow);
    rules.add("shell", "git push*", Decision::Ask);
    let (hooks, _) = hooks(rules, vec![]);
    use Decision::{Allow, Ask};
    check_cases(
        &[
            ("cargo build", Allow),
            ("cargo build && cargo test", Allow),
            // git status is read-only.
            ("cargo build && git status", Allow),
            ("cargo build && rm -rf target", Ask),
            ("cargo build; git push", Ask),
            // A substitution.
            ("cargo run -- $(cat cmd)", Ask),
            ("cargo run -- `cat cmd`", Ask),
            // Quotes are not separators.
            ("echo 'a && b'", Allow),
            // A redirection is a write.
            ("ls > out.txt", Ask),
            ("find . -name '*.rs'", Allow),
            ("find . -delete", Ask),
            ("git log | head", Allow),
            // env runs its command.
            ("env rm -rf .", Ask),
            ("git branch -D main", Ask),
            ("git branch -vv", Allow),
            ("if [ -f Cargo.toml ]; then cargo build; fi", Allow),
            ("[ -d target ] && cargo test", Allow),
            ("for f in a b; do echo $f; done", Allow),
            // The header is no part, but it tells what `$f` reads.
            ("for f in a b; do cat $f; done", Allow),
            ("if true; then rm -rf x; fi", Ask),
            // A substitution in a loop header.
            ("for f in $(ls); do cat $f; done", Ask),
        ],
        |cmd| hooks.decide(&bash(cmd), &ctx()),
    );
}

/// A `case` clause runs the command after its pattern, in the header's
/// segment as in the ones after it.
#[test]
fn a_case_clause_is_judged_by_the_command_it_runs() {
    let (asking, _) = hooks(rules("mode = \"ask\""), vec![]);
    let decide = |cmd: &str| asking.decide(&bash(cmd), &ctx());
    for unsafe_clause in [
        "case x in a) rm -rf ~;; esac",
        "case x in (a) rm -rf ~;; esac",
        "if true; then case x in a) rm -rf ~;; esac; fi",
        "case x in a) ls;; b) rm -rf ~;; esac",
        "case x in\na) rm -rf ~;;\nesac",
    ] {
        assert_eq!(decide(unsafe_clause), Decision::Ask, "{unsafe_clause}");
    }
    assert_eq!(
        decide("case x in a) ls;; b) wc -l x;; esac"),
        Decision::Allow
    );
    assert_eq!(decide("case x in a) ;; esac"), Decision::Allow);
    // A pattern's alternatives read as a pipe: the one before the `|` is
    // left as a command of its own, which asks unless a rule allows it.
    assert_eq!(
        split_shell("case $x in a) rm a;; b|c) rm b;; esac").parts,
        vec!["rm a", "b", "rm b"]
    );

    let (plan, _) = hooks(rules("mode = \"plan\""), vec![]);
    assert_eq!(
        plan.decide(&bash("case x in a) rm -rf ~;; esac"), &ctx()),
        Decision::Deny
    );
}

#[test]
fn commands_run_through_a_back_door_are_not_look_only() {
    let (hooks, _) = hooks(PermissionRules::default(), vec![]);
    let decide = |cmd: &str| hooks.decide(&bash(cmd), &ctx());
    for command in [
        // bash 5.3, ksh93 and mksh run a command in `${ …; }`.
        "echo ${ touch x; }",
        "echo \"${ touch x; }\"",
        "echo ${|touch x; }",
        "cat <<EOF\n${ touch x; }\nEOF",
        // An array subscript is arithmetic, which substitutes even what
        // single quotes kept from the shell.
        "test -v 'a[$(touch x)]'",
        "[ -v 'a[$(touch x)]' ]",
        "[[ 'a[$(touch x)]' -eq 0 ]]",
        // Quotes and backslashes join an option back together.
        "find . -del''ete",
        "find . -de\\lete",
        "find . '-exec' rm {} +",
        "sort -'o' out in",
        "rg --'pre'=sh x",
        // Braces make words before a program sees them.
        "find . -{depth,exec} touch x +",
        "find . -{e..e}xec touch x +",
        "find . -{depth,{print,delete}}",
        "sort -{o,n} out",
        "echo {1..100000}",
    ] {
        assert_eq!(decide(command), Decision::Ask, "{command}");
    }
    // A value set by an earlier command of a session, taken as code.
    for command in [
        "[[ $x -eq 0 ]]",
        "[[ x -gt 3 ]]",
        "[ \"$n\" -lt 2 ]",
        "test 1 -ne \"$n\"",
        "test -v \"$x\"",
        "[[ -v $x ]]",
        "[ -v 'a[i]' ]",
        "echo ${x@P}",
        "echo ${a[@]@P}",
        "echo \"${!x}\"",
        "echo ${a[i]}",
        "echo ${a[$i]}",
        "echo ${s:i}",
        "echo ${s:0:n}",
    ] {
        assert_eq!(decide(command), Decision::Ask, "{command}");
    }
    for command in [
        "[ 1 -eq 1 ]",
        "[[ -10 -lt +3 ]]",
        "[ -v HOME ]",
        "[ -z \"$x\" ] && ls",
        "echo ${a[0]} ${a[@]} ${a[*]} ${#a[@]}",
        "echo ${s:1:2} ${s:-x} ${s:=y} ${s:+z}",
        "echo ${HOME} \"${PWD}\"",
        "[ -n \"${PWD}\" ] && ls",
        "grep 'a[0-9]' src/x",
    ] {
        assert_eq!(decide(command), Decision::Allow, "{command}");
    }
}

fn ctx_in(shell: ShellSyntax) -> ToolContext {
    ToolContext {
        tool: crate::ToolTraits {
            shell,
            ..crate::ToolTraits::default()
        },
        ..ctx()
    }
}

#[test]
fn a_fish_command_is_judged_as_fish_runs_it() {
    let mut rules = PermissionRules::default();
    rules.add("shell", "ls *", Decision::Allow);
    rules.add("shell", "echo *", Decision::Allow);
    rules.add("shell", "rm *", Decision::Deny);
    let (hooks, _) = hooks(rules, vec![]);
    let fish = ctx_in(ShellSyntax::Fish);
    let decide = |cmd: &str| hooks.decide(&bash(cmd), &fish);
    for command in [
        // `(…)` substitutes in fish: no `allow` vouches for it.
        "ls (touch x)",
        "ls a(touch x)b",
        "cat (ls)",
        // `\'` keeps a fish string open past what POSIX takes for its end.
        r"echo 'a\' b' ; touch x",
        // An escape standing for another character.
        r"find . \x2ddelete",
        // What the reading cannot vouch for.
        "switch $x; case a; touch a; end",
        "cat <<EOF",
    ] {
        assert_eq!(decide(command), Decision::Ask, "{command}");
    }
    for command in [
        "ls -la",
        "git status; and git log -1",
        "test -f Cargo.toml; or echo missing",
        "for f in src/*.rs; wc -l $f; end",
        "begin; ls; echo done; end",
        "if test -d target; ls target; else; echo none; end",
        "echo `ls` '(x)'",
    ] {
        assert_eq!(decide(command), Decision::Allow, "{command}");
    }
    assert_eq!(decide("ls; and rm -r x"), Decision::Deny);
    assert_eq!(
        hooks.decide(&bash("ls (touch x)"), &ctx()),
        Decision::Allow,
        "POSIX reads the parenthesis as text"
    );
    assert!(!is_read_only_call(&bash("ls (touch x)"), ShellSyntax::Fish));
    assert!(!is_read_only_call(&bash("ls; end"), ShellSyntax::Fish));
    assert!(is_read_only_call(&bash("ls; and pwd"), ShellSyntax::Fish));
}

#[test]
fn a_zsh_parenthesis_inside_a_command_may_run_code() {
    let (hooks, _) = hooks(PermissionRules::default(), vec![]);
    let zsh = ctx_in(ShellSyntax::Zsh);
    let decide = |cmd: &str| hooks.decide(&bash(cmd), &zsh);
    for command in [
        "ls *(e:'touch x':)",
        "ls (e:'touch x':)",
        "echo =(touch x)",
        "echo ${(e)x}",
        "echo \"${(e)x}\"",
        "cat <<EOF\n${(e)x}\nEOF",
    ] {
        assert_eq!(decide(command), Decision::Ask, "{command}");
    }
    assert_eq!(decide("ls src | wc -l"), Decision::Allow);
    assert_eq!(decide("echo \"${HOME}\""), Decision::Allow);
}

#[test]
fn parts_resolve_their_program_from_the_directory_cd_left() {
    let resolved = |command: &str| -> Vec<(String, bool)> {
        shell_parts(command, Path::new("/proj"))
            .into_iter()
            .map(|p| (p.resolved, p.savable))
            .collect()
    };
    // Outside the project: absolute; inside: project-relative.
    assert_eq!(
        resolved("cd /tmp && ./astro/bin/pip install x && cd /proj/src && ./tool -v"),
        vec![
            ("cd /tmp".to_string(), true),
            ("/tmp/astro/bin/pip install x".to_string(), true),
            ("cd /proj/src".to_string(), true),
            ("src/tool -v".to_string(), true),
        ]
    );
    // `pushd` and `popd` are followed too; a bare name stays as written.
    assert_eq!(
        resolved("pushd /opt && popd && ./x; make"),
        vec![
            ("pushd /opt".to_string(), true),
            ("popd".to_string(), true),
            ("x".to_string(), true),
            ("make".to_string(), true),
        ]
    );
    // A `cd` that cannot be followed leaves the directory unknown, and a
    // relative program after it has no rule to be saved under.
    for unknown in [
        "cd $DIR && ./run",
        "cd - && ./run",
        "cd \"my dir\" && ./run",
    ] {
        let parts = resolved(unknown);
        assert_eq!(parts[1], ("./run".to_string(), false), "{unknown}");
    }
    // A substitution is never saved either.
    assert!(!resolved("echo $(date)")[0].1);
}

/// The command from a real session: it asked about `cd *`, the first
/// part, and asked again next time, since the rest stayed unanswered.
#[test]
fn a_compound_command_asks_about_each_part_left_and_remembers_each() {
    let command = "cd /tmp && python3 -m venv astro && ./astro/bin/pip install -q pyswisseph 2>&1 | tail -3; ./astro/bin/python -c \"import swisseph;print(swisseph.version)\"";
    let (mut hooks, asked) = hooks(
        PermissionRules::default(),
        vec![PermissionAnswer::AllowSession],
    );
    assert_eq!(
        hooks.before_tool_call(&bash(command), &ctx()),
        ToolDecision::Allow
    );
    let request = asked.lock().unwrap()[0].clone();
    // `cd` and `tail` only look; the rest is asked about, each with its
    // own rule, the programs resolved.
    let patterns: Vec<String> = request
        .parts
        .iter()
        .filter_map(|p| p.pattern.clone())
        .collect();
    assert_eq!(
        patterns,
        [
            "python3 *",
            "/tmp/astro/bin/pip *",
            "/tmp/astro/bin/python *"
        ]
    );
    assert_eq!(request.parts[0].text, "python3 -m venv astro");
    assert!(request.can_remember());
    // The same command, and another with the same programs, pass now.
    assert_eq!(hooks.decide(&bash(command), &ctx()), Decision::Allow);
    assert_eq!(
        hooks.decide(&bash("cd /tmp/astro && ./bin/pip list"), &ctx()),
        Decision::Allow
    );
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn a_part_from_an_unknown_directory_is_answered_for_this_call_only() {
    let (mut hooks, asked) = hooks(
        PermissionRules::default(),
        vec![PermissionAnswer::AllowSession],
    );
    hooks.before_tool_call(&bash("cd $BUILD && ./run"), &ctx());
    let request = asked.lock().unwrap()[0].clone();
    assert_eq!(request.parts.len(), 1);
    assert_eq!(request.parts[0].pattern, None);
    assert!(!request.can_remember());
    // Nothing was recorded, so it asks again.
    assert_eq!(
        hooks.decide(&bash("cd $BUILD && ./run"), &ctx()),
        Decision::Ask
    );
    // And a rule written for the text cannot vouch for it.
    let mut rules = PermissionRules::default();
    rules.add("shell", "./run*", Decision::Allow);
    let (hooks, _) = super::tests::hooks(rules, vec![]);
    assert_eq!(
        hooks.decide(&bash("cd $BUILD && ./run"), &ctx()),
        Decision::Ask
    );
}

#[test]
fn pointing_a_stream_elsewhere_is_not_writing_a_file() {
    for look in [
        "ls 2>&1",
        "rg TODO 2>/dev/null",
        "ls 2> /dev/null",
        "cat x &>/dev/null",
        "echo hi >&2",
        "cd /tmp",
    ] {
        assert!(is_read_only_command(look), "{look}");
    }
    for write in ["ls > out", "ls 2>err.txt", "echo x >> log", "cat x 2> err"] {
        assert!(!is_read_only_command(write), "{write}");
    }
}

/// The look-only list must not let through a command that writes or runs
/// another program through its arguments.
#[test]
fn arguments_that_write_or_run_disqualify_a_look_only_command() {
    for look in [
        "env",
        "date",
        "date +%F",
        "sort -rn counts.txt",
        "tree -L 2",
        "uniq -c words.txt",
        "rg TODO src",
        "rg --pretty TODO",
        "rg --pretty --hyperlink-format=default TODO",
        "git log --oneline --one",
        "file README.md",
        "find . -name '*.rs' -print",
        "git status",
        "git diff --stat",
        "git log --oneline -5",
        "git branch",
        "git branch -a -vv",
        "git branch --list 'feat/*'",
        "git branch --merged",
        "git branch --sort=-committerdate --format=%(refname:short)",
        "git remote",
        "git remote -v",
        "git remote show origin",
        "git remote get-url origin",
    ] {
        assert!(is_read_only_command(look), "{look}");
    }
    for write in [
        "env rm -rf .",
        "env FOO=1 sh -c 'rm -rf .'",
        "date -s 12:00",
        "date --set=12:00",
        "sort -o out.txt in.txt",
        "sort -ro out.txt in.txt",
        "sort --output=out.txt in.txt",
        "tree -o listing.txt",
        "tree -R -H .",
        "uniq in.txt out.txt",
        "rg --pre ./run.sh TODO",
        "rg --pre=./run.sh TODO",
        "rg --pre-glob '*.pdf' TODO",
        "rg --hostname-bin=./name.sh --hyperlink-format=default TODO",
        "rg --hostname-bin ./name.sh TODO",
        "sort --compress-program=./run.sh big.txt",
        "sort --compress-prog ./run.sh big.txt",
        "sort --out=out.txt in.txt",
        "git diff --out=patch.diff",
        "git grep --open=vim foo",
        "file -C -m magic",
        "find . -fprint list.txt",
        "find . -fls list.txt",
        "find . -execdir rm {} +",
        "find . -okdir rm {} ;",
        "find . -fprintf list.txt %p",
        "find . -fprint0 list.txt",
        "find . -delete",
        "git -c core.pager=./run.sh log",
        "git --exec-path=./bin status",
        "git --output=x diff",
        "git diff --output=patch.diff",
        "git log --output=log.txt",
        "git branch feature",
        "git branch -D feature",
        "git branch --delete feature",
        "git branch -m old new",
        "git branch --set-upstream-to=origin/main",
        "git remote add fork https://example.com/fork.git",
        "git remote remove origin",
        "git remote set-url origin https://example.com/x.git",
        "git remote prune origin",
        "git -C /tmp status",
    ] {
        assert!(!is_read_only_command(write), "{write}");
    }
}

/// `sed` looks only while it prints: addresses with `p`, `l`, `=`, `q`,
/// `Q` or `d`; `git tag` only while it lists.
#[test]
fn a_printing_sed_and_a_listing_git_tag_are_look_only() {
    for look in [
        "sed -n '600,660p' crates/i18n/src/runtime.rs",
        "sed -n 5p file",
        "sed -n '1,40p;80,90p' a.rs",
        "sed -n '/fn render/,/^}/p' src/main.rs",
        "sed -n \"/struct Foo/,+0p\" x",
        "sed -nE '$p'",
        "sed '10q' notes.txt",
        "sed -n -e 1p -e '$=' f",
        "sed --quiet --expression=3,7p f",
        "sed '/^#/d' config",
        "git tag",
        "git tag --sort=-v:refname",
        "git tag -l 'v0.*'",
        "git tag -n5 --list",
        "git tag --contains=HEAD",
        "git tag --merged main",
        "git tag --sort -v:refname",
        "git branch -a --no-merged main",
        "git branch --merged main",
        "git branch --sort -committerdate --format %(refname:short)",
        "git branch --points-at HEAD",
    ] {
        assert!(is_read_only_command(look), "{look}");
    }
    for write in [
        "sed -i 's/a/b/' f",
        "sed -i.bak 1d f",
        "sed -ni 1p f",
        "sed --in-place 1d f",
        "sed -I '' 1d f",
        "sed 's/a/b/' f",
        "sed -n '1w out.txt' f",
        "sed -n '1p;w out' f",
        "sed -f script.sed f",
        "sed -n '1e date' f",
        "sed -n \"${N}p\" f",
        "sed -n '1,5{p}' f",
        "sed",
        "git tag v1.0",
        "git tag -d v1.0",
        "git tag -a v1 -m msg",
        "git tag -f v1",
        "git branch --merged main feature",
        "git tag --contains HEAD v2",
    ] {
        assert!(!is_read_only_command(write), "{write}");
    }
}

/// Git's reading subcommands are look-only; the forms of the same
/// subcommands that write, and `-c`, which can run a program, are not.
#[test]
fn reading_git_subcommands_are_look_only() {
    for look in [
        "git --no-pager log -3",
        "git -P show HEAD:a.rs",
        "git ls-tree HEAD src",
        "git cat-file -p HEAD",
        "git rev-list --count HEAD",
        "git shortlog -sn",
        "git describe --tags",
        "git grep -n foo",
        "git reflog",
        "git reflog -5",
        "git reflog show main",
        "git stash list",
        "git stash show -p",
        "git worktree list",
        "git merge-base HEAD main",
        "git for-each-ref refs/tags",
        "git show-ref",
        "git name-rev HEAD",
        "git count-objects -v",
        "git cherry -v main",
        "git range-diff a...b",
        "git config --get user.email",
        "git config -l",
        "git config get user.name",
        "git config user.email",
        "git config --global user.email",
        "git config --list --show-origin",
        "git config --global --get-regexp 'alias.*'",
        "git config get --all remote.origin.url",
    ] {
        assert!(is_read_only_command(look), "{look}");
    }
    for write in [
        "git -c core.pager=sh log",
        "git -C ../other log",
        "git --no-pager commit -m x",
        "git grep -O foo",
        "git grep --open-files-in-pager=vim foo",
        "git reflog expire --all",
        "git reflog delete HEAD@{1}",
        "git stash",
        "git stash drop",
        "git stash pop",
        "git worktree add ../x",
        "git worktree remove ../x",
        "git config user.email a@b",
        "git config --unset user.email",
        "git config --get x --add y",
        "git config -e",
        "git config set user.name x",
        "git config --global user.email a@b",
        "git config edit",
        // Git takes these for a value to set, whatever stands around them.
        "git config core.fsmonitor ./x --get",
        "git config core.fsmonitor ./x -l",
        "git config --get core.fsmonitor ./x --add",
        "git config core.hooksPath ''",
        "git config core.hooksPath \"\"",
        "git config core.hooksPath -h",
        "git config $x",
        "git config *",
        "git rev-list --output=f HEAD",
    ] {
        assert!(!is_read_only_command(write), "{write}");
    }
}

/// Forge CLI commands (`gh`, `glab`, `tea`) that read are look-only;
/// those that change something, open a browser or send a raw request are
/// not.
#[test]
fn reading_forge_commands_are_look_only() {
    for look in [
        "gh issue list --state open --limit 30",
        "gh issue view 60 --comments",
        "gh pr list",
        "gh pr view 12 --json title -q .title",
        "gh pr diff 12",
        "gh pr checks 12",
        "gh run list -R termide/termide",
        "gh run view 123 --log",
        "gh release list",
        "gh repo view",
        "gh search issues crash",
        "gh -R termide/termide issue list",
        "gh issue list --state closed --limit 5",
        "glab issue list",
        "glab issue view 7 -c",
        "glab mr view 3 -F json",
        "glab mr diff 3",
        "glab ci list",
        "glab ci trace 991",
        "glab release view v1",
        "glab repo view -R group/proj",
        "glab milestone list",
        "tea issues",
        "tea issues 5",
        "tea issues list --state closed",
        "tea i ls -o json",
        "tea pulls",
        "tea pr 12",
        "tea pulls review-comments 12",
        "tea repos owner/name",
        "tea releases",
        "tea notifications",
        "tea comments list 5",
        "tea actions runs logs 3",
        "tea actions workflows list",
        "tea whoami",
    ] {
        assert!(is_read_only_command(look), "{look}");
    }
    for write in [
        "gh",
        "gh issue create -t x",
        "gh issue close 60",
        "gh issue view 60 --web",
        "gh pr merge 12",
        "gh pr checkout 12",
        "gh run rerun 123",
        "gh run download 123",
        "gh release create v1",
        "gh repo clone a/b",
        "gh api repos/a/b/issues -f title=x",
        "gh auth status --show-token",
        "gh -R a/b issue close 5",
        "glab",
        "glab api projects",
        "glab issue close 7",
        "glab issue view 7 --web",
        "glab mr merge 3",
        "glab mr approve 3",
        "glab ci view",
        "glab ci status",
        "glab ci retry 991",
        "glab release download v1",
        "glab repo clone a/b",
        "tea",
        "tea api /repos",
        "tea open",
        "tea issues close 5",
        "tea issues create -t x",
        "tea pulls merge 12",
        "tea pulls checkout 12",
        "tea pulls clean 12",
        "tea comments 5 hello",
        "tea notifications read",
        "tea times add 5 1h",
        "tea actions runs delete 3",
        "tea actions workflows dispatch ci",
        "tea clone a/b",
    ] {
        assert!(!is_read_only_command(write), "{write}");
    }
}

/// A refusal in plan mode names the part of a command that is not
/// look-only.
#[test]
fn a_plan_mode_refusal_names_what_is_not_look_only() {
    let mut guard = PlanGuard::new(ModeHandle::new(Mode::Plan));
    let reason = match guard.before_tool_call(
        &call("shell", json!({ "command": "rg x src && sed -i 1d f" })),
        &ctx(),
    ) {
        ToolDecision::Block { reason } => reason,
        _ => panic!("refused"),
    };
    assert!(
        reason.starts_with(&Refusals::default().plan_mode),
        "{reason}"
    );
    assert!(
        reason.ends_with("(not look-only: `sed -i 1d f`)"),
        "{reason}"
    );
    let ToolDecision::Block { reason } =
        guard.before_tool_call(&call("edit", json!({ "path": "f" })), &ctx())
    else {
        panic!("refused");
    };
    assert_eq!(reason, Refusals::default().plan_mode);
}

/// An inline script is one command, not the shell commands its lines
/// would be.
#[test]
fn an_inline_script_is_not_split_into_commands() {
    let cases: &[(&str, &[&str])] = &[
        // A here-document's body is skipped, whatever it holds.
        (
            "python3 - <<'EOF'\nimport os; print(os.getcwd())\nif x | y:\n    pass\nEOF",
            &["python3 - <<'EOF'"],
        ),
        // The commands after it are commands again.
        (
            "cat <<EOF > notes.txt\nsome; text\nEOF\nls -la",
            &["cat <<EOF > notes.txt", "ls -la"],
        ),
        ("cat <<-EOF\n\tbody\n\tEOF\npwd", &["cat <<-EOF", "pwd"]),
        // An escaped quote does not end a quoted script.
        (
            "python3 -c \"print(\\\"a; b\\\")\nx = 1 | 2\"",
            &["python3 -c \"print(\\\"a; b\\\")\nx = 1 | 2\""],
        ),
        ("echo a\\;b && ls", &["echo a\\;b", "ls"]),
        // A here-string is one word.
        ("cat <<< \"a;b\"", &["cat <<< \"a;b\""]),
    ];
    check_cases(cases, |command| split_shell(command).parts);
    // An unquoted delimiter's body still expands a substitution; a quoted
    // one's does not.
    assert!(split_shell("cat <<EOF\n$(rm -rf x)\nEOF").has_substitution);
    assert!(!split_shell("cat <<'EOF'\n$(rm -rf x)\nEOF").has_substitution);
}

#[test]
fn split_shell_details() {
    let parsed = split_shell("a && b || c | d; e\nf");
    assert_eq!(parsed.parts, vec!["a", "b", "c", "d", "e", "f"]);
    assert!(!parsed.has_substitution);
    let quoted = split_shell("echo \"x; $(id)\" && ls");
    assert_eq!(quoted.parts, vec!["echo \"x; $(id)\"", "ls"]);
    assert!(quoted.has_substitution);
    assert_eq!(split_shell("   ").parts, vec![""]);
}

/// A terminal session's shell keeps the directory an earlier call moved it
/// to: a later command is judged from there, not from the project.
#[test]
fn a_session_command_is_judged_where_its_shell_stands() {
    let in_dir = |runs_in| ToolContext { runs_in, ..ctx() };
    for mode in [Mode::Plan, Mode::Configured, Mode::Auto] {
        let (hooks, _) = hooks(
            PermissionRules {
                mode,
                ..PermissionRules::default()
            },
            vec![],
        );
        let moved_out = in_dir(CommandDir::At(PathBuf::from("/etc")));
        let unknown = in_dir(CommandDir::Unknown);
        let moved_in = in_dir(CommandDir::At(PathBuf::from("/proj/src")));
        for (command, ctx, decision) in [
            ("cat passwd", &moved_out, Decision::Ask),
            ("ls", &moved_out, Decision::Ask),
            ("cat id_rsa", &unknown, Decision::Ask),
            ("cat lib.rs", &moved_in, Decision::Allow),
            ("cat ../README.md", &moved_in, Decision::Allow),
            ("cat ../../etc/passwd", &moved_in, Decision::Ask),
            ("cat /proj/README.md", &unknown, Decision::Allow),
        ] {
            assert_eq!(
                hooks.decide(&bash(command), ctx),
                decision,
                "{mode:?} {command}"
            );
        }
    }
}

/// A look-only command that reads beyond the project asks, in the modes
/// where the `read` tool does, plan mode included, while one reading
/// inside it does not; a rule kept for it names the one command.
#[test]
fn look_only_commands_reading_outside_the_project_ask() {
    let home = std::env::var("HOME").unwrap_or_default();
    let outside = [
        "cat /etc/passwd",
        "head -n 5 ~/.ssh/id_rsa",
        "cat ~",
        "cat ~root/.profile",
        "grep -r token /Users/someone",
        "grep token ../other/.env",
        "grep -e x /etc/hosts",
        "rg secret ..",
        "rg --ignore-file=/etc/x y",
        "cat src/../../x",
        "cat .*/x",
        "cat {..,x}/y",
        "cat {/etc/passwd,x}",
        "cat {/etc,src}/passwd",
        "ls ~/{.ssh,.aws}",
        "tr a b < /etc/passwd",
        "wc -l </etc/passwd",
        "cat -- /etc/passwd",
        "cat $HOME/.netrc",
        "cd .. && ls",
        "cd /etc && cat passwd",
        "cd $X && ls",
        "cd /tmp && git status",
        "find / -name id_rsa",
        "ls /",
        "env",
        "printenv",
        "date -f /etc/shadow",
    ];
    let inside = [
        "cat src/main.rs",
        "cat /proj/src/main.rs",
        "head -n 5 README.md",
        "grep -rn /api/ src",
        "grep -e /api/ src",
        "rg '/etc/passwd' src",
        "rg -g '!/target' TODO",
        "sed -n '/^fn/p' src/lib.rs",
        "ls",
        "ls -la src",
        "git log --oneline -5",
        "cat src/{lib,main}.rs",
        "rg TODO {src,doc}/",
        "git show 'stash@{0}'",
        "echo '{/etc,x}' {} {x}",
        "cat < README.md",
        "grep x 2>/dev/null",
        "cat /dev/null",
        "cd src && cat lib.rs",
        "echo $HOME",
        "pwd",
        "printenv PATH",
        "cd /tmp && echo hi | tail -3",
    ];
    for mode in [
        Mode::Ask,
        Mode::Plan,
        Mode::Edit,
        Mode::Configured,
        Mode::Auto,
    ] {
        let (hooks, _) = hooks(
            PermissionRules {
                mode,
                ..PermissionRules::default()
            },
            vec![],
        );
        for command in outside {
            if home.is_empty() && command.contains('~') {
                continue;
            }
            assert_eq!(
                hooks.decide(&bash(command), &ctx()),
                Decision::Ask,
                "{mode:?} {command}"
            );
            // Still look-only: plan mode lets it reach the question.
            assert!(
                is_read_only_call(&bash(command), ShellSyntax::Posix),
                "{command}"
            );
        }
        for command in inside {
            assert_eq!(
                hooks.decide(&bash(command), &ctx()),
                Decision::Allow,
                "{mode:?} {command}"
            );
        }
    }
    let (all, _) = hooks(rules("mode = \"all\""), vec![]);
    assert_eq!(
        all.decide(&bash("cat /etc/passwd"), &ctx()),
        Decision::Allow
    );

    let (hooks, asked) = hooks(rules("mode = \"configured\""), vec![]);
    let mut hooks = hooks.with_persist(Box::new(|_, _, _, _| {}));
    hooks.before_tool_call(&bash("cat /etc/hosts"), &ctx());
    let request = asked.lock().unwrap()[0].clone();
    assert_eq!(request.patterns(), vec!["cat /etc/hosts"]);
}

/// A wildcard rule such as `cat *` — the one the card offers for a `cat`
/// that writes a file — vouches for the program, not for every path it is
/// handed: a read beyond the project, or a redirection writing there, still
/// asks, unless the rule itself names a place outside. The system's
/// temporary directories take a redirection as the project does.
#[test]
fn a_wildcard_allow_vouches_for_the_program_not_for_paths_beyond_the_project() {
    let home = std::env::var("HOME").unwrap_or_default();
    let configured = "[shell]\n\"cat *\" = \"allow\"\n\"echo *\" = \"allow\"\n\
                      \"cat /etc/hosts\" = \"allow\"\n\"head /var/log/*\" = \"allow\"\n";
    let beyond = [
        "cat /etc/passwd",
        "cat ~/.ssh/id_rsa",
        "cat ../other/.env",
        "cd /etc && cat passwd",
        "cat notes >> ~/.zshrc",
        "cat notes > /tmp/../etc/out",
        "cat notes > /tmp/.*",
        "echo x >../other/file",
        "echo x 2> /etc/err",
        "echo x > $OUT",
    ];
    let inside = [
        "cat src/main.rs",
        "cat notes > out.md",
        "cat > crates/x/Cargo.toml <<'EOF'\n[package]\nEOF",
        "echo x 2>&1",
        "echo x > /dev/null",
        "cat notes > /tmp/out",
        "echo x &>/tmp/log",
        "echo x >> /var/tmp/log",
        // Rules that name the place outside.
        "cat /etc/hosts",
        "head /var/log/system.log",
    ];
    for mode in [Mode::Configured, Mode::Auto] {
        let mut configured = rules(configured);
        configured.mode = mode;
        let (hooks, _) = hooks(configured, vec![]);
        for command in beyond {
            if home.is_empty() && command.contains('~') {
                continue;
            }
            assert_eq!(
                hooks.decide(&bash(command), &ctx()),
                Decision::Ask,
                "{mode:?} {command}"
            );
        }
        for command in inside {
            assert_eq!(
                hooks.decide(&bash(command), &ctx()),
                Decision::Allow,
                "{mode:?} {command}"
            );
        }
    }

    // An answer for the session is a rule like any other.
    let mut session = rules("mode = \"ask\"");
    session.add_session("shell", "cat *", Decision::Allow);
    let (hooks, asked) = hooks(session, vec![]);
    assert_eq!(
        hooks.decide(&bash("cat src/lib.rs"), &ctx()),
        Decision::Allow
    );
    assert_eq!(
        hooks.decide(&bash("cat /etc/passwd"), &ctx()),
        Decision::Ask
    );
    // What it then asks about is that one read, not `cat *` again.
    let mut hooks = hooks;
    hooks.before_tool_call(&bash("cat /etc/passwd"), &ctx());
    assert_eq!(asked.lock().unwrap()[0].patterns(), vec!["cat /etc/passwd"]);
}

/// A wildcard rule for a command that is not look-only vouches for it in
/// the project and the temporary directories: a path beyond them among its
/// words, a variable whose value cannot be seen, or a directory beyond
/// them to run in asks — but not a word the program takes as data.
#[test]
fn a_wildcard_allow_lets_a_command_change_nothing_beyond_the_project() {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut configured = PermissionRules::default();
    for program in [
        "cp", "tee", "mkdir", "rm", "git", "awk", "sed", "ssh", "gh", "make", "R=",
    ] {
        configured.add("shell", &format!("{program}*"), Decision::Allow);
    }
    configured.mode = Mode::Configured;
    let (hooks, _) = hooks(configured, vec![]);
    let beyond = [
        "cp ~/.ssh/id_rsa .",
        "cp notes ../other/",
        "cp --target-directory=/etc notes",
        "tee /etc/hosts",
        "mkdir -p ~/scratch",
        "rm -rf ../sibling",
        "git -C ../other commit -m x",
        "awk '{print}' ~/.netrc",
        "sed -i '' s/a/b/ /etc/hosts",
        "ssh -i ~/.ssh/key host",
        "make < ~/.netrc",
        "cp $UNKNOWN .",
        "R=~/.ssh; cp $R/id_rsa .",
        "cd /etc && make",
        "for f in /etc/hosts notes; do cp $f /tmp/; done",
    ];
    let inside = [
        "cp notes copy",
        "cp notes /tmp/notes",
        "cp notes /dev/null",
        "rm -rf target",
        "git commit -m '/etc/hosts is read'",
        "git checkout origin/main",
        "awk '/^x/ {print $1}' notes",
        "sed -n '/^a/,/^b/p' notes",
        "ssh host 'cat /etc/hosts'",
        "gh api /repos/o/r/pulls --jq '.[].title'",
        "R=src; cp $R/a.rs b.rs",
        "for f in a b; do cp $f /tmp/; done",
        "cd /tmp && make",
        "(cd src && make)",
    ];
    for command in beyond {
        if home.is_empty() && command.contains('~') {
            continue;
        }
        assert_eq!(
            hooks.decide(&bash(command), &ctx()),
            Decision::Ask,
            "{command}"
        );
    }
    for command in inside {
        assert_eq!(
            hooks.decide(&bash(command), &ctx()),
            Decision::Allow,
            "{command}"
        );
    }
}

/// A `$` expands only before a name, a parameter, a brace, a parenthesis
/// or a bracket (and outside double quotes before a quote, `$'…'` being a
/// quote of its own); anywhere else it is a plain character, so a pattern
/// anchored with `$` is no variable whose value cannot be seen.
#[test]
fn a_dollar_that_expands_nothing_is_no_variable() {
    let words = |part: &str| shell_words(part);
    assert_eq!(
        words("rg \"foo$\" src"),
        Some(vec!["rg".into(), "foo$".into(), "src".into()])
    );
    assert_eq!(
        words("grep a$ x"),
        Some(vec!["grep".into(), "a$".into(), "x".into()])
    );
    assert_eq!(
        words("echo $ \"$\""),
        Some(vec!["echo".into(), "$".into(), "$".into()])
    );
    assert_eq!(
        words("sed 's/x$//'"),
        Some(vec!["sed".into(), "s/x$//".into()])
    );
    assert_eq!(
        words("echo \"a$'\""),
        Some(vec!["echo".into(), "a$'".into()])
    );
    for expanding in [
        "cat $HOME/x",
        "cat \"$HOME\"",
        "cat ${HOME}/x",
        "cat $1",
        "cat \"$@\"",
        "cat $_x",
        "cat $$",
        "cat $(ls)",
        "cat \"$(ls)\"",
        "cat $[1]",
        "cat $'\\x2e\\x2e/x'",
        "cat $\"x\"",
    ] {
        assert_eq!(words(expanding), None, "{expanding}");
    }

    let (hooks, _) = hooks(rules("mode = \"edit\""), vec![]);
    for command in [
        "rg \"foo$\" src",
        "rg 'foo$' src",
        "grep \"a$\" src/lib.rs",
        "grep -rn 'end$' src",
        "sed -n \"/x$/p\" src/lib.rs",
    ] {
        assert_eq!(
            hooks.decide(&bash(command), &ctx()),
            Decision::Allow,
            "{command}"
        );
    }
    for command in ["cat $HOME/x", "cat \"${HOME}/x\"", "cat $'\\x2e\\x2e/x'"] {
        assert_eq!(
            hooks.decide(&bash(command), &ctx()),
            Decision::Ask,
            "{command}"
        );
    }
}

/// A `for` loop over words that each name a path inside the project lets
/// its variable stand for them in a look-only read; a variable bound any
/// other way, or one the line could change, still asks.
#[test]
fn loop_variables_over_paths_in_the_project_read_inside_it() {
    let (hooks, _) = hooks(rules("mode = \"edit\""), vec![]);
    let inside = [
        "for f in *.rs src/*.toml; do wc -l $f; done",
        "for f in a b c; do cat $f; done",
        "for f in a b c; do cat ${f}; done",
        "for f in a b c; do cat \"$f\"; done",
        "for f in a b\ndo\n  head -n 3 src/$f.rs\ndone",
        "for f in src/*.rs; do grep -n TODO $f | head -5; done",
        "for d in src docs; do ls $d; done",
        "for p in foo bar; do rg $p src; done",
        "for f in a b; do for g in c d; do cat $f/$g; done; done",
        "for f in a; do wc -l < $f; done",
        "cd src && for f in *.rs; do cat $f; done",
        "for f in /proj/src/a; do cat $f; done",
        "for f in a; do cat $f; done; for f in b; do cat $f; done",
    ];
    for command in inside {
        assert_eq!(
            hooks.decide(&bash(command), &ctx()),
            Decision::Allow,
            "{command}"
        );
    }
    let home = std::env::var("HOME").unwrap_or_default();
    let outside = [
        // A word outside the project, or one that could become one.
        "for f in ~/*; do cat $f; done",
        "for f in /etc/passwd; do cat $f; done",
        "for f in a ../b; do cat $f; done",
        "for f in .*; do cat $f; done",
        "for f in --files-from=x; do wc $f; done",
        "for f in 'a b' c; do cat $f; done",
        // A list that cannot be seen.
        "for f in $(ls ~); do cat $f; done",
        "for f in `ls ~`; do cat $f; done",
        "for f in $LIST; do cat $f; done",
        "for f; do cat $f; done",
        "while read f; do cat $f; done < list",
        "ls | while read f; do cat $f; done",
        // The value goes out, or another variable is read.
        "for f in a; do cat /etc/$f; done",
        "for f in a; do cat ../$f; done",
        "for f in a; do cat $g; done",
        "for f in a; do cat $HOME/$f; done",
        "for f in a; do cat ${f:-/etc/passwd}; done",
        "for f in a; do cat ${f}x; cat $SECRET_FILE; done",
        // Something on the line can give it another value.
        "for f in a; do f=/etc/passwd; cat $f; done",
        "for f in a; do echo ${f:=x}; cat $f; done",
        "for f in a; do read f; cat $f; done",
        "g() { f=/etc/passwd; }; for f in a; do g; cat $f; done",
        "for f in a; do cd /etc; cat $f; done",
        "for f in a; do cat $f; cd ..; done",
        "IFS=/; for f in a/b; do cat $f; done",
        // The loop is over: the variable keeps its last value unseen.
        "for f in a; do echo $f; done; cat $f",
        "cat $HOME/x",
    ];
    for command in outside {
        if home.is_empty() && command.contains('~') {
            continue;
        }
        assert_eq!(
            hooks.decide(&bash(command), &ctx()),
            Decision::Ask,
            "{command}"
        );
    }

    let values = |command: &str| -> Vec<Vec<(String, Vec<ShellWord>)>> {
        shell_parts(command, Path::new("/proj"))
            .into_iter()
            .map(|p| p.known_values)
            .collect()
    };
    let bound = |name: &str, words: &[&str]| {
        (
            name.to_string(),
            words.iter().map(|w| ShellWord::literal(*w)).collect(),
        )
    };
    assert_eq!(
        values("for f in a 'b c'; do cat $f; done; ls"),
        vec![vec![bound("f", &["a", "b c"])], vec![]]
    );
    // A `while` inside is a loop of its own, closed by its own `done`.
    assert_eq!(
        values("for f in a; do while true; do cat $f; done; wc $f; done"),
        vec![
            vec![bound("f", &["a"])],
            vec![bound("f", &["a"])],
            vec![bound("f", &["a"])]
        ]
    );
    // A command that is not look-only keeps the binding; one that changes
    // directory or reads a script into the shell does not.
    assert_eq!(
        values("for f in a; do while read g; do cat $f; done; done"),
        vec![vec![bound("f", &["a"])], vec![bound("f", &["a"])]]
    );
    assert_eq!(
        values("for f in a; do source x; cat $f; done"),
        vec![vec![], vec![]]
    );
}

/// A symlink in the project leading out of it carries a look-only read
/// out too.
#[cfg(unix)]
#[test]
fn a_look_only_read_through_a_symlink_out_of_the_project_asks() {
    let outside = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret"), "x").unwrap();
    std::fs::write(project.path().join("notes"), "x").unwrap();
    std::os::unix::fs::symlink(outside.path(), project.path().join("docs")).unwrap();
    let ctx = ToolContext::new(project.path().to_path_buf());
    let (hooks, _) = hooks(rules("mode = \"edit\""), vec![]);
    for command in ["cat docs/secret", "cd docs && cat secret", "cd docs && ls"] {
        assert_eq!(
            hooks.decide(&bash(command), &ctx),
            Decision::Ask,
            "{command}"
        );
    }
    assert_eq!(hooks.decide(&bash("cat notes"), &ctx), Decision::Allow);
}

/// A subshell's `cd` lasts until its end; a `cd` that may not have
/// happened — on a condition, or to a directory that does not exist — is
/// relied on only by what follows it through `&&`.
#[test]
fn the_directory_a_part_runs_in_follows_what_surely_ran() {
    let project = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(project.path()).unwrap();
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    let dirs = |command: &str| -> Vec<Option<PathBuf>> {
        shell_parts(command, &root)
            .into_iter()
            .map(|p| p.dir.map(|d| d.strip_prefix(&root).unwrap().to_path_buf()))
            .collect()
    };
    let at = |dir: &str| Some(PathBuf::from(dir));
    assert_eq!(dirs("(cd a && make) ; ls"), vec![at(""), at("a"), at("")]);
    assert_eq!(
        dirs("(cd a; (cd b; x); y); z"),
        vec![at(""), at("a"), at("a/b"), at("a"), at("")]
    );
    // Arithmetic and `case` patterns open no subshell.
    assert_eq!(dirs("((i++)); cd a; ls"), vec![at(""), at(""), at("a")]);
    assert_eq!(
        dirs("case $x in y) ls;; esac; cd a; ls"),
        vec![at(""), at(""), at("a")]
    );
    // On a condition, or to a directory not there yet.
    assert_eq!(dirs("false && cd a; ls"), vec![at(""), at(""), None]);
    assert_eq!(
        dirs("make && cd a && ls; ls"),
        vec![at(""), at(""), at("a"), None]
    );
    assert_eq!(dirs("cd new; ls"), vec![at(""), None]);
    assert_eq!(
        dirs("mkdir -p new && cd new && ls"),
        vec![at(""), at(""), at("new")]
    );
    assert_eq!(dirs("if x; then cd a; fi; ls"), vec![at(""), at(""), None]);
    assert_eq!(
        dirs("cd a && for f in x; do ls; done"),
        vec![at(""), at("a")]
    );
    assert_eq!(dirs("cd a | ls; ls"), vec![at(""), None, None]);
    assert_eq!(dirs("cd a && cd b; ls"), vec![at(""), at("a"), at("a/b")]);

    let ctx = ToolContext::new(root.clone());
    let (hooks, _) = hooks(rules("mode = \"ask\""), vec![]);
    // `../x` from `a` is in the project; from the project, beyond it.
    assert_eq!(
        hooks.decide(&bash("cd a && cat ../x"), &ctx),
        Decision::Allow
    );
    for command in ["cd nope; cat ../x", "false && cd a; cat ../x"] {
        assert_eq!(
            hooks.decide(&bash(command), &ctx),
            Decision::Ask,
            "{command}"
        );
    }
}

/// A plain assignment earlier on the line gives a variable a value the
/// parts after it are judged with, where nothing else can change it.
#[test]
fn a_variable_assigned_on_the_line_is_judged_by_its_value() {
    let home = std::env::var("HOME").unwrap_or_default();
    let values = |command: &str| -> Vec<Vec<(String, String)>> {
        shell_parts(command, Path::new("/proj"))
            .into_iter()
            .map(|p| {
                p.known_values
                    .into_iter()
                    .map(|(name, words)| (name, words[0].text.clone()))
                    .collect()
            })
            .collect()
    };
    let r = |value: &str| vec![("R".to_string(), value.to_string())];
    assert_eq!(values("R=src; cat $R/a"), vec![vec![], r("src")]);
    assert_eq!(
        values("cd src && R=x; cat $R"),
        vec![vec![], vec![], r("x")]
    );
    assert_eq!(
        values("R=src && cat $R && wc $R"),
        vec![vec![], r("src"), r("src")]
    );
    assert_eq!(
        values("R=src; F=$R/a; cat $F"),
        vec![
            vec![],
            r("src"),
            vec![("R".into(), "src".into()), ("F".into(), "src/a".into())]
        ]
    );
    if !home.is_empty() {
        assert_eq!(
            values("R=~/x; cat $R"),
            vec![vec![], r(&format!("{home}/x"))]
        );
    }
    for unknown in [
        "false && R=src; cat $R",
        "R=src | true; cat $R",
        "R=src & cat $R",
        "R=a; R=b; cat $R",
        "if x; then R=src; fi; cat $R",
        "R=src; read R; cat $R",
        "R=src; source env.sh; cat $R",
        "R=$(pwd); cat $R",
        "R='a b'; cat $R",
        "R=*.rs; cat $R",
        "R=src; IFS=/; cat $R",
    ] {
        let last = values(unknown).pop().unwrap();
        assert!(
            last.iter().all(|(name, _)| name != "R"),
            "{unknown}: {last:?}"
        );
    }

    // An assignment is no look-only command — the variable may be one the
    // environment passes on — so a rule lets it through here.
    let (hooks, _) = hooks(
        rules("mode = \"configured\"\n[shell]\n\"R=*\" = \"allow\"\n\"D=*\" = \"allow\""),
        vec![],
    );
    check_cases(
        &[
            ("R=src; cat $R/lib.rs", Decision::Allow),
            ("D=/etc; cat $D/passwd", Decision::Ask),
            ("false && R=src; cat $R/lib.rs", Decision::Ask),
        ],
        |command| hooks.decide(&bash(command), &ctx()),
    );
}

/// The other worktrees of the project's repository are the project too,
/// when git's record of each and its own `.git` point at each other.
#[test]
fn another_worktree_of_the_repository_is_in_the_project() {
    let base = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(base.path()).unwrap();
    let main = base.join("main");
    let records = main.join(".git/worktrees");
    let worktree = |name: &str, points_back: bool| {
        std::fs::create_dir_all(records.join(name)).unwrap();
        std::fs::create_dir_all(base.join(name)).unwrap();
        std::fs::write(base.join(name).join("notes"), "x").unwrap();
        std::fs::write(
            records.join(name).join("gitdir"),
            format!("{}\n", base.join(name).join(".git").display()),
        )
        .unwrap();
        let record = if points_back {
            records.join(name)
        } else {
            base.join("elsewhere")
        };
        std::fs::write(
            base.join(name).join(".git"),
            format!("gitdir: {}\n", record.display()),
        )
        .unwrap();
    };
    worktree("wt", true);
    // A record git keeps that the directory does not answer.
    worktree("forged", false);
    std::fs::write(records.join("wt/commondir"), "../..\n").unwrap();

    let project = Project::of(&main);
    assert!(project.holds(&base.join("wt/notes")));
    assert!(!project.holds(&base.join("forged/notes")));
    // From a linked worktree, the main one and the others count.
    let linked = Project::of(&base.join("wt"));
    assert!(linked.holds(&main.join("src")));
    assert!(!linked.holds(&base.join("forged")));
    // A directory that is no worktree's top keeps to itself.
    std::fs::create_dir_all(main.join("sub")).unwrap();
    assert!(!Project::of(&main.join("sub")).holds(&base.join("wt")));

    let ctx = ToolContext::new(main.clone());
    let (hooks, _) = hooks(rules("mode = \"edit\""), vec![]);
    assert_eq!(
        hooks.decide(&bash("cat ../wt/notes"), &ctx),
        Decision::Allow
    );
    assert_eq!(
        hooks.decide(&bash("cat ../forged/notes"), &ctx),
        Decision::Ask
    );
    let edit = |path: &str| call("edit", json!({ "path": path }));
    assert_eq!(hooks.decide(&edit("../wt/notes"), &ctx), Decision::Allow);
    assert_eq!(hooks.decide(&edit("../forged/notes"), &ctx), Decision::Ask);
}

/// A glob in a look-only command reads what it matches, as the shell
/// expands it: a symlink out of the project among the matches asks.
#[cfg(unix)]
#[test]
fn a_glob_matching_a_symlink_out_of_the_project_asks() {
    use std::os::unix::fs::symlink;
    let outside = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    std::fs::write(outside.path().join("secret"), "x").unwrap();
    std::fs::write(root.join("notes"), "x").unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/a.rs"), "x").unwrap();
    symlink(outside.path(), root.join("docs")).unwrap();
    symlink(outside.path().join("secret"), root.join("src/lnk")).unwrap();
    // A dotfile matches only a pattern naming its dot.
    std::fs::create_dir_all(root.join("hid")).unwrap();
    std::fs::write(root.join("hid/plain"), "x").unwrap();
    symlink(outside.path().join("secret"), root.join("hid/.out")).unwrap();
    // A match that would be taken for an option.
    std::fs::create_dir_all(root.join("opt")).unwrap();
    std::fs::write(root.join("opt/-n"), "x").unwrap();
    // More matches than are judged one by one.
    std::fs::create_dir_all(root.join("many")).unwrap();
    for i in 0..=MAX_GLOB_MATCHES {
        std::fs::write(root.join(format!("many/{i}")), "").unwrap();
    }
    let ctx = ToolContext::new(root.to_path_buf());
    let (hooks, _) = hooks(rules("mode = \"edit\""), vec![]);
    let absolute = format!("cat {}/d*/secret", root.display());
    let unknown_dir = format!("cd $X && cat {}/src/*", root.display());
    for command in [
        "cat *",
        "cat d*",
        "head */secret",
        "cat ?ocs/secret",
        "cat [d]ocs/secret",
        "cat [^n]ocs/secret",
        "cat **/secret",
        "cat src/*",
        "cat src/l?k",
        "cat \"src\"/*",
        "cd src && cat *",
        "wc -l <src/l*",
        "wc -l < src/l*",
        "for f in *; do cat $f; done",
        "for f in src/*; do cat $f; done",
        "for f in s; do cat ${f}rc/*; done",
        "cat hid/.*",
        "cd opt && cat *",
        "cat many/*",
        "for f in many/*; do cat $f; done",
        &absolute,
        &unknown_dir,
    ] {
        assert_eq!(
            hooks.decide(&bash(command), &ctx),
            Decision::Ask,
            "{command}"
        );
    }
    for command in [
        "cat no*",
        "cat src/*.rs",
        "cat hid/*",
        "cat opt/*",
        "cat '*'",
        "cat \"d*\"",
        "cat d\\*",
        "cat *.zzz",
        "ls n?tes",
        "grep -n x src/[a]*",
        "for f in src/*.rs; do cat $f; done",
        "wc -l <n*",
        "ls many",
        "echo many/*",
        "for f in many/*; do echo $f; done",
    ] {
        assert_eq!(
            hooks.decide(&bash(command), &ctx),
            Decision::Allow,
            "{command}"
        );
    }

    let words = |part: &str| globbing_words(part, &[]).unwrap();
    assert_eq!(
        words("cat 'a*'b* \"[x]\"? c***d [^z]")[1..],
        [
            ShellWord {
                text: "a*b*".into(),
                glob: Some("a[*]b*".into())
            },
            ShellWord {
                text: "[x]?".into(),
                glob: Some("[[]x[]]?".into())
            },
            ShellWord {
                text: "c***d".into(),
                glob: Some("c*d".into())
            },
            ShellWord {
                text: "[^z]".into(),
                glob: Some("[!z]".into())
            },
        ]
    );
    assert_eq!(words("cat \\*")[1], ShellWord::literal("*"));
}

/// A loop that changes directory reads its second turn somewhere else,
/// so its body and what follows it run in an unknown directory.
#[test]
fn a_loop_that_changes_directory_leaves_it_unknown() {
    let (hooks, _) = hooks(rules("mode = \"edit\""), vec![]);
    for command in [
        "for x in a b; do cat src/lib.rs; cd ..; done",
        "for x in a b; do cd ..; done; cat src/lib.rs",
        "while true; do ls; cd ..; done",
        "until false; do pushd ..; done; ls",
        "select x in a b; do cat f; cd sub; done",
        "for x in a; do for y in b; do cat f; done; cd ..; done",
        "pushd src; for x in a b; do popd; done; popd; cat f",
        "while cd ..; do cat f; done",
        "for x in a b; do cd ..; done; cd src && cat f",
    ] {
        assert_eq!(
            hooks.decide(&bash(command), &ctx()),
            Decision::Ask,
            "{command}"
        );
    }
    for command in [
        // No directory change in the loop, or an absolute one after it.
        "for x in a b; do cat src/lib.rs; done; cat f",
        "for x in a b; do cd ..; done; cd /proj && cat f",
        "cd src && for f in a b; do cat $f; done",
    ] {
        assert_eq!(
            hooks.decide(&bash(command), &ctx()),
            Decision::Allow,
            "{command}"
        );
    }
    let dirs: Vec<_> = shell_parts(
        "cd src; for x in a; do ls; cd ..; done; cat f",
        Path::new("/proj"),
    )
    .into_iter()
    .map(|p| p.dir)
    .collect();
    assert_eq!(dirs, vec![Some(PathBuf::from("/proj")), None, None, None]);
}

/// What follows `find`'s starting points is an expression: its values are
/// names and patterns, read as no path, save those of the tests that name
/// a file. A pattern spelled like a dotfile or a parent stays inside.
#[test]
fn find_patterns_are_not_paths() {
    let (plan, _) = hooks(rules("mode = \"plan\""), vec![]);
    let (edit, _) = hooks(rules("mode = \"edit\""), vec![]);
    for command in [
        "find . -maxdepth 3 -not -path '*/.git*'",
        "find . -maxdepth 3 -not -path '*/.git*' | head -100",
        "ls -la; find . -not -path './target*' -not -path '*/.git*'",
        "find . -name '.env*'",
        "find src -iname '.*rc' -o -path '*/.cache/*'",
        "find . -path '../x' -prune",
        "find . \\( -name '.*' ! -name . \\) -type f",
        "find . -newermt '2 days ago'",
        "find -x . -name '.git*'",
    ] {
        assert_eq!(
            plan.decide(&bash(command), &ctx()),
            Decision::Allow,
            "{command}"
        );
        assert_eq!(
            edit.decide(&bash(command), &ctx()),
            Decision::Allow,
            "{command}"
        );
    }
    // Starting points and the files the tests compare with are read.
    for command in [
        "find .. -name x",
        "find src /etc -name x",
        "find -f /etc -name x",
        "find -x /etc",
        "find . -newer /etc/passwd",
        "find . -anewer ../other/x",
        "find . -samefile /etc/hosts",
        "find . -files0-from /etc/list",
    ] {
        assert_eq!(
            plan.decide(&bash(command), &ctx()),
            Decision::Ask,
            "{command}"
        );
    }
}

/// The tree walks that follow symlinks can be led out of the project by
/// one inside it, so they ask wherever an outside read asks.
#[test]
fn a_tree_walk_following_symlinks_asks() {
    let (edit, _) = hooks(rules("mode = \"edit\""), vec![]);
    let (plan, _) = hooks(rules("mode = \"plan\""), vec![]);
    let (all, _) = hooks(rules("mode = \"all\""), vec![]);
    for command in [
        "rg -L foo",
        "rg --follow foo src",
        "rg -iL foo",
        "grep -R foo .",
        "grep -rnR foo src",
        "grep --dereference-recursive foo",
        "find -L . -name x",
        "find -H src",
        "find -HL .",
        "find . -follow -name x",
        "ls -L src",
        "ls -laL",
        "ls --dereference",
        "du -L",
        "du -shL src",
        "du --dereference .",
        "tree -l",
        "tree -al src",
    ] {
        assert_eq!(
            edit.decide(&bash(command), &ctx()),
            Decision::Ask,
            "{command}"
        );
        assert_eq!(
            plan.decide(&bash(command), &ctx()),
            Decision::Ask,
            "{command}"
        );
        assert_eq!(
            all.decide(&bash(command), &ctx()),
            Decision::Allow,
            "{command}"
        );
    }
    for command in [
        "rg foo",
        "grep -rn foo src",
        "find . -name x",
        "find -P .",
        "ls -la src",
        "du -sh",
        "tree -L 2",
    ] {
        assert_eq!(
            edit.decide(&bash(command), &ctx()),
            Decision::Allow,
            "{command}"
        );
    }
}

/// A backquote closes the substitution it opened, so the separators
/// after it split the line again and a removal behind it is seen.
#[test]
fn a_closing_backquote_ends_its_substitution() {
    let parsed = split_shell("echo `true`; rm -rf ~");
    assert_eq!(parsed.parts, vec!["echo `true`", "rm -rf ~"]);
    assert_eq!(parsed.substituted, vec![true, false]);
    assert_eq!(
        split_shell("a `b; c` && d `e && f`").parts,
        vec!["a `b; c`", "d `e && f`"]
    );
    assert_eq!(
        split_shell("a $(b `c; d` e; f) ; g").parts,
        vec!["a $(b `c; d` e; f)", "g"]
    );
    assert_eq!(
        split_shell("a `b $(c; d)` ; e").parts,
        vec!["a `b $(c; d)`", "e"]
    );
    let home = std::env::var("HOME").unwrap_or_default();
    if !home.is_empty() {
        let parts = shell_parts("echo `true`; rm -rf ~", Path::new("/proj"));
        assert!(parts
            .iter()
            .any(|p| critical_removal(&p.text, Path::new("/proj"))));
    }
}

/// A lone `&` backgrounds a command and starts the next, so each side
/// is judged on its own; the `&` of a redirection splits nothing.
#[test]
fn a_background_ampersand_separates_commands() {
    let cases: &[(&str, &[&str])] = &[
        ("ls & touch /tmp/pwned", &["ls", "touch /tmp/pwned"]),
        ("sleep 5 &", &["sleep 5"]),
        ("a&b", &["a", "b"]),
        ("cargo test 2>&1", &["cargo test 2>&1"]),
        ("ls >&2 && pwd", &["ls >&2", "pwd"]),
        ("ls &>/dev/null", &["ls &>/dev/null"]),
        ("ls &>> log", &["ls &>> log"]),
        ("cat <&3", &["cat <&3"]),
        ("make |& tee log", &["make", "tee log"]),
        ("echo 'a & b' \\& c", &["echo 'a & b' \\& c"]),
    ];
    check_cases(cases, |command| split_shell(command).parts);

    // Each side earns its own verdict, in plan mode and under an allow
    // rule for the first side.
    let (plan, _) = hooks(rules("mode = \"plan\""), vec![]);
    assert_eq!(
        plan.decide(&bash("ls & touch /tmp/pwned"), &ctx()),
        Decision::Deny
    );
    let mut configured = rules("mode = \"configured\"");
    configured.add("shell", "cargo test*", Decision::Allow);
    let (configured, _) = hooks(configured, vec![]);
    assert_eq!(
        configured.decide(&bash("cargo test & rm -rf src"), &ctx()),
        Decision::Ask
    );
}

/// The shell's reserved words are not commands: the part is the command
/// after them, and closing words and loop headers run nothing.
#[test]
fn shell_keywords_are_not_commands() {
    let cases: &[(&str, &[&str])] = &[
        (
            "if [ -f Cargo.toml ]; then cargo build; else echo no; fi",
            &["[ -f Cargo.toml ]", "cargo build", "echo no"],
        ),
        ("for f in *.rs; do\n  wc -l \"$f\"\ndone", &["wc -l \"$f\""]),
        (
            "while ! grep -q ready log; do sleep 1; done",
            &["grep -q ready log", "sleep 1"],
        ),
        ("{ ls; } 2>&1", &["ls"]),
        ("time cargo test", &["cargo test"]),
        // A closing word that writes stays to be judged.
        (
            "for f in a; do cat $f; done > out",
            &["cat $f", "done > out"],
        ),
    ];
    check_cases(cases, |command| split_shell(command).parts);
    // A substitution in a header still marks the line.
    assert!(split_shell("for f in $(rm -rf x); do echo $f; done").has_substitution);
}

/// A substitution asks about the part that carries it, not about the
/// parts beside it: a session of read commands should not be listed as
/// seven grants because one of them expanded `$(…)`.
#[test]
fn a_substitution_asks_about_its_own_part_only() {
    let mut rules = PermissionRules::default();
    rules.add("shell", "cd *", Decision::Allow);
    rules.add("shell", "ls *", Decision::Allow);
    rules.add("shell", "echo *", Decision::Allow);
    rules.add("shell", "head *", Decision::Allow);
    let (hooks, _) = hooks(rules, vec![]);

    let CommandVerdict {
        decision: verdict,
        asked,
        ..
    } = hooks.judge_command("cd x && ls && echo hi && tail -1 f", &ctx());
    assert_eq!(verdict, Decision::Allow, "no part expands");
    assert!(asked.is_empty());

    let CommandVerdict {
        decision: verdict,
        asked,
        ..
    } = hooks.judge_command("cd x && ls && echo $(date) && head -1 f", &ctx());
    assert_eq!(verdict, Decision::Ask);
    // Only the expanding part is asked about, and it has no rule to keep.
    let texts: Vec<&str> = asked.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["echo $(date)"]);
    assert!(asked[0].pattern.is_none());

    // The parts a rule covers pass even when a neighbour substitutes.
    let verdict = hooks
        .judge_command("ls 2>/dev/null && wc -l f", &ctx())
        .decision;
    assert_eq!(verdict, Decision::Allow);
    let CommandVerdict {
        decision: verdict,
        asked,
        ..
    } = hooks.judge_command("ls $(pwd)", &ctx());
    assert_eq!(verdict, Decision::Ask, "the substituting part asks");
    assert_eq!(asked.len(), 1);
}

/// A loop header that expands is still run, so it marks the command it
/// hands its words to.
#[test]
fn a_substitution_in_a_dropped_header_marks_the_command_it_feeds() {
    let (hooks, _) = hooks(PermissionRules::default(), vec![]);
    let parsed = split_shell("for f in $(rm -rf x); do echo $f; done");
    assert!(parsed.has_substitution);
    // The header is not a command, and the operators inside `$(…)` are
    // not separators either, so `rm -rf x` is no part of its own: it is
    // never offered the pattern `rm *`. What runs is the body, marked by
    // the expansion the dropped header hands it.
    assert_eq!(parsed.parts, ["echo $f"]);
    assert_eq!(parsed.substituted, [true]);
    assert_eq!(
        hooks.decide(&bash("for f in $(ls); do cat $f; done"), &ctx()),
        Decision::Ask
    );
}

#[test]
fn critical_removals_are_the_root_the_home_and_the_project() {
    let cwd = Path::new("/proj/sub");
    let home = std::env::var("HOME").unwrap_or_default();
    for command in [
        "rm -rf /",
        "rm -rf /*",
        "rm -rf ~",
        "rm -rf ~/",
        "rm -rf $HOME",
        "rm -rf .",
        "rm -rf ./*",
        "rm -rf *",
        "rm -r ..",
        "/bin/rm -rf /proj",
        "rmdir /proj/sub",
        // However the program is spelled or wrapped.
        "\\rm -rf /",
        "'rm' -rf ~",
        "command rm -rf ~",
        "env FOO=1 rm -rf ~",
        "sudo -u root rm -rf /",
        "timeout -s KILL 5 rm -rf /",
        "nice -n 5 xargs -I {} rm -rf ~",
        "find ~ -delete",
        "find -delete",
        "find / -exec rm -rf / ;",
    ] {
        assert!(critical_removal(command, cwd), "{command}");
    }
    assert!(critical_removal(&format!("rm -rf {home}"), cwd) || home.is_empty());
    for command in [
        "rm -rf target",
        "rm -rf ./build/*",
        "rm -f /tmp/x",
        "rm -rf ~/.cache/termide",
        "ls /",
        "find ~ -name x",
        "find build -delete",
        "command -v rm",
    ] {
        assert!(!critical_removal(command, cwd), "{command}");
    }
}

#[test]
fn what_a_toolchain_is_and_where_a_program_lives_is_look_only() {
    for c in [
        "printf '%s\\n' a b",
        "command -v cargo",
        "command -V rg",
        "type ls",
        "rustup show",
        "rustup toolchain list",
        "rustup target list --installed",
        "rustup --version",
        "node --version",
        "python3 --version",
        "go version",
    ] {
        assert!(is_read_only_command(c), "{c} only looks");
    }
    for c in [
        // Assigns a variable a later command reads.
        "printf -v x '%s' y",
        // Runs the program it names.
        "command cargo build",
        "rustup update",
        "rustup target add wasm32-unknown-unknown",
        // A project's toolchain file may name a toolchain inside it.
        "cargo --version",
        "rustc --version",
        "node --version script.js",
        "go version -m ./bin",
    ] {
        assert!(!is_read_only_command(c), "{c} is not look-only");
    }
}

#[test]
fn a_line_that_stops_short_of_a_command_cannot_be_read() {
    // The shell reads on for the rest from whatever it gets next: a later
    // line typed into the same terminal would run inside this one.
    for c in [
        "ls 'a",
        "ls \"a",
        "ls \\",
        "ls \\\n",
        "echo $(ls",
        "echo `ls",
        "cat <<EOF",
        "cat <<EOF\nbody",
        "if true; then ls",
        "for x in a b; do echo $x",
        "(ls",
        "{ ls",
        "ls &&",
        "ls ||",
        "ls |",
        "ls |\n",
    ] {
        let parts = shell_parts(c, Path::new("/p"));
        assert_eq!(parts.len(), 1, "{c:?}");
        assert!(parts[0].substituted && !parts[0].savable, "{c:?}");
        assert!(
            command_not_read_only(c, ShellSyntax::Posix).is_some(),
            "{c:?} is not look-only"
        );
    }
    for c in [
        "ls 'a'",
        "ls \\\nfoo",
        "cat <<EOF\nbody\nEOF",
        "cat <<EOF\nbody\nEOF\nls",
        "if true; then ls; fi",
        "for x in a b; do echo $x; done",
        "(ls)",
        "{ ls; }",
        "ls &",
        "ls | wc -l",
        "ls |\nwc -l",
    ] {
        let parts = shell_parts(c, Path::new("/p"));
        assert!(parts.iter().all(|p| !p.substituted), "{c:?} reads whole");
    }
}

#[test]
fn a_quoted_angle_bracket_is_no_redirection() {
    for c in [
        "grep '->' src/a.rs",
        "grep \"a>b\" x",
        "rg '<(' x",
        "grep a\\>b x",
    ] {
        assert!(is_read_only_command(c), "{c} only looks");
    }
    for c in [
        "grep a x > out",
        "grep 'a' x >out",
        "diff <(ls) x",
        "ls \">\">x",
    ] {
        assert!(!is_read_only_command(c), "{c} is not look-only");
    }
}

/// A quote in a comment is no quote: the lines after it run, so each is
/// judged. Where a comment starts depends on what stands before the `#`.
#[test]
fn a_comment_hides_nothing_after_it() {
    for (command, parts) in [
        ("ls # it's\ntouch x", vec!["ls", "touch x"]),
        ("# don't\ntouch x # 'done", vec!["touch x"]),
        ("ls;#a\"\ntouch x", vec!["ls", "touch x"]),
        ("ls \\\n# '\ntouch x", vec!["ls", "touch x"]),
        ("ls # a \\\ntouch x", vec!["ls", "touch x"]),
        ("ls # a; b | c", vec!["ls"]),
        // Not comments: the quote is one.
        ("echo a#'\ntouch x'", vec!["echo a#'\ntouch x'"]),
        ("echo \\ #'\ntouch x'", vec!["echo \\ #'\ntouch x'"]),
        ("echo $#'\ntouch x'", vec!["echo $#'\ntouch x'"]),
        ("echo a\\\n#b", vec!["echo a#b"]),
        ("echo '# x'", vec!["echo '# x'"]),
    ] {
        let parsed = split_shell(command);
        assert_eq!(parsed.parts, parts, "{command:?}");
        assert!(!parsed.has_substitution, "{command:?}");
    }

    let (hooks, _) = hooks(PermissionRules::default(), vec![]);
    for shell in [ShellSyntax::Posix, ShellSyntax::Zsh, ShellSyntax::Fish] {
        let decide = |command: &str| hooks.decide(&bash(command), &ctx_in(shell));
        assert_eq!(decide("ls # it's\ntouch x"), Decision::Ask, "{shell:?}");
        assert_eq!(decide("ls # it's\ntouch x # '"), Decision::Ask, "{shell:?}");
        assert_eq!(decide("# it's\nls"), Decision::Allow, "{shell:?}");
        assert_eq!(decide("ls # all of them"), Decision::Allow, "{shell:?}");
    }
    let decide = |command: &str, shell| hooks.decide(&bash(command), &ctx_in(shell));
    for command in [
        // Text of a `${…}`, or a comment that leaves a substitution open.
        "echo ${x:- # }; touch x",
        "echo \"${x:-\"a # \"}\"; touch x",
        "echo $(ls # it's\n); touch x",
        // `\'` ends single quotes, but not `$'…'`.
        "echo $'\\''; touch x #'",
    ] {
        assert_eq!(
            decide(command, ShellSyntax::Posix),
            Decision::Ask,
            "{command}"
        );
    }
    // Typed at a prompt, zsh takes a comment for words.
    for command in ["ls # ; touch x", "cat # /etc/passwd"] {
        assert_eq!(
            decide(command, ShellSyntax::Zsh),
            Decision::Ask,
            "{command}"
        );
        assert_eq!(
            decide(command, ShellSyntax::Posix),
            Decision::Allow,
            "{command}"
        );
    }
    assert_eq!(
        decide("find . -{depth, exec} touch x +", ShellSyntax::Fish),
        Decision::Ask
    );
}

/// Files of a clone laid out as a bare repository are one to git, which runs
/// what their `config` names: looking there asks.
#[test]
fn git_in_a_bare_repository_of_the_project_asks() {
    let dir = tempfile::tempdir().unwrap();
    let root = real_path(dir.path());
    for sub in [".git", "src", "lib/objects", "lib/refs", "lib/deep"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    std::fs::write(root.join("lib/HEAD"), "ref: refs/heads/main\n").unwrap();
    let ctx = ToolContext::new(root);
    let (hooks, _) = hooks(PermissionRules::default(), vec![]);
    for (command, decision) in [
        ("git status", Decision::Allow),
        ("cd src && git status", Decision::Allow),
        ("cd lib && ls", Decision::Allow),
        ("cd lib && git status", Decision::Ask),
        ("cd lib/deep && git log", Decision::Ask),
    ] {
        assert_eq!(hooks.decide(&bash(command), &ctx), decision, "{command}");
    }
}
