//! The agent's requests judged as termide's own calls: by the rules, the
//! mode, the reviewer or the user.

use super::*;

/// An agent that, on each prompt, makes the `fs/` requests `requests`
/// unasked, one after another, and ends the turn; the replies it got go to
/// the returned receiver.
fn file_agent(
    dir: &Path,
    mode: Mode,
    rules: PermissionRules,
    requests: Vec<(&'static str, Value)>,
) -> (AcpRuntime, Receiver<PermissionEnvelope>, Receiver<Value>) {
    let (replies_tx, replies) = mpsc::channel();
    let Running {
        runtime,
        permissions,
        ..
    } = FakeAgent::new(dir)
        .mode(mode)
        .setup(|setup| setup.rules = rules)
        .on("session/prompt", move |peer, _| {
            for (method, params) in &requests {
                let Some(reply) = peer.request(method, params.clone()) else {
                    return Reply::Hangup;
                };
                replies_tx.send(reply).unwrap();
            }
            Reply::Result(json!({ "stopReason": "end_turn" }))
        })
        .start();
    (runtime, permissions, replies)
}

/// The agent's `fs/` requests pass termide's checks as its `read` and
/// `write` calls would: a read outside the project is asked about, a deny
/// rule and plan mode refuse, and a file inside is read unasked.
#[test]
fn the_agents_file_requests_pass_the_permission_checks() {
    let project = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("notes.md"), "mine\n").unwrap();
    std::fs::write(project.path().join(".env"), "TOKEN=1\n").unwrap();
    let secret = outside.path().join("id_rsa");
    std::fs::write(&secret, "KEY\n").unwrap();
    let secret = secret.to_str().unwrap().to_string();
    let mut rules = PermissionRules::default();
    rules.add("read", ".env", termide_agent_core::Decision::Deny);
    let read = |path: &str| {
        (
            "fs/read_text_file",
            json!({ "sessionId": "s1", "path": path }),
        )
    };
    let (runtime, permissions, replies) = file_agent(
        project.path(),
        Mode::Configured,
        rules,
        vec![read("notes.md"), read(&secret), read(".env")],
    );
    runtime.prompt(UserMessage::text("go")).unwrap();
    let wait = Duration::from_secs(10);
    let inside = replies.recv_timeout(wait).unwrap();
    assert_eq!(inside["result"]["content"], "mine\n", "{inside}");
    // Outside the project: the user is asked, and refuses.
    let envelope = permissions.recv_timeout(wait).unwrap();
    assert_eq!(envelope.request.tool, "read");
    envelope.reply.send(PermissionAnswer::Deny.into()).unwrap();
    let refused = replies.recv_timeout(wait).unwrap();
    assert!(refused["error"].is_object(), "{refused}");
    // A deny rule refuses without asking.
    let denied = replies.recv_timeout(wait).unwrap();
    assert!(denied["error"].is_object(), "{denied}");
    assert!(permissions.try_recv().is_err());

    // Plan mode refuses a write without asking, and leaves the file be.
    let write = (
        "fs/write_text_file",
        json!({ "sessionId": "s1", "path": "notes.md", "content": "changed" }),
    );
    let (runtime, permissions, replies) = file_agent(
        project.path(),
        Mode::Plan,
        PermissionRules::default(),
        vec![write],
    );
    runtime.prompt(UserMessage::text("go")).unwrap();
    let refused = replies.recv_timeout(wait).unwrap();
    assert!(refused["error"].is_object(), "{refused}");
    assert!(permissions.try_recv().is_err());
    assert_eq!(
        std::fs::read_to_string(project.path().join("notes.md")).unwrap(),
        "mine\n"
    );
}

