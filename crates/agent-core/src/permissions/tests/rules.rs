//! Rule tables, modes and how a rule matches.

use super::*;

#[test]
fn toml_shape_round_trips() {
    let rules = rules(
        r#"
            mode = "edit"
            [shell]
            "git status*" = "allow"
            "git push*" = "ask"
            "rm -rf *" = "deny"
            [edit]
            "src/**" = "allow"
            ".env" = "deny"
            "#,
    );
    assert_eq!(rules.mode, Mode::Edit);
    assert_eq!(
        rules.evaluate("shell", "git push origin main"),
        Some(Decision::Ask)
    );
    assert_eq!(rules.evaluate("edit", "src/lib.rs"), Some(Decision::Allow));
    assert_eq!(rules.evaluate("edit", "README.md"), None);
    let text = toml::to_string(&rules).unwrap();
    assert_eq!(toml::from_str::<PermissionRules>(&text).unwrap(), rules);
    assert_eq!(PermissionRules::default().mode, Mode::Auto);
    // The earlier names still read.
    assert_eq!(rules_of_mode("accept-edits"), Mode::Edit);
    // `auto` is its own mode now, not a spelling of `all`.
    assert_eq!(rules_of_mode("auto"), Mode::Auto);
}

fn rules_of_mode(mode: &str) -> Mode {
    rules(&format!("mode = \"{mode}\"")).mode
}

#[test]
fn strictest_matching_rule_wins() {
    let mut rules = PermissionRules::default();
    rules.add("shell", "git *", Decision::Allow);
    rules.add("shell", "git push*", Decision::Ask);
    rules.add("shell", "*--force*", Decision::Deny);
    assert_eq!(rules.evaluate("shell", "git status"), Some(Decision::Allow));
    assert_eq!(
        rules.evaluate("shell", "git push origin"),
        Some(Decision::Ask)
    );
    assert_eq!(
        rules.evaluate("shell", "git push --force"),
        Some(Decision::Deny)
    );
}

#[test]
fn wildcard_semantics() {
    assert!(wildcard_match("src/**", "src/a/b.rs"));
    assert!(wildcard_match("**/.env*", ".env"));
    assert!(wildcard_match("**/.env*", "config/.env.local"));
    assert!(!wildcard_match("**/.env*", "environment.rs"));
    assert!(wildcard_match("cargo *", "cargo build --release"));
    assert!(!wildcard_match("cargo *", "cargo"));
    assert!(wildcard_match("cargo*", "cargo"));
    assert!(wildcard_match("?.rs", "a.rs"));
    assert!(wildcard_match("*", ""));
}

/// Every mode against every kind of call, with configured rules that
/// allow a command and an edit, and deny a secret: the table the
/// documentation gives.
#[test]
fn each_mode_decides_by_its_table() {
    use Decision::{Allow, Ask, Deny};
    let read_in = call("read", json!({ "path": "src/a.rs" }));
    let read_out = call("read", json!({ "path": "/etc/passwd" }));
    let web = call("fetch", json!({ "url": "https://docs.rs/x" }));
    let edit_in = call("edit", json!({ "path": "src/a.rs" }));
    let edit_out = call("write", json!({ "path": "/tmp/x" }));
    let secret = call("edit", json!({ "path": ".env" }));
    let look = bash("git status");
    let build = bash("cargo build");
    let other = bash("make install");
    let mcp = call("fs__search", json!({ "query": "x" }));
    let calls = [
        &read_in, &read_out, &web, &edit_in, &edit_out, &secret, &look, &build, &other, &mcp,
    ];
    let table = [
        (
            Mode::Ask,
            [Allow, Ask, Ask, Ask, Ask, Deny, Allow, Ask, Ask, Ask],
        ),
        (
            Mode::Plan,
            [Allow, Ask, Allow, Deny, Deny, Deny, Allow, Deny, Deny, Deny],
        ),
        (
            Mode::Edit,
            [Allow, Ask, Allow, Allow, Ask, Deny, Allow, Ask, Ask, Ask],
        ),
        (
            Mode::Configured,
            [Allow, Ask, Ask, Allow, Ask, Deny, Allow, Allow, Ask, Ask],
        ),
        (
            Mode::All,
            [
                Allow, Allow, Allow, Allow, Allow, Deny, Allow, Allow, Allow, Allow,
            ],
        ),
    ];
    for (mode, expected) in table {
        let mut rules = PermissionRules {
            mode,
            ..Default::default()
        };
        rules.add("shell", "cargo *", Decision::Allow);
        rules.add("edit", "src/**", Decision::Allow);
        rules.add("edit", "**/.env*", Decision::Deny);
        let (hooks, _) = hooks(rules, vec![]);
        let got: Vec<Decision> = calls.iter().map(|c| hooks.decide(c, &ctx())).collect();
        assert_eq!(got, expected, "{mode:?}");
    }
}

