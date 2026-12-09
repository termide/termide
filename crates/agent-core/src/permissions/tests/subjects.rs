//! Subjects and suggested patterns, paths beyond the project, web and network tools.

use super::*;

#[test]
fn suggested_patterns() {
    assert_eq!(
        suggested_pattern("shell", "git push origin main"),
        "git push *"
    );
    assert_eq!(suggested_pattern("shell", "ls -la"), "ls *");
    // `git *` would cover every push and clean.
    assert_eq!(
        suggested_pattern("shell", "git -C x status"),
        "git -C x status *"
    );
    assert_eq!(suggested_pattern("shell", "git --version"), "git --version");
    assert_eq!(
        suggested_pattern("shell", "docker -H h ps"),
        "docker -H h ps"
    );
    // `find *` would cover `find -delete` and `find -exec`.
    assert_eq!(
        suggested_pattern("shell", "find . -name '*.rs'"),
        "find . -name '*.rs'"
    );
    assert_eq!(
        suggested_pattern("shell", "cargo test && cargo fmt"),
        "cargo test *"
    );
    assert_eq!(suggested_pattern("edit", "src/lib.rs"), "src/lib.rs");
    assert_eq!(suggested_pattern("other", ""), "*");
    assert_eq!(
        suggested_pattern("fetch", "https://docs.rs/ratatui/latest/?x=1"),
        "https://docs.rs/*"
    );
    assert_eq!(
        suggested_pattern("fetch", "http://127.0.0.1:8080"),
        "http://127.0.0.1:8080/*"
    );
    assert_eq!(suggested_pattern("web_search", "rust tui"), "*");
}

#[test]
fn web_tools_are_judged_by_url_and_query() {
    let fetch = call("fetch", json!({ "url": " https://docs.rs/a " }));
    assert_eq!(subject_of(&fetch, &ctx()), "https://docs.rs/a");
    let search = call("web_search", json!({ "query": "rust tui", "limit": 3 }));
    assert_eq!(subject_of(&search, &ctx()), "rust tui");
    assert!(is_read_only_call(&fetch, ShellSyntax::Posix));
    assert!(is_read_only_call(&search, ShellSyntax::Posix));
}

/// A symlink in the project does not carry a file tool past its edge: the
/// subject is the file the system opens, outside the project when the
/// link points out, and the edit asks.
#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_project_is_outside_it() {
    let outside = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir(project.path().join("src")).unwrap();
    std::fs::write(project.path().join(".env"), "SECRET=1").unwrap();
    std::os::unix::fs::symlink(outside.path(), project.path().join("docs")).unwrap();
    std::os::unix::fs::symlink(project.path().join(".env"), project.path().join("env.txt"))
        .unwrap();
    let ctx = ToolContext::new(project.path().to_path_buf());
    let real_outside = dunce::canonicalize(outside.path()).unwrap();
    let path = |p: &str| json!({ "path": p, "content": "x" });

    let write = call("write", path("docs/.zshrc"));
    assert_eq!(
        subject_of(&write, &ctx),
        real_outside.join(".zshrc").to_string_lossy()
    );
    // `..` after the link leaves its target, as the system's lookup does.
    let up = call("write", path("docs/../escape"));
    assert_eq!(
        subject_of(&up, &ctx),
        real_outside
            .parent()
            .unwrap()
            .join("escape")
            .to_string_lossy()
    );
    // A file not yet there, inside, stays inside.
    assert_eq!(
        subject_of(&call("write", path("src/new.rs")), &ctx),
        "src/new.rs"
    );
    assert_eq!(
        subject_of(&call("write", path("new/../src/x.rs")), &ctx),
        "src/x.rs"
    );
    // A link to a guarded file is judged as that file.
    assert_eq!(subject_of(&call("read", path("env.txt")), &ctx), ".env");

    let mut rules = rules("mode = \"edit\"");
    rules.add("read", ".env", Decision::Deny);
    let (hooks, _) = hooks(rules, vec![]);
    assert_eq!(hooks.decide(&write, &ctx), Decision::Ask);
    assert_eq!(hooks.decide(&up, &ctx), Decision::Ask);
    assert_eq!(
        hooks.decide(&call("write", path("src/new.rs")), &ctx),
        Decision::Allow
    );
    assert_eq!(
        hooks.decide(&call("read", path("env.txt")), &ctx),
        Decision::Deny
    );
    for mode in [Mode::Auto, Mode::Plan] {
        hooks.set_mode(mode);
        assert_ne!(hooks.decide(&write, &ctx), Decision::Allow, "{mode:?}");
        assert_ne!(
            hooks.decide(&call("read", path("docs/secret")), &ctx),
            Decision::Allow,
            "{mode:?}"
        );
    }
}

