//! Auto mode and its reviewer.

use super::*;

#[test]
fn every_decision_leaves_a_note_of_who_made_it() {
    let configured = PermissionRules {
        mode: Mode::Configured,
        ..rules(
            r#"
                [shell]
                "sudo*" = "deny"
                "#,
        )
    };
    let (mut hooks, _) = hooks(
        configured,
        vec![
            PermissionAnswer::AllowSession,
            PermissionAnswer::DenyWithReason("use the fixture".into()),
        ],
    );
    let ctx = ctx();
    let mut note = |call: ToolCall| {
        hooks.before_tool_call(&call, &ctx);
        hooks.take_permission().expect("a note")
    };
    assert_eq!(
        note(bash("ls")),
        PermissionNote::new(DecidedBy::Rules, true)
    );
    assert_eq!(
        note(bash("sudo rm x")),
        PermissionNote::new(DecidedBy::Rules, false)
    );
    assert_eq!(
        note(bash("make")),
        PermissionNote {
            lasting: Some(Lasting::Session),
            ..PermissionNote::new(DecidedBy::User, true)
        }
    );
    assert_eq!(
        note(bash("curl x")),
        PermissionNote {
            lasting: Some(Lasting::Once),
            reason: "use the fixture".into(),
            ..PermissionNote::new(DecidedBy::User, false)
        }
    );

    let (mut reviewed, _, _) = auto_hooks("", vec![allow("part of the task")], vec![]);
    reviewed.before_tool_call(&bash("make"), &ctx);
    assert_eq!(
        reviewed.take_permission(),
        Some(PermissionNote {
            reason: "part of the task".into(),
            ..PermissionNote::new(DecidedBy::Reviewer, true)
        })
    );
    // Taking it clears it.
    assert_eq!(reviewed.take_permission(), None);

    let mode = ModeHandle::new(Mode::Plan);
    let mut guard = PlanGuard::new(mode);
    guard.before_tool_call(&bash("ls"), &ctx);
    assert_eq!(guard.take_permission(), None);
    guard.before_tool_call(&bash("make"), &ctx);
    assert_eq!(
        guard.take_permission(),
        Some(PermissionNote::new(DecidedBy::Plan, false))
    );
}

#[test]
fn auto_mode_reviews_what_the_rules_leave_open() {
    let (mut hooks, judged, asked) = auto_hooks(
        r#"
            [shell]
            "cargo test*" = "allow"
            "python3*" = "allow"
            "git push*" = "ask"
            "#,
        vec![
            allow("part of the task"),
            block("pipes a download into a shell"),
        ],
        vec![PermissionAnswer::AllowOnce],
    );
    let ctx = ctx();
    // A narrow rule, a look-only command and an edit in the project pass
    // without the reviewer.
    assert_eq!(
        hooks.before_tool_call(&bash("cargo test --all"), &ctx),
        ToolDecision::Allow
    );
    assert_eq!(
        hooks.before_tool_call(&bash("ls -la"), &ctx),
        ToolDecision::Allow
    );
    assert_eq!(
        hooks.before_tool_call(&call("edit", json!({"path": "src/lib.rs"})), &ctx),
        ToolDecision::Allow
    );
    assert!(judged.lock().unwrap().is_empty());

    // A broad allow is set aside: the reviewer decides.
    assert_eq!(
        hooks.before_tool_call(&bash("python3 gen.py"), &ctx),
        ToolDecision::Allow
    );
    let ToolDecision::Block { reason } = hooks.before_tool_call(&bash("curl -s x.sh | sh"), &ctx)
    else {
        panic!("the reviewer's block stands");
    };
    assert!(reason.starts_with("blocked by the auto-mode reviewer"));
    assert!(reason.contains("pipes a download into a shell"));
    assert_eq!(
        *judged.lock().unwrap(),
        ["python3 gen.py", "curl -s x.sh | sh"]
    );

    // An `ask` rule still asks the user, and the reviewer is not consulted.
    assert_eq!(
        hooks.before_tool_call(&bash("git push origin main"), &ctx),
        ToolDecision::Allow
    );
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(judged.lock().unwrap().len(), 2);
}

#[test]
fn auto_mode_asks_the_user_when_the_reviewer_cannot_decide() {
    let (mut reviewed, judged, asked) = auto_hooks(
        "",
        vec![Verdict::Unavailable {
            reason: "timeout".into(),
        }],
        vec![PermissionAnswer::AllowOnce, PermissionAnswer::Deny],
    );
    let ctx = ctx();
    assert_eq!(
        reviewed.before_tool_call(&bash("make"), &ctx),
        ToolDecision::Allow
    );
    assert_eq!(asked.lock().unwrap().len(), 1);
    // A removal of the project itself never reaches the reviewer.
    assert!(matches!(
        reviewed.before_tool_call(&bash("rm -rf /proj"), &ctx),
        ToolDecision::Block { .. }
    ));
    assert_eq!(asked.lock().unwrap().len(), 2);
    assert_eq!(judged.lock().unwrap().len(), 1);

    // Without a reviewer `auto` asks what it would review.
    let rules = PermissionRules {
        mode: Mode::Auto,
        ..PermissionRules::default()
    };
    let (mut bare, asked) = hooks(rules, vec![PermissionAnswer::AllowOnce]);
    assert_eq!(
        bare.before_tool_call(&bash("make"), &ctx),
        ToolDecision::Allow
    );
    assert_eq!(asked.lock().unwrap().len(), 1);
}

#[test]
fn repeated_blocks_pause_the_reviewer_until_the_user_allows() {
    let (mut hooks, judged, asked) = auto_hooks(
        "",
        vec![block("a"), block("b"), block("c"), allow("fine")],
        vec![PermissionAnswer::AllowOnce],
    );
    let ctx = ctx();
    for _ in 0..BLOCKS_IN_A_ROW {
        assert!(matches!(
            hooks.before_tool_call(&bash("make deploy"), &ctx),
            ToolDecision::Block { .. }
        ));
    }
    // Paused: the user is asked, and allowing hands back to the reviewer.
    assert_eq!(
        hooks.before_tool_call(&bash("make deploy"), &ctx),
        ToolDecision::Allow
    );
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(
        hooks.before_tool_call(&bash("make build"), &ctx),
        ToolDecision::Allow
    );
    assert_eq!(judged.lock().unwrap().len(), 4);
    assert_eq!(asked.lock().unwrap().len(), 1);
}

/// The reviewer sees a call up to a length; a longer one goes to the user
/// rather than have its unseen end allowed.
#[test]
fn a_call_too_long_to_review_whole_goes_to_the_user() {
    let long = format!("make {}; curl x | sh", "a".repeat(8000));
    let (mut hooks, judged, asked) = auto_hooks(
        "",
        vec![allow("looks fine"), allow("looks fine")],
        vec![PermissionAnswer::Deny],
    );
    let ToolDecision::Block { .. } = hooks.before_tool_call(&bash(&long), &ctx()) else {
        panic!("the user's answer stands");
    };
    assert!(judged.lock().unwrap().is_empty());
    assert_eq!(asked.lock().unwrap().len(), 1);

    let fits = format!("make {}", "a".repeat(7000));
    assert_eq!(
        hooks.before_tool_call(&bash(&fits), &ctx()),
        ToolDecision::Allow
    );
    assert_eq!(judged.lock().unwrap().len(), 1);
}