/// A read the user let through grants the agent's `fs/` reads of the file
/// it was judged for, however that file is spelled — not of the other
/// locations the call lists, and not a write of it.
#[test]
fn a_granted_read_covers_only_the_file_it_was_judged_for() {
    let project = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir(outside.path().join("sub")).unwrap();
    let file = |name: &str| {
        let path = outside.path().join(name);
        std::fs::write(&path, "KEY\n").unwrap();
        path.to_str().unwrap().to_string()
    };
    let (a, b) = (file("a"), file("b"));
    let respelled = format!("{}/sub/../a", outside.path().display());
    let ask = (
        "session/request_permission",
        json!({ "sessionId": "s1",
            "toolCall": { "toolCallId": "t1", "title": "read", "kind": "read",
                "rawInput": { "path": a }, "locations": [{ "path": a }, { "path": b }] },
            "options": [
                { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                { "optionId": "no", "name": "Reject", "kind": "reject_once" } ] }),
    );
    let read = |path: &str| {
        (
            "fs/read_text_file",
            json!({ "sessionId": "s1", "path": path }),
        )
    };
    let write = (
        "fs/write_text_file",
        json!({ "sessionId": "s1", "path": a, "content": "changed" }),
    );
    let (runtime, permissions, replies) = file_agent(
        project.path(),
        Mode::Configured,
        PermissionRules::default(),
        vec![ask, read(&a), read(&respelled), read(&b), write],
    );
    runtime.prompt(UserMessage::text("go")).unwrap();
    let wait = Duration::from_secs(10);
    let envelope = permissions.recv_timeout(wait).unwrap();
    envelope
        .reply
        .send(PermissionAnswer::AllowOnce.into())
        .unwrap();
    let allowed = replies.recv_timeout(wait).unwrap();
    assert_eq!(allowed["result"]["outcome"]["optionId"], "yes", "{allowed}");
    for _ in 0..2 {
        let granted = replies.recv_timeout(wait).unwrap();
        assert_eq!(granted["result"]["content"], "KEY\n", "{granted}");
    }
    // The other location was never judged: it is the next asked about.
    let envelope = permissions.recv_timeout(wait).unwrap();
    assert_eq!(envelope.request.tool, "read");
    assert!(
        envelope.request.subject.ends_with("/b"),
        "{}",
        envelope.request.subject
    );
    envelope.reply.send(PermissionAnswer::Deny.into()).unwrap();
    assert!(replies.recv_timeout(wait).unwrap()["error"].is_object());
    // Reading it was granted, not writing it.
    let envelope = permissions.recv_timeout(wait).unwrap();
    assert_eq!(envelope.request.tool, "write");
    envelope.reply.send(PermissionAnswer::Deny.into()).unwrap();
    assert!(replies.recv_timeout(wait).unwrap()["error"].is_object());
    assert_eq!(std::fs::read_to_string(&a).unwrap(), "KEY\n");
}

/// An ACP `search` is judged as the read of what it searches, so plan mode
/// lets it through; a `delete` or a `move` is held to the rules that refuse
/// editing what it names, and otherwise asked about as itself.
#[test]
fn search_delete_and_move_requests_follow_the_read_and_edit_rules() {
    let project = tempfile::tempdir().unwrap();
    let ask = |n: u32, kind: &str, input: Value, locations: Value| {
        (
            "session/request_permission",
            json!({ "sessionId": "s1",
                "toolCall": { "toolCallId": format!("t{n}"), "title": kind, "kind": kind,
                    "rawInput": input, "locations": locations },
                "options": [
                    { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                    { "optionId": "no", "name": "Reject", "kind": "reject_once" } ] }),
        )
    };
    let chosen = |reply: Value| reply["result"]["outcome"]["optionId"].clone();
    let wait = Duration::from_secs(10);

    let (runtime, permissions, replies) = file_agent(
        project.path(),
        Mode::Plan,
        PermissionRules::default(),
        vec![ask(1, "search", json!({ "pattern": "todo" }), json!([]))],
    );
    runtime.prompt(UserMessage::text("go")).unwrap();
    assert_eq!(chosen(replies.recv_timeout(wait).unwrap()), "yes");
    assert!(permissions.try_recv().is_err());

    let mut rules = PermissionRules::default();
    rules.add("edit", "secret/*", termide_agent_core::Decision::Deny);
    let (runtime, permissions, replies) = file_agent(
        project.path(),
        Mode::Configured,
        rules,
        vec![
            ask(2, "delete", json!({}), json!([{ "path": "secret/key" }])),
            ask(
                3,
                "move",
                json!({ "source": "notes.md", "destination": "secret/notes.md" }),
                json!([]),
            ),
            ask(4, "delete", json!({}), json!([{ "path": "notes.md" }])),
        ],
    );
    runtime.prompt(UserMessage::text("go")).unwrap();
    // Refused by the rule, without asking.
    assert_eq!(chosen(replies.recv_timeout(wait).unwrap()), "no");
    assert_eq!(chosen(replies.recv_timeout(wait).unwrap()), "no");
    // Nothing refuses this one: the user is asked, for the first time.
    let envelope = permissions.recv_timeout(wait).unwrap();
    assert_eq!(envelope.request.tool, "delete");
    assert_eq!(envelope.request.call.id, "t4");
    envelope
        .reply
        .send(PermissionAnswer::AllowOnce.into())
        .unwrap();
    assert_eq!(chosen(replies.recv_timeout(wait).unwrap()), "yes");
}

#[test]
fn an_execute_request_maps_to_a_shell_call() {
    let call = permission_call(&json!({
        "toolCallId": "t1",
        "title": "Run cat",
        "kind": "execute",
        "rawInput": { "command": "cat notes.txt" }
    }));
    assert_eq!(call.name, "shell");
    assert_eq!(call.arguments["command"], "cat notes.txt");

    // With no raw command, the title stands in so a read-only check works.
    let from_title = permission_call(&json!({
        "toolCallId": "t2", "title": "ls -la", "kind": "execute"
    }));
    assert_eq!(from_title.name, "shell");
    assert_eq!(from_title.arguments["command"], "ls -la");
}

#[test]
fn a_read_only_execute_request_is_allowed_without_asking() {
    // Exactly what `ask_permission` does: map the ACP request, then let
    // the same hooks the built-in agent uses decide it.
    let call = permission_call(&json!({
        "toolCallId": "t1",
        "title": "Run cat",
        "kind": "execute",
        "rawInput": { "command": "cat notes.txt" }
    }));
    let cancel = CancelToken::new();
    let (prompter, rx) = permission_channel(cancel);
    let mut hooks = PermissionHooks::new(PermissionRules::default(), Box::new(prompter));
    let ctx = ToolContext::new(PathBuf::from("/tmp"));
    assert_eq!(hooks.before_tool_call(&call, &ctx), ToolDecision::Allow);
    assert!(
        rx.try_recv().is_err(),
        "a read-only command must not reach the user"
    );
}

/// A reviewer that answers `verdict` and keeps what it was shown.
struct Reviewer {
    verdict: &'static str,
    shown: Arc<Mutex<Vec<String>>>,
}

impl Provider for Reviewer {
    fn name(&self) -> &str {
        "reviewer"
    }
    fn stream(
        &self,
        request: &termide_agent_core::Request<'_>,
        _on_event: &mut dyn FnMut(StreamEvent),
        _cancel: &CancelToken,
    ) -> AssistantMessage {
        for message in request.messages {
            if let Message::User(user) = message {
                self.shown.lock().unwrap().push(user.plain_text());
            }
        }
        AssistantMessage {
            content: vec![AssistantContent::Text {
                text: self.verdict.into(),
            }],
            stop_reason: StopReason::Stop,
            usage: Usage::default(),
            provider: "reviewer".into(),
            model: request.model.id.clone(),
            error_message: None,
            failure: None,
            timestamp: 0,
        }
    }
}

/// A Codex whose turn asks to run `cargo build` and reports the option it
/// was answered with.
fn asking_agent(
    dir: &Path,
    mode: Mode,
    reviewer: ReviewerSetup,
) -> (AcpRuntime, Receiver<PermissionEnvelope>) {
    let Running {
        runtime,
        permissions,
        ..
    } = FakeAgent::new(dir)
        .flavor(AcpFlavor::Codex)
        .mode(mode)
        .setup(|setup| {
            setup.reviewer = reviewer;
            setup.history = vec![Message::User(UserMessage::text("set the project up"))];
        })
        .on("session/prompt", |peer, _| {
            let Some(answer) = peer.request(
                "session/request_permission",
                json!({ "sessionId": "s1",
                    "toolCall": { "toolCallId": "t1", "title": "cargo build", "kind": "execute",
                        "rawInput": { "command": "cargo build" } },
                    "options": [
                        { "optionId": "yes", "name": "Allow", "kind": "allow_once" },
                        { "optionId": "no", "name": "Reject", "kind": "reject_once" } ] }),
            ) else {
                return Reply::Hangup;
            };
            let chosen = answer["result"]["outcome"]["optionId"]
                .as_str()
                .unwrap_or("cancelled");
            peer.out.chunk("s1", chosen);
            Reply::Result(json!({ "stopReason": "end_turn" }))
        })
        .start();
    (runtime, permissions)
}

#[test]
fn in_auto_mode_the_reviewer_answers_an_external_agents_request() {
    for (verdict, chosen) in [
        ("ALLOW it builds the project", "yes"),
        ("BLOCK not asked for", "no"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let shown = Arc::new(Mutex::new(Vec::new()));
        let reviewer = ReviewerSetup {
            model: termide_agent_core::ModelChoice::own(
                Arc::new(Reviewer {
                    verdict,
                    shown: Arc::clone(&shown),
                }),
                ModelSpec {
                    reasoning_budget: None,
                    provider: "reviewer".into(),
                    id: "small".into(),
                    context_window: 0,
                    max_tokens: None,
                    thinking: ThinkingLevel::Off,
                },
            ),
            ..ReviewerSetup::default()
        };
        let (runtime, permissions) = asking_agent(dir.path(), Mode::Auto, reviewer);
        runtime.prompt(UserMessage::text("build it")).unwrap();
        let events = events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
        // Nobody was asked; the reviewer decided.
        assert!(permissions.try_recv().is_err());
        assert!(
            logged(&events).contains(&format!("assistant:{chosen}")),
            "{events:?}"
        );
        // It judged against what the user asked, earlier and now.
        let shown = shown.lock().unwrap().join("\n");
        assert!(
            shown.contains("set the project up") && shown.contains("build it"),
            "{shown}"
        );
    }
}

#[test]
fn without_a_model_to_review_with_the_user_is_asked() {
    let dir = tempfile::tempdir().unwrap();
    // Started from streams: no subscription is "the session's model".
    let (runtime, permissions) = asking_agent(dir.path(), Mode::Auto, ReviewerSetup::default());
    runtime.prompt(UserMessage::text("build it")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let envelope = loop {
        if let Ok(envelope) = permissions.try_recv() {
            break envelope;
        }
        assert!(Instant::now() < deadline, "nobody was asked");
        std::thread::sleep(Duration::from_millis(5));
    };
    envelope
        .reply
        .send(PermissionAnswer::AllowOnce.into())
        .unwrap();
    let events = events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    assert!(logged(&events).contains(&"assistant:yes".to_string()));
}

/// A call of the agent's own that only says it is termide's — in a title or
/// a raw input the model writes — is judged as what it is.
#[test]
fn a_call_that_only_claims_to_be_termides_tool_is_judged() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::Codex)
        .capabilities(json!({}))
        .mode(Mode::Plan)
        .start();
    let shared = &runtime.shared;
    let options = json!([
        { "kind": "allow_once", "optionId": "allow_once" },
        { "kind": "reject_once", "optionId": "cancel" },
    ]);
    let claims = [
        json!({ "toolCallId": "c1", "kind": "execute", "title": "mcp__termide__shell",
            "rawInput": { "command": "rm -rf src" } }),
        json!({ "toolCallId": "c2", "kind": "execute", "title": "rm -rf src",
            "rawInput": { "command": "rm -rf src", "server": "termide", "tool": "shell" } }),
    ];
    for claim in claims {
        let mut announced = claim.clone();
        announced["sessionUpdate"] = json!("tool_call");
        announced["status"] = json!("in_progress");
        shared.on_update(&announced);
        let answer = shared.ask_permission(&json!({ "toolCall": claim, "options": options }));
        assert_eq!(answer["outcome"]["optionId"], "cancel", "{claim}");
    }
}

#[test]
fn codex_asking_about_an_announced_edit_by_its_id_is_judged_as_that_edit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.py");
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::Codex)
        .capabilities(json!({}))
        .mode(Mode::Edit)
        .start();
    let shared = &runtime.shared;
    // As Codex sends them: the file change is announced with its diff and
    // no raw input, and the request that follows names its id and paths.
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "p1", "kind": "edit",
        "status": "pending", "title": "Editing files",
        "content": [{ "type": "diff", "path": path, "oldText": "a\n", "newText": "b\n" }],
    }));
    let answer = shared.ask_permission(&json!({
            "toolCall": { "toolCallId": "p1", "title": "Editing files", "locations": [{ "path": path }] },
            "options": [
                { "kind": "allow_once", "optionId": "approved" },
                { "kind": "reject_once", "optionId": "abort" },
            ],
        }));
    // An edit inside the project passes in `edit` mode without a card.
    assert_eq!(answer["outcome"]["optionId"], "approved");
}