/// Moving on a launched program asks no one outside plan mode; a launch
/// and an evaluation stay with the mode, and a rule still wins. Their
/// subject names what runs, so "allow always" trusts that command.
#[test]
fn debug_steps_go_through_and_launches_stay_with_the_mode() {
    let step = call("debug", json!({ "action": "step_over" }));
    let start = call(
        "debug",
        json!({ "action": "start", "command": "debug-server", "params": { "port": "1" } }),
    );
    let evaluate = call(
        "debug",
        json!({ "action": "evaluate", "expression": "f(\n1)" }),
    );
    for (mode, expected) in [
        (Mode::Ask, [Decision::Allow, Decision::Ask, Decision::Ask]),
        (Mode::Auto, [Decision::Allow, Decision::Ask, Decision::Ask]),
        (Mode::Plan, [Decision::Deny, Decision::Deny, Decision::Deny]),
    ] {
        let (hooks, _) = hooks(
            PermissionRules {
                mode,
                ..Default::default()
            },
            vec![],
        );
        let got = [&step, &start, &evaluate].map(|c| hooks.decide(c, &ctx()));
        assert_eq!(got, expected, "{mode:?}");
    }
    let mut rules = PermissionRules {
        mode: Mode::Configured,
        ..Default::default()
    };
    rules.add("debug", "step_over", Decision::Deny);
    rules.add("debug", "start debug-server port=1", Decision::Allow);
    let (hooks, _) = hooks(rules, vec![]);
    assert_eq!(hooks.decide(&step, &ctx()), Decision::Deny);
    assert_eq!(hooks.decide(&start, &ctx()), Decision::Allow);

    assert_eq!(subject_of(&start, &ctx()), "start debug-server port=1");
    // Its parameters change what runs, so they are judged with it: the
    // rule for one set of them does not let another through.
    let with_params = call(
        "debug",
        json!({ "action": "start", "command": "debug-server",
                "params": { "port": 9000, "data": "my dir" } }),
    );
    assert_eq!(
        subject_of(&with_params, &ctx()),
        "start debug-server data=\"my dir\" port=9000"
    );
    assert_ne!(hooks.decide(&with_params, &ctx()), Decision::Allow);
    assert_eq!(
        subject_of(
            &call(
                "debug",
                json!({ "action": "start", "file": "/proj/app/main.py" })
            ),
            &ctx()
        ),
        "start app/main.py"
    );
    assert_eq!(subject_of(&evaluate, &ctx()), "evaluate f( 1)");
    assert_eq!(subject_of(&step, &ctx()), "step_over");
}

#[test]
fn session_answers_count_in_every_mode_but_all() {
    let mut rules = PermissionRules {
        mode: Mode::Ask,
        ..Default::default()
    };
    rules.add_session("shell", "make *", Decision::Allow);
    rules.add_session("shell", "rm *", Decision::Deny);
    let (hooks, _) = hooks(rules, vec![]);
    let handle = hooks.mode_handle();
    // `make *` is a broad pattern, yet in `auto` too an answer the user
    // gave for the session holds.
    for mode in [Mode::Ask, Mode::Edit, Mode::Configured, Mode::Auto] {
        handle.set(mode);
        assert_eq!(hooks.decide(&bash("make all"), &ctx()), Decision::Allow);
        assert_eq!(hooks.decide(&bash("rm x"), &ctx()), Decision::Deny);
    }
    // Everything is allowed in `all` anyway; a session refusal is not a
    // configured one.
    handle.set(Mode::All);
    assert_eq!(hooks.decide(&bash("rm x"), &ctx()), Decision::Allow);
}

#[test]
fn rule_denials_block_without_prompting() {
    let mut rules = PermissionRules::default();
    rules.add("read", "**/.env*", Decision::Deny);
    let (mut hooks, asked) = hooks(rules, vec![]);
    let blocked = hooks.before_tool_call(
        &call("read", json!({ "path": "/proj/config/.env" })),
        &ctx(),
    );
    assert!(matches!(blocked, ToolDecision::Block { reason } if reason.contains("rules")));
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn broad_allows_are_those_that_run_any_program() {
    for (tool, pattern) in [
        ("shell", "*"),
        ("shell", "python3*"),
        ("shell", "python *"),
        ("shell", "npm run *"),
        ("shell", "env *"),
        ("shell", "sh -c*"),
        ("shell", "make*"),
        ("start_session", "reviewer: *"),
        ("mcp__db__query", "*"),
    ] {
        assert!(broad_allow(tool, pattern), "{tool} {pattern}");
    }
    for (tool, pattern) in [
        ("shell", "cargo test*"),
        ("shell", "git status*"),
        ("shell", "npm run build"),
        ("shell", "python3 --version"),
        ("edit", "src/**"),
    ] {
        assert!(!broad_allow(tool, pattern), "{tool} {pattern}");
    }
}

#[test]
fn a_project_rule_stays_in_the_project_and_edit_rules_cover_writes() {
    let mut rules = PermissionRules::default();
    rules.add("edit", "./**", Decision::Allow);
    assert_eq!(rules.evaluate("edit", "src/a.rs"), Some(Decision::Allow));
    assert_eq!(rules.evaluate("write", "a.rs"), Some(Decision::Allow));
    assert_eq!(rules.evaluate("edit", "/etc/hosts"), None);
    assert_eq!(rules.evaluate("edit", "../other/a.rs"), None);
    // A `write` rule is kept as an `edit` rule; an old `[write]` table
    // still counts for both.
    rules.add("write", "docs/**", Decision::Deny);
    assert_eq!(rules.evaluate("edit", "docs/a.md"), Some(Decision::Deny));
    let old = super::tests::rules(
        r#"
            [write]
            "notes/**" = "allow"
            "#,
    );
    assert_eq!(old.evaluate("edit", "notes/a.md"), Some(Decision::Allow));
    assert_eq!(old.evaluate("write", "notes/a.md"), Some(Decision::Allow));
}
