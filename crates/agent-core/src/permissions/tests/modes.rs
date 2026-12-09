//! Plan mode, the mode handle, and the calls that ask no one or always ask.

use super::*;

#[test]
fn a_following_handle_takes_its_parents_plan_mode() {
    let parent = ModeHandle::new(Mode::Edit);
    let shared = ModeHandle::following(&parent, None);
    let own = ModeHandle::following(&parent, Some(Mode::All));
    assert_eq!((shared.get(), own.get()), (Mode::Edit, Mode::All));
    parent.set(Mode::Auto);
    assert_eq!((shared.get(), own.get()), (Mode::Auto, Mode::All));
    parent.set(Mode::Plan);
    assert_eq!((shared.get(), own.get()), (Mode::Plan, Mode::Plan));
    parent.set(Mode::Edit);
    assert_eq!((shared.get(), own.get()), (Mode::Edit, Mode::All));
}

#[test]
fn mode_handle_switches_the_live_mode() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut hooks = PermissionHooks::new(
        PermissionRules {
            mode: Mode::Configured,
            ..PermissionRules::default()
        },
        Box::new(Scripted {
            answers: vec![],
            asked: asked.clone(),
        }),
    );
    let handle = hooks.mode_handle();
    assert_eq!(handle.get(), Mode::Configured);
    assert_eq!(
        hooks.decide(&call("write", json!({ "path": "a" })), &ctx()),
        Decision::Ask
    );

    handle.set(Mode::Edit);
    assert_eq!(hooks.mode(), Mode::Edit);
    assert_eq!(
        hooks.decide(&call("write", json!({ "path": "a" })), &ctx()),
        Decision::Allow
    );
    assert_eq!(hooks.decide(&bash("cargo build"), &ctx()), Decision::Ask);

    handle.set(Mode::All);
    assert_eq!(hooks.decide(&bash("cargo build"), &ctx()), Decision::Allow);
    assert_eq!(
        hooks.before_tool_call(&bash("cargo build"), &ctx()),
        ToolDecision::Allow
    );
    assert!(asked.lock().unwrap().is_empty());

    assert_eq!(Mode::Ask.next(), Mode::Plan);
    assert_eq!(Mode::Configured.next(), Mode::Auto);
    assert_eq!(Mode::Auto.next(), Mode::All);
    assert_eq!(Mode::All.next(), Mode::Ask);
    assert_eq!(Mode::Edit.label(), "edit");
    assert_eq!(Mode::Configured.label(), "configured");
}

#[test]
fn loading_a_skill_never_asks() {
    let hooks = PermissionHooks::new(
        PermissionRules::default(),
        Box::new(Scripted {
            answers: vec![],
            asked: Arc::new(Mutex::new(Vec::new())),
        }),
    );
    assert_eq!(
        hooks.decide(&call("skill", json!({ "name": "deploy" })), &ctx()),
        Decision::Allow
    );
}

#[test]
fn a_question_to_the_user_never_asks_and_passes_plan_mode() {
    let rules = PermissionRules {
        mode: Mode::Plan,
        ..PermissionRules::default()
    };
    let hooks = PermissionHooks::new(
        rules,
        Box::new(Scripted {
            answers: vec![],
            asked: Arc::new(Mutex::new(Vec::new())),
        }),
    );
    let question = call(
        "question",
        json!({ "questions": [{ "question": "Which?" }] }),
    );
    assert_eq!(hooks.decide(&question, &ctx()), Decision::Allow);
    assert!(is_read_only_call(&question, ShellSyntax::Posix));
}

#[test]
fn recall_never_asks_and_passes_plan_mode() {
    let recall = call("recall", json!({ "queries": ["why no tokio"] }));
    assert!(is_read_only_call(&recall, ShellSyntax::Posix));
    for mode in Mode::ALL {
        let hooks = PermissionHooks::new(
            PermissionRules {
                mode,
                ..PermissionRules::default()
            },
            Box::new(Scripted {
                answers: vec![],
                asked: Arc::new(Mutex::new(Vec::new())),
            }),
        );
        assert_eq!(hooks.decide(&recall, &ctx()), Decision::Allow, "{mode:?}");
    }
    let mut guard = PlanGuard::new(ModeHandle::new(Mode::Plan));
    assert!(matches!(
        guard.before_tool_call(&recall, &ctx()),
        ToolDecision::Allow
    ));
}