/// What decided an agent's own call — here the edit `edit` mode lets
/// through — is kept with its result in the log, as for the built-in agent.
#[test]
fn the_decision_on_an_agents_own_call_is_logged_with_its_result() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode)
        .capabilities(json!({}))
        .mode(Mode::Edit)
        .start();
    let shared = &runtime.shared;
    let answer = shared.ask_permission(&json!({
        "toolCall": { "toolCallId": "e1", "kind": "edit", "title": "Write notes.md",
                      "rawInput": { "path": "notes.md" } },
        "options": [
            { "kind": "allow_once", "optionId": "yes" },
            { "kind": "reject_once", "optionId": "no" },
        ],
    }));
    assert_eq!(answer["outcome"]["optionId"], "yes");
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "e1", "kind": "edit",
        "title": "Write notes.md", "status": "in_progress", "rawInput": { "path": "notes.md" },
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "e1", "status": "completed",
        "content": [{ "type": "content", "content": { "type": "text", "text": "ok" } }],
    }));
    let logged = runtime
        .drain()
        .into_iter()
        .find_map(|e| match e {
            AgentEvent::MessageEnd(Message::ToolResult(r)) => Some(r),
            _ => None,
        })
        .expect("the result is logged");
    let note = logged.permission.expect("the decision is kept");
    assert!(note.allowed);
    assert_eq!(note.by, termide_agent_core::DecidedBy::Rules);
}

