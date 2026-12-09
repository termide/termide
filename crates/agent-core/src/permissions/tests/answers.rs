//! Prompt answers: what lasts, what is offered, what is remembered.

use super::*;

/// "Allow always" is on offer only where each rule it records states
/// enough to trust: a destructive command and a command that runs some
/// other program leave no rule behind, and either one in a bundle
/// withholds it from the whole line.
#[test]
fn always_is_offered_only_for_bounded_routine_commands() {
    let (hooks, asked) = hooks(
        PermissionRules::default(),
        vec![PermissionAnswer::AllowOnce; 40],
    );
    let mut hooks = hooks.with_persist(Box::new(|_, _, _, _| {}));
    let mut offered = |command: &str| -> bool {
        hooks.before_tool_call(&bash(command), &ctx());
        asked.lock().unwrap().last().unwrap().can_persist
    };

    // Bounded and reversible: on offer.
    for c in [
        "npm test",
        "cargo build --release",
        "cargo nextest run",
        "git commit -m x",
        "git checkout main",
        "touch newfile",
        "mkdir -p out",
        "git stash push -m wip",
        // Edits the manifest only; a build runs what it fetches.
        "cargo add serde",
        "cargo remove serde",
    ] {
        assert!(offered(c), "{c} should be persistable");
    }
    // Destructive: no rule, and no session grant either.
    for c in [
        "rm -rf target",
        "sudo apt install x",
        "git push",
        "git push --force",
        "git clean -fdx",
        "git reset --hard",
        "git stash clear",
        "git branch -D old",
        "cargo publish",
        "cargo install ripgrep",
        "npm add left-pad",
        "dd if=x of=/dev/disk9",
        "kubectl delete pod x",
        "docker rm x",
        "gh issue close 1",
        "chmod 777 bin",
    ] {
        assert!(!offered(c), "{c} must not be persistable");
    }
    // Running some other program: the rule would vouch for what it runs.
    for c in [
        "env rm x",
        "xargs rm",
        "timeout 5 evil",
        "sh red.sh",
        "./deploy.sh",
        "python3 -c \"import os\"",
        "make install",
        "nix run github:a/b",
    ] {
        assert!(!offered(c), "{c} runs a program the rule cannot name");
    }
    // A bundle of routine parts gets a rule per part; one destructive or
    // delegating part withholds it.
    assert!(offered("cargo build && cargo test"));
    assert!(!offered("cargo build && rm -rf target"));
    assert!(!offered("cargo build && make install"));
}

/// A destructive call allowed "for the session" stands for this call only:
/// nothing is remembered, so the next one asks again.
#[test]
fn a_session_answer_for_a_destructive_command_remembers_nothing() {
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let sink = persisted.clone();
    let (hooks, _) = hooks(
        PermissionRules::default(),
        vec![PermissionAnswer::AllowSession],
    );
    let mut hooks = hooks.with_persist(Box::new(move |tool, pattern, decision, scope| {
        sink.lock()
            .unwrap()
            .push((tool.to_string(), pattern.to_string(), decision, scope));
    }));
    assert_eq!(
        hooks.before_tool_call(&bash("rm -rf target"), &ctx()),
        ToolDecision::Allow
    );
    assert!(persisted.lock().unwrap().is_empty());
    assert_eq!(hooks.rules().evaluate("shell", "rm x"), None);
    assert_eq!(hooks.rules().evaluate_session("shell", "rm x"), None);
    assert_eq!(hooks.decide(&bash("rm -rf target"), &ctx()), Decision::Ask);
}

/// Denying for the session stays on offer for a destructive command: it
/// trusts nothing, so it can be remembered even when allowing cannot.
#[test]
fn a_destructive_command_can_still_be_denied_for_the_session() {
    let (hooks, asked) = hooks(
        PermissionRules::default(),
        vec![PermissionAnswer::AllowOnce, PermissionAnswer::DenySession],
    );
    let mut hooks = hooks.with_persist(Box::new(|_, _, _, _| {}));
    assert_eq!(
        hooks.before_tool_call(&bash("rm -rf target"), &ctx()),
        ToolDecision::Allow
    );
    assert!(!asked.lock().unwrap()[0].can_allow_session);
    assert!(asked.lock().unwrap()[0].can_remember());
    assert_eq!(
        hooks.before_tool_call(&bash("rm -rf target"), &ctx()),
        ToolDecision::Block {
            reason: "denied by the user for this session".into()
        }
    );
    assert_eq!(hooks.decide(&bash("rm -rf target"), &ctx()), Decision::Deny);
}