/// A delegation passes plan mode's guard and needs no answer: the
/// subagent is held to plan mode in turn.
#[test]
fn plan_mode_lets_a_task_through() {
    let task = call(
        "start_session",
        json!({ "agent": "explore", "prompt": "find it" }),
    );
    let mut guard = PlanGuard::new(ModeHandle::new(Mode::Plan));
    assert!(matches!(
        guard.before_tool_call(&task, &ctx()),
        ToolDecision::Allow
    ));
    let decide = |mode| {
        PermissionHooks::new(
            PermissionRules {
                mode,
                ..PermissionRules::default()
            },
            Box::new(Scripted {
                answers: vec![],
                asked: Arc::new(Mutex::new(Vec::new())),
            }),
        )
        .decide(&task, &ctx())
    };
    assert_eq!(decide(Mode::Plan), Decision::Allow);
    assert_eq!(decide(Mode::Ask), Decision::Ask);
    // So does a fork run out of sight, held to plan mode as any delegate.
    let fork = call(
        "start_session",
        json!({ "context": "fork", "prompt": "look into it" }),
    );
    assert!(matches!(
        guard.before_tool_call(&fork, &ctx()),
        ToolDecision::Allow
    ));
}

/// A fork opened in a panel is the user's session from its start, held to
/// no mode of this one: plan mode refuses it.
#[test]
fn plan_mode_refuses_a_fork_in_a_panel() {
    let fork = call(
        "start_session",
        json!({ "context": "fork", "show": "panel", "reply": "none", "prompt": "go on" }),
    );
    let mut guard = PlanGuard::new(ModeHandle::new(Mode::Plan));
    assert!(matches!(
        guard.before_tool_call(&fork, &ctx()),
        ToolDecision::Block { .. }
    ));
}

/// The plan guard and the mode read one list of the calls that ask no
/// one, so neither lets through or refuses what the other does not.
#[test]
fn the_calls_that_ask_no_one_pass_every_mode_and_the_plan_guard() {
    let calls = [
        call("skill", json!({ "name": "deploy" })),
        call("question", json!({ "questions": [] })),
        call("recall", json!({ "queries": ["why"] })),
        call("sessions", json!({})),
        call("jobs", json!({})),
        call("jobs", json!({ "stop": "t1" })),
        call("checklist", json!({ "items": [] })),
        call("suggest_command", json!({ "command": "make" })),
        call("terminals", json!({})),
        call("terminals", json!({ "action": "read", "session": "dev" })),
        call("terminals", json!({ "action": "screen", "session": "dev" })),
        call(
            "terminals",
            json!({ "action": "interrupt", "session": "dev" }),
        ),
        call("terminals", json!({ "action": "close", "session": "dev" })),
        call("debug", json!({ "action": "state" })),
    ];
    for call in &calls {
        for mode in Mode::ALL {
            let (hooks, _) = hooks(
                PermissionRules {
                    mode,
                    ..PermissionRules::default()
                },
                vec![],
            );
            assert_eq!(
                hooks.decide(call, &ctx()),
                Decision::Allow,
                "{call:?} {mode:?}"
            );
        }
        let mut guard = PlanGuard::new(ModeHandle::new(Mode::Plan));
        assert!(
            matches!(guard.before_tool_call(call, &ctx()), ToolDecision::Allow),
            "{call:?}"
        );
    }
}

fn typed_ctx() -> ToolContext {
    ToolContext {
        tool: crate::ToolTraits {
            typed_at_prompt: true,
            ..Default::default()
        },
        ..ctx()
    }
}

fn send(input: &str) -> ToolCall {
    call(
        "terminals",
        json!({ "action": "send", "session": "dev", "input": input, "keys": ["Enter"] }),
    )
}