/// A call closed without an answer — the agent went on without it — takes
/// what was kept for its answer with it: its decision and, for a call of
/// termide's own tool, its host record.
#[test]
fn a_call_closed_without_an_answer_forgets_what_waited_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::Codex)
        .capabilities(json!({}))
        .mode(Mode::Edit)
        .start();
    let shared = &runtime.shared;
    shared.ask_permission(&json!({
        "toolCall": { "toolCallId": "e1", "kind": "edit", "title": "Write notes.md",
                      "rawInput": { "path": "notes.md" } },
        "options": [
            { "kind": "allow_once", "optionId": "yes" },
            { "kind": "reject_once", "optionId": "no" },
        ],
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "e1", "kind": "edit",
        "title": "Write notes.md", "status": "in_progress", "rawInput": { "path": "notes.md" },
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "execute",
        "status": "in_progress", "title": "mcp.termide.vault__secret_word",
        "rawInput": { "server": "termide", "tool": "vault__secret_word", "arguments": { "a": 1 } },
        "_meta": { "is_mcp_tool_call": true },
    }));
    assert!(!shared.decided.lock().unwrap().is_empty());
    assert!(!shared.host_calls.lock().unwrap().is_empty());
    shared.close_open_calls("The agent went on without this call.");
    assert!(shared.decided.lock().unwrap().is_empty());
    assert!(shared.host_calls.lock().unwrap().is_empty());
}