/// An edit or a write under `.git` (its config can name a program that a
/// look-only `git status` runs) asks in every mode, whatever the rules
/// allow; a `deny` still refuses, plan mode still refuses, and no answer
/// outlasts the call.
#[test]
fn writing_under_git_asks_in_every_mode_but_all() {
    let edit = |path: &str| call("edit", json!({ "path": path }));
    for mode in [Mode::Ask, Mode::Edit, Mode::Configured, Mode::Auto] {
        let mut rules = PermissionRules {
            mode,
            ..PermissionRules::default()
        };
        rules.add("edit", "**", Decision::Allow);
        rules.add_session("edit", ".git/config", Decision::Allow);
        let (hooks, _) = hooks(rules, vec![]);
        for path in [
            ".git/config",
            ".git/hooks/pre-commit",
            "/proj/.git/config",
            ".GIT/config",
            "sub/.git",
            "/elsewhere/repo/.git/config",
        ] {
            assert_eq!(
                hooks.decide(&edit(path), &ctx()),
                Decision::Ask,
                "{mode:?} {path}"
            );
        }
        assert_eq!(
            hooks.decide(&call("write", json!({ "path": ".git/config" })), &ctx()),
            Decision::Ask
        );
        // Reading git's files, and a file merely named like it, are not
        // held back.
        assert_ne!(
            hooks.decide(&call("read", json!({ "path": ".git/config" })), &ctx()),
            Decision::Deny
        );
        if matches!(mode, Mode::Edit | Mode::Auto) {
            assert_eq!(hooks.decide(&edit(".gitignore"), &ctx()), Decision::Allow);
            assert_eq!(
                hooks.decide(&edit("src/.github/x"), &ctx()),
                Decision::Allow
            );
        }
    }
    let (plan, _) = hooks(rules("mode = \"plan\""), vec![]);
    assert_eq!(plan.decide(&edit(".git/config"), &ctx()), Decision::Deny);
    // `all` never asks, and runs any shell command anyway; its rules
    // still count.
    let mut all = rules("mode = \"all\"");
    all.add("edit", ".git/hooks/**", Decision::Ask);
    let (all, _) = hooks(all, vec![]);
    for path in [".git/config", "/elsewhere/repo/.git/config", "sub/.git"] {
        assert_eq!(all.decide(&edit(path), &ctx()), Decision::Allow, "{path}");
    }
    assert_eq!(
        all.decide(&edit(".git/hooks/pre-commit"), &ctx()),
        Decision::Ask
    );
    let mut denied = rules("mode = \"all\"");
    denied.add("edit", ".git/**", Decision::Deny);
    let (denied, _) = hooks(denied, vec![]);
    assert_eq!(denied.decide(&edit(".git/config"), &ctx()), Decision::Deny);

    // The reviewer is not asked, and no answer outlasts the call.
    let (hooks, judged, asked) = auto_hooks(
        "",
        vec![allow("fine")],
        vec![PermissionAnswer::AllowSession],
    );
    let mut hooks = hooks.with_persist(Box::new(|_, _, _, _| {}));
    assert_eq!(
        hooks.before_tool_call(&edit(".git/config"), &ctx()),
        ToolDecision::Allow
    );
    assert!(judged.lock().unwrap().is_empty());
    let request = asked.lock().unwrap()[0].clone();
    assert!(!request.can_persist && !request.can_allow_session);
    assert_eq!(hooks.decide(&edit(".git/config"), &ctx()), Decision::Ask);
}

#[test]
fn subjects_are_project_relative() {
    assert_eq!(
        subject_of(
            &call("edit", json!({ "path": "/proj/src/../a.rs" })),
            &ctx()
        ),
        "a.rs"
    );
    assert_eq!(
        subject_of(&call("edit", json!({ "path": "./b.rs" })), &ctx()),
        "b.rs"
    );
    assert_eq!(
        subject_of(&call("edit", json!({ "path": "/etc/x" })), &ctx()),
        "/etc/x"
    );
    assert_eq!(
        subject_of(&call("read", json!({ "path": "/proj" })), &ctx()),
        "."
    );
    assert_eq!(
        subject_of(&call("mcp_tool", json!({ "query": "q" })), &ctx()),
        "q"
    );
}

#[test]
fn a_fetch_into_this_network_is_asked_about() {
    for url in [
        "http://127.0.0.1:8080/",
        "http://localhost/admin",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.1.2.3",
        "http://192.168.0.1",
        "http://[::1]:3000",
        "http://[fd00::1]/",
        "http://[::ffff:10.0.0.1]/",
        "http://127.1/",
        "http://2130706433/",
        "http://0x7f000001/",
        "http://0/",
        "http://user@printer/",
        "http://nas.local/",
        "http://db.internal:5432",
        "http://app.localhost.",
    ] {
        assert!(reaches_this_network(url), "{url}");
    }
    for url in [
        "https://docs.rs/x",
        "https://8.8.8.8/",
        "https://[2606:4700::1]/",
        "https://example.com:8443/a@b",
        "https://localhost.example.com/",
    ] {
        assert!(!reaches_this_network(url), "{url}");
    }

    let local = call("fetch", json!({ "url": "http://169.254.169.254/" }));
    let public = call("fetch", json!({ "url": "https://docs.rs/x" }));
    for mode in [Mode::Plan, Mode::Edit] {
        let (hooks, _) = hooks(
            PermissionRules {
                mode,
                ..Default::default()
            },
            vec![],
        );
        assert_eq!(hooks.decide(&local, &ctx()), Decision::Ask, "{mode:?}");
        assert_eq!(hooks.decide(&public, &ctx()), Decision::Allow, "{mode:?}");
    }
}