/// Keys typed into a program the shell runs are read by no check: each
/// send asks, shows all it types, and no answer outlasts it — an answer
/// for the session once let every later send through, whatever it typed.
#[test]
fn typing_into_a_running_program_asks_every_time() {
    let (mut hooks, asked) = hooks(
        PermissionRules {
            mode: Mode::Configured,
            ..PermissionRules::default()
        },
        vec![PermissionAnswer::AllowSession, PermissionAnswer::Deny],
    );
    assert!(matches!(
        hooks.before_tool_call(&send("1+1"), &ctx()),
        ToolDecision::Allow
    ));
    assert!(matches!(
        hooks.before_tool_call(&send("import os; os.remove('x')"), &ctx()),
        ToolDecision::Block { .. }
    ));
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].tool, "terminals");
    assert_eq!(asked[0].subject, "send dev: 1+1 [Enter]");
    assert!(!asked[0].can_allow_session && !asked[0].can_persist);
}

/// Each message to another agent is confirmed on its own, showing whom it
/// goes to and all it says: an answer for the session was once kept as a
/// rule for the message's kind, letting every later message of that kind
/// through to any panel.
#[test]
fn every_message_to_another_agent_asks() {
    let (mut hooks, asked) = hooks(
        PermissionRules {
            mode: Mode::Configured,
            ..PermissionRules::default()
        },
        vec![PermissionAnswer::AllowSession, PermissionAnswer::Deny],
    );
    let message = |to: &str, text: &str| {
        call(
            "send_message",
            json!({ "to": to, "kind": "info", "text": text }),
        )
    };
    assert!(matches!(
        hooks.before_tool_call(&message("1a2b3c4d", "done"), &ctx()),
        ToolDecision::Allow
    ));
    assert!(matches!(
        hooks.before_tool_call(&message("5e6f7a8b", "delete the branch"), &ctx()),
        ToolDecision::Block { .. }
    ));
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].tool, "send_message");
    assert_eq!(asked[0].subject, "info 1a2b3c4d: done");
    assert!(!asked[0].can_allow_session && !asked[0].can_persist);
}

/// A line typed into a shell at its prompt runs a command, and is
/// judged as the `shell` command it is: look-only commands pass, the
/// `shell` rules count, and an answer is recorded as a `shell` rule.
#[test]
fn a_line_typed_at_the_prompt_is_judged_as_a_shell_command() {
    let (mut hooks, asked) = hooks(
        rules(
            r#"
                mode = "configured"
                [shell]
                "cargo test*" = "allow"
                "#,
        ),
        vec![PermissionAnswer::AllowSession],
    );
    assert_eq!(
        hooks.decide(&send("git status"), &typed_ctx()),
        Decision::Allow
    );
    assert_eq!(
        hooks.decide(&send("cargo test -p x"), &typed_ctx()),
        Decision::Allow
    );
    assert_eq!(
        hooks.decide(&send("mkdir out"), &typed_ctx()),
        Decision::Ask
    );
    assert!(matches!(
        hooks.before_tool_call(&send("mkdir out"), &typed_ctx()),
        ToolDecision::Allow
    ));
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked[0].tool, "shell");
        assert_eq!(asked[0].subject, "mkdir out");
    }
    // The answer covers the same command run by `shell`.
    assert_eq!(hooks.decide(&bash("mkdir out"), &ctx()), Decision::Allow);

    let mut guard = PlanGuard::new(ModeHandle::new(Mode::Plan));
    assert!(matches!(
        guard.before_tool_call(&send("ls"), &typed_ctx()),
        ToolDecision::Allow
    ));
    assert!(matches!(
        guard.before_tool_call(&send("touch x"), &typed_ctx()),
        ToolDecision::Block { .. }
    ));
    assert!(matches!(
        guard.before_tool_call(&send("ls"), &ctx()),
        ToolDecision::Block { .. }
    ));
}

fn mcp_ctx(read_only: bool) -> ToolContext {
    ToolContext {
        tool: crate::ToolTraits {
            mcp: true,
            read_only,
            ..Default::default()
        },
        ..ctx()
    }
}