/// A whole-command `ask` rule over parts that are all look-only asks
/// with no part listed and no rule to keep, instead of panicking.
#[test]
fn a_whole_command_ask_over_look_only_parts_asks_without_parts() {
    let (hooks, asked) = hooks(
        rules(
            r#"
                mode = "configured"
                [shell]
                "*&&*" = "ask"
                "#,
        ),
        vec![PermissionAnswer::AllowAlways],
    );
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let sink = persisted.clone();
    let mut hooks = hooks.with_persist(Box::new(move |tool, pattern, _, _| {
        sink.lock()
            .unwrap()
            .push((tool.to_string(), pattern.to_string()));
    }));
    assert_eq!(
        hooks.before_tool_call(&bash("ls && pwd"), &ctx()),
        ToolDecision::Allow
    );
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].parts.is_empty());
    assert!(!asked[0].can_persist);
    assert!(persisted.lock().unwrap().is_empty());
}

#[test]
fn prompt_answers_drive_grants_and_persistence() {
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let sink = persisted.clone();
    let (hooks, asked) = hooks(
        PermissionRules {
            mode: Mode::Configured,
            ..PermissionRules::default()
        },
        vec![
            PermissionAnswer::AllowOnce,
            PermissionAnswer::AllowSession,
            PermissionAnswer::AllowAlways,
            PermissionAnswer::Deny,
        ],
    );
    let mut hooks = hooks.with_persist(Box::new(move |tool, pattern, decision, scope| {
        sink.lock()
            .unwrap()
            .push((tool.to_string(), pattern.to_string(), decision, scope));
    }));

    // 1. allow once: asked again next time
    assert_eq!(
        hooks.before_tool_call(&bash("cargo build"), &ctx()),
        ToolDecision::Allow
    );
    // 2. allow for the session: "cargo build *" is granted in memory
    assert_eq!(
        hooks.before_tool_call(&bash("cargo build"), &ctx()),
        ToolDecision::Allow
    );
    assert_eq!(
        hooks.decide(&bash("cargo build --release"), &ctx()),
        Decision::Allow
    );
    assert!(persisted.lock().unwrap().is_empty());
    // 3. allow always: persisted through the callback
    assert_eq!(
        hooks.before_tool_call(&bash("npm test"), &ctx()),
        ToolDecision::Allow
    );
    assert_eq!(
        *persisted.lock().unwrap(),
        vec![(
            "shell".to_string(),
            "npm test *".to_string(),
            Decision::Allow,
            PersistScope::Project
        )]
    );
    assert_eq!(
        hooks.rules().evaluate("shell", "npm test -- x"),
        Some(Decision::Allow)
    );
    // 4. deny
    let blocked = hooks.before_tool_call(&call("write", json!({ "path": "a" })), &ctx());
    assert!(matches!(blocked, ToolDecision::Block { reason } if reason.contains("user")));

    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 4);
    assert_eq!(asked[0].suggested_pattern, "cargo build *");
    assert_eq!(asked[3].subject, "a");
    assert_eq!(asked[3].suggested_pattern, "a");
    assert!(asked.iter().all(|request| request.can_persist));
}