/// Plan mode leaves an MCP tool to the user: the guard lets it by, a
/// tool its server marks read-only passes, any other asks — with "allow
/// always" on offer — unless a configured rule says otherwise.
#[test]
fn plan_mode_asks_about_an_mcp_tool() {
    let ticket = call("kanban__get_ticket", json!({ "id": "42" }));
    let mut guard = PlanGuard::new(ModeHandle::new(Mode::Plan));
    assert!(matches!(
        guard.before_tool_call(&ticket, &mcp_ctx(false)),
        ToolDecision::Allow
    ));
    // A tool that is not MCP's is still refused by the guard.
    assert!(matches!(
        guard.before_tool_call(&ticket, &ctx()),
        ToolDecision::Block { .. }
    ));

    let plan = || PermissionRules {
        mode: Mode::Plan,
        ..PermissionRules::default()
    };
    let (hooks_, _) = hooks(plan(), vec![]);
    assert_eq!(hooks_.decide(&ticket, &mcp_ctx(true)), Decision::Allow);
    assert_eq!(hooks_.decide(&ticket, &mcp_ctx(false)), Decision::Ask);
    assert_eq!(hooks_.decide(&ticket, &ctx()), Decision::Deny);

    // `edit` trusts the mark as plan mode does, and asks without it;
    // `ask` asks either way, and its configured `allow`s stay set aside.
    let in_mode = |mode| {
        hooks(
            PermissionRules {
                mode,
                ..rules("[kanban__get_ticket]\n\"*\" = \"allow\"")
            },
            vec![],
        )
        .0
    };
    assert_eq!(
        in_mode(Mode::Edit).decide(&ticket, &mcp_ctx(true)),
        Decision::Allow
    );
    assert_eq!(
        in_mode(Mode::Edit).decide(&ticket, &mcp_ctx(false)),
        Decision::Ask
    );
    assert_eq!(
        in_mode(Mode::Ask).decide(&ticket, &mcp_ctx(true)),
        Decision::Ask
    );

    // The configured rules count in full for an MCP tool in plan mode,
    // the `allow`s too; a `deny` beats the server's read-only claim.
    let configured = |text: &str| PermissionRules {
        mode: Mode::Plan,
        ..rules(text)
    };
    let (hooks_, _) = hooks(
        configured("[kanban__get_ticket]\n\"*\" = \"allow\""),
        vec![],
    );
    assert_eq!(hooks_.decide(&ticket, &mcp_ctx(false)), Decision::Allow);
    let (hooks_, _) = hooks(configured("[kanban__get_ticket]\n\"*\" = \"deny\""), vec![]);
    assert_eq!(hooks_.decide(&ticket, &mcp_ctx(true)), Decision::Deny);

    // Asked in plan mode, the user may answer for good.
    let (hooks_, asked) = hooks(plan(), vec![PermissionAnswer::AllowOnce]);
    let mut hooks_ = hooks_.with_persist(Box::new(|_, _, _, _| {}));
    assert!(matches!(
        hooks_.before_tool_call(&ticket, &mcp_ctx(false)),
        ToolDecision::Allow
    ));
    assert!(asked.lock().unwrap()[0].can_persist);
}

/// The card about a server's tool shows every argument, and "allow
/// always" on it writes the rule for the whole tool, as documented.
#[test]
fn an_mcp_tool_is_asked_about_with_all_its_arguments() {
    let search = call(
        "github__search_issues",
        json!({ "repo": "termide", "query": "bug" }),
    );
    assert_eq!(
        subject_of(&search, &mcp_ctx(false)),
        r#"{"query":"bug","repo":"termide"}"#
    );
    assert_eq!(
        subject_of(&call("github__whoami", json!({})), &mcp_ctx(false)),
        ""
    );

    let saved = Arc::new(Mutex::new(Vec::new()));
    let sink = saved.clone();
    let (hooks_, asked) = hooks(
        PermissionRules {
            mode: Mode::Configured,
            ..PermissionRules::default()
        },
        vec![PermissionAnswer::AllowAlways],
    );
    let mut hooks_ = hooks_.with_persist(Box::new(move |tool, pattern, _, _| {
        sink.lock().unwrap().push(format!("{tool} {pattern}"));
    }));
    assert!(matches!(
        hooks_.before_tool_call(&search, &mcp_ctx(false)),
        ToolDecision::Allow
    ));
    assert_eq!(asked.lock().unwrap()[0].suggested_pattern, "*");
    assert_eq!(*saved.lock().unwrap(), ["github__search_issues *"]);
    // The rule covers the tool whatever it is next asked.
    let other = call("github__search_issues", json!({ "query": "crash" }));
    assert_eq!(hooks_.decide(&other, &mcp_ctx(false)), Decision::Allow);
}

/// `start_session` and `skill` are judged on what they do: the job and the
/// agent it goes to, the work a fork takes up, the skill by its name.
#[test]
fn delegations_and_skills_are_judged_on_what_they_do() {
    let task = call(
        "start_session",
        json!({ "agent": "explorer", "prompt": "find the parser\nand its tests" }),
    );
    assert_eq!(
        subject_of(&task, &ctx()),
        "explorer: find the parser\\nand its tests"
    );
    assert_eq!(
        suggested_pattern("start_session", &subject_of(&task, &ctx())),
        "explorer: *"
    );

    let fork = call(
        "start_session",
        json!({
            "context": "fork",
            "prompt": "port the tests",
            "focus": "the test layout",
            "title": "Tests",
        }),
    );
    assert_eq!(
        subject_of(&fork, &ctx()),
        "fork: port the tests (focus: the test layout)"
    );
    let plain = call(
        "start_session",
        json!({ "context": "fork", "prompt": "port the tests" }),
    );
    assert_eq!(subject_of(&plain, &ctx()), "fork: port the tests");
    assert_eq!(
        suggested_pattern("start_session", "fork: port the tests"),
        "fork: *"
    );

    // A rule on a skill's name refuses it, arguments or not.
    let (hooks_, _) = hooks(rules("[skill]\n\"deploy\" = \"deny\""), vec![]);
    for args in [
        json!({ "name": "deploy" }),
        json!({ "name": "deploy", "args": "prod" }),
    ] {
        assert_eq!(hooks_.decide(&call("skill", args), &ctx()), Decision::Deny);
    }
}

/// `auto` sets a configured `allow` for `start_session` aside, so "allow
/// always" is not offered there: the answer lasts for the session, which
/// counts.
#[test]
fn auto_mode_offers_no_lasting_allow_it_would_set_aside() {
    let task = call(
        "start_session",
        json!({ "agent": "explorer", "prompt": "look" }),
    );
    let (hooks_, asked) = hooks(
        PermissionRules {
            mode: Mode::Auto,
            ..PermissionRules::default()
        },
        vec![PermissionAnswer::AllowAlways],
    );
    let mut hooks_ = hooks_.with_persist(Box::new(|_, _, _, _| {
        panic!("nothing is saved");
    }));
    // Without a reviewer the question comes to the user.
    assert!(matches!(
        hooks_.before_tool_call(&task, &ctx()),
        ToolDecision::Allow
    ));
    assert!(!asked.lock().unwrap()[0].can_persist);
    assert_eq!(hooks_.decide(&task, &ctx()), Decision::Allow);
}

#[test]
fn plan_mode_refuses_every_change_and_lets_reads_through() {
    let mode = ModeHandle::new(Mode::Plan);
    let mut guard = PlanGuard::new(mode.clone());
    let blocked = |guard: &mut PlanGuard, call: &ToolCall| {
        matches!(
            guard.before_tool_call(call, &ctx()),
            ToolDecision::Block { reason } if reason.starts_with(&Refusals::default().plan_mode)
        )
    };
    check_cases(
        &[
            (call("read", json!({ "path": "src/main.rs" })), false),
            (call("skill", json!({ "name": "deploy" })), false),
            (bash("git status && rg TODO src"), false),
            (bash("cat $(ls)"), true),
            (bash("ls > out"), true),
            (bash("git status; cargo build"), true),
            (bash(""), true),
            (call("edit", json!({ "path": "src/main.rs" })), true),
            (call("write", json!({ "path": "new.rs" })), true),
            (call("fs__search", json!({ "query": "x" })), true),
            // A suggestion runs nothing itself: its card comes up without
            // `[Run]`. A message to another agent, not in plan mode, is
            // refused.
            (
                call("suggest_command", json!({ "command": "cargo build" })),
                false,
            ),
            (
                call(
                    "send_message",
                    json!({ "to": 2, "kind": "info", "text": "edit it" }),
                ),
                true,
            ),
            // Reading the debug session is look-only; running the program
            // is not.
            (call("debug", json!({ "action": "state" })), false),
            (
                call(
                    "debug",
                    json!({ "action": "start", "command": "debug-app" }),
                ),
                true,
            ),
        ],
        |c| blocked(&mut guard, c),
    );

    // Any other mode: the guard steps aside, the rules decide.
    mode.set(Mode::All);
    assert!(!blocked(
        &mut guard,
        &call("edit", json!({ "path": "src/main.rs" }))
    ));
}