#[test]
fn always_is_offered_only_in_configured_mode_and_goes_where_asked() {
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let sink = persisted.clone();
    let (hooks, asked) = hooks(
        PermissionRules::default(),
        vec![
            PermissionAnswer::AllowAlwaysGlobal,
            PermissionAnswer::DenySession,
            PermissionAnswer::AllowAlways,
        ],
    );
    let mut hooks = hooks.with_persist(Box::new(move |_, pattern, _, scope| {
        sink.lock().unwrap().push((pattern.to_string(), scope));
    }));
    hooks.before_tool_call(&bash("npm test"), &ctx());
    let refused = hooks.before_tool_call(&bash("make install"), &ctx());
    assert!(matches!(refused, ToolDecision::Block { reason } if reason.contains("session")));
    // Refused for the session: not asked again.
    assert_eq!(
        hooks.decide(&bash("make install DESTDIR=x"), &ctx()),
        Decision::Deny
    );
    assert_eq!(
        *persisted.lock().unwrap(),
        vec![("npm test *".to_string(), PersistScope::Global)]
    );
    // Outside `configured`, "always" is not on offer, and an answer that
    // says it anyway lasts for the session only.
    hooks.set_mode(Mode::Ask);
    hooks.before_tool_call(&bash("cargo build"), &ctx());
    assert!(!asked.lock().unwrap()[2].can_persist);
    assert_eq!(persisted.lock().unwrap().len(), 1);
    assert_eq!(
        hooks.decide(&bash("cargo build --release"), &ctx()),
        Decision::Allow
    );
    assert_eq!(hooks.rules().evaluate("shell", "cargo build"), None);
}

/// A wrapper, a quoted or escaped name, git's global options or `find`'s
/// actions must not hide a destructive command, nor earn the program a rule
/// that outlasts the call.
#[test]
fn wrapped_destructive_commands_get_no_lasting_answer() {
    for command in [
        "\\rm -rf src",
        "'rm' -rf src",
        "/bin/rm -rf src",
        "command rm -rf src",
        "exec rm -rf src",
        "env rm x",
        "xargs rm -rf",
        "xargs -n 1 rm -rf",
        "timeout 5 rm -rf src",
        "git -C . push --force",
        "git --no-pager push",
        "git -c a=b clean -fdx",
        "find . -delete",
        "/usr/bin/find . -delete",
        "find . -name '*.o' -exec rm {} +",
    ] {
        assert!(destructive_command(command), "{command}");
        let mut configured = rules("");
        configured.mode = Mode::Configured;
        let (hooks, asked) = hooks(configured, vec![]);
        let mut hooks = hooks.with_persist(Box::new(|_, _, _, _| {}));
        assert!(!matches!(
            hooks.before_tool_call(&bash(command), &ctx()),
            ToolDecision::Allow
        ));
        let request = asked.lock().unwrap()[0].clone();
        assert!(
            !request.can_persist && !request.can_allow_session,
            "{command}"
        );
    }
    for command in [
        "git -C sub status",
        "git --no-pager log",
        "command -v rm",
        "find . -name x",
        "env",
    ] {
        assert!(!destructive_command(command), "{command}");
    }
    // A program that runs another, or `find` running one, is no program a
    // rule can vouch for.
    for command in [
        "command ls",
        "npx rimraf src",
        "find . -exec ls ;",
        "source env.sh",
    ] {
        assert!(delegating_command(command), "{command}");
    }
    assert!(command_scopes("find . -name x").is_empty());
    assert_eq!(
        command_scopes("git -C sub status"),
        ["git -C sub status", "git -C sub status *"]
    );
}

#[test]
fn always_for_a_bundle_records_a_rule_for_each_part() {
    let (hooks, _) = hooks(
        PermissionRules {
            mode: Mode::Configured,
            ..PermissionRules::default()
        },
        vec![PermissionAnswer::AllowAlways],
    );
    let persisted = Arc::new(Mutex::new(Vec::new()));
    let sink = persisted.clone();
    let mut hooks = hooks.with_persist(Box::new(move |tool, pattern, _, _| {
        sink.lock()
            .unwrap()
            .push((tool.to_string(), pattern.to_string()));
    }));
    assert_eq!(
        hooks.before_tool_call(&bash("cargo fmt && cargo clippy -p x"), &ctx()),
        ToolDecision::Allow
    );
    assert_eq!(
        *persisted.lock().unwrap(),
        [
            ("shell".to_string(), "cargo fmt *".to_string()),
            ("shell".to_string(), "cargo clippy *".to_string())
        ]
    );
    // Each part now passes on its own, and so does the line again.
    assert_eq!(
        hooks.before_tool_call(&bash("cargo clippy --fix"), &ctx()),
        ToolDecision::Allow
    );
}
