//! The agent's sessions: resumed, loaded, forked or opened anew with a recap.

use super::*;

/// An agent whose `initialize` advertises `capabilities` and which knows
/// session `old`: `session/resume`, `session/load` and `session/fork` take
/// it up (unless `forgotten`), the load replaying an exchange first, the
/// fork branching it off as `branch`; `session/new` opens `fresh`; a
/// prompt is answered "ok".
fn session_agent(dir: &Path, capabilities: Value, forgotten: bool) -> FakeAgent {
    let agent = FakeAgent::new(dir)
        .capabilities(capabilities)
        .on("session/new", |_, _| {
            Reply::Result(json!({ "sessionId": "fresh" }))
        })
        .on("session/prompt", |peer, message| {
            peer.out.chunk(message["params"]["sessionId"].clone(), "ok");
            Reply::Result(json!({ "stopReason": "end_turn" }))
        });
    if forgotten {
        let gone = |_: &mut Peer, _: &Value| {
            Reply::Error(json!({ "code": -32002, "message": "no such session" }))
        };
        return agent
            .on("session/resume", gone)
            .on("session/load", gone)
            .on("session/fork", gone);
    }
    agent
        .on("session/load", |peer, message| {
            let session = &message["params"]["sessionId"];
            peer.out.update(
                session.clone(),
                json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "old request" } }),
            );
            peer.out.chunk(session.clone(), "old answer");
            peer.out.update(
                session.clone(),
                json!({ "sessionUpdate": "tool_call", "toolCallId": "old-call", "title": "Read", "kind": "read", "rawInput": {} }),
            );
            Reply::Result(json!({}))
        })
        .on("session/fork", |_, _| {
            Reply::Result(json!({ "sessionId": "branch" }))
        })
}

fn old_session(agent: &str) -> Option<ExternalSessionRef> {
    Some(ExternalSessionRef {
        agent: agent.into(),
        session_id: "old".into(),
    })
}

fn earlier() -> Vec<Message> {
    vec![
        Message::User(UserMessage::text("earlier request")),
        Message::Assistant(AssistantMessage {
            content: vec![AssistantContent::Text {
                text: "earlier answer".into(),
            }],
            stop_reason: StopReason::Stop,
            usage: Usage::default(),
            provider: ACP_PROVIDER.into(),
            model: "fake".into(),
            error_message: None,
            failure: None,
            timestamp: 0,
        }),
    ]
}

/// Prompt `text`, wait for the turn to end and return every event since
/// the runtime started, with the prompt the agent got.
fn run_prompt(
    runtime: &AcpRuntime,
    seen: &Arc<Mutex<Vec<Value>>>,
    text: &str,
) -> (Vec<AgentEvent>, Vec<Value>) {
    runtime.prompt(UserMessage::text(text)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut events = Vec::new();
    while !events.iter().any(|e| matches!(e, AgentEvent::AgentEnd)) {
        assert!(
            Instant::now() < deadline,
            "the turn never ended: {events:?}"
        );
        events.extend(runtime.drain());
        std::thread::sleep(Duration::from_millis(5));
    }
    let sent = seen_where(seen, |m| m["method"] == "session/prompt").remove(0);
    (events, sent["params"]["prompt"].as_array().unwrap().clone())
}

fn methods(seen: &Arc<Mutex<Vec<Value>>>) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .filter_map(|m| m["method"].as_str().map(str::to_string))
        .collect()
}

fn opened(events: &[AgentEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ExternalSession { agent, session_id } => {
                Some(format!("{agent}:{session_id}"))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn an_agent_that_resumes_takes_its_own_session_up_again() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = session_agent(
        dir.path(),
        json!({ "loadSession": true, "sessionCapabilities": { "resume": {} } }),
        false,
    )
    .resume(old_session("fake"))
    .history(earlier())
    .start();
    let (events, prompt) = run_prompt(&runtime, &seen, "next");
    assert_eq!(
        methods(&seen),
        ["initialize", "session/resume", "session/prompt"]
    );
    let resumed = seen_where(&seen, |m| m["method"] == "session/resume").remove(0);
    assert_eq!(resumed["params"]["sessionId"], "old");
    assert_eq!(resumed["params"]["cwd"], json!(dir.path()));
    // The prompt goes to the resumed session, alone: the agent knows the rest.
    let sent = seen_where(&seen, |m| m["method"] == "session/prompt").remove(0);
    assert_eq!(sent["params"]["sessionId"], "old");
    assert_eq!(prompt, [json!({ "type": "text", "text": "next" })]);
    assert!(opened(&events).is_empty(), "nothing new to record");
}

#[test]
fn a_loaded_session_replays_nothing_into_the_panel() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } =
        session_agent(dir.path(), json!({ "loadSession": true }), false)
            .resume(old_session("fake"))
            .history(earlier())
            .start();
    let (events, prompt) = run_prompt(&runtime, &seen, "next");
    assert_eq!(
        methods(&seen),
        ["initialize", "session/load", "session/prompt"]
    );
    assert_eq!(prompt.len(), 1);
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::MessageUpdate(StreamEvent::TextDelta(delta)) => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        text, "ok",
        "the replay must not reach the panel: {events:?}"
    );
    assert!(!events
        .iter()
        .any(|e| matches!(e, AgentEvent::ToolExecutionStart { .. })));
}

/// A fork's copy of the session the source ran in as `fake`, and the
/// receiver its `fork` call waits on.
fn fork_of_old(agent: &str) -> (Option<ForkSource>, std::sync::mpsc::Receiver<()>) {
    let (opened, wait) = std::sync::mpsc::channel();
    let source = ForkSource {
        session: old_session(agent).unwrap(),
        opened: Some(opened),
    };
    (Some(source), wait)
}

#[test]
fn a_forks_copy_branches_off_the_sources_session_and_is_told_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (fork, wait) = fork_of_old("fake");
    let Running { runtime, seen, .. } = session_agent(
        dir.path(),
        json!({ "sessionCapabilities": { "fork": {}, "resume": {} } }),
        false,
    )
    .history(earlier())
    .setup(|setup| setup.fork = fork)
    .start();
    let (events, prompt) = run_prompt(&runtime, &seen, "next");
    assert_eq!(
        methods(&seen),
        ["initialize", "session/fork", "session/prompt"]
    );
    let branched = seen_where(&seen, |m| m["method"] == "session/fork").remove(0);
    assert_eq!(branched["params"]["sessionId"], "old");
    assert_eq!(branched["params"]["cwd"], json!(dir.path()));
    // The branch is the copy's own, recorded for a reopen to resume, and
    // holds the conversation: the request goes alone.
    assert_eq!(opened(&events), ["fake:branch"]);
    let sent = seen_where(&seen, |m| m["method"] == "session/prompt").remove(0);
    assert_eq!(sent["params"]["sessionId"], "branch");
    assert_eq!(prompt, [json!({ "type": "text", "text": "next" })]);
    // Whoever waited for the branch is let go.
    assert_eq!(
        wait.recv_timeout(Duration::from_secs(5)),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
    );
}

#[test]
fn a_forks_copy_that_cannot_branch_is_told_the_conversation() {
    // The agent forks no session; it lost the source's; the source ran
    // another agent.
    for (caps, forgotten, agent) in [
        (json!({}), false, "fake"),
        (
            json!({ "sessionCapabilities": { "fork": {} } }),
            true,
            "fake",
        ),
        (
            json!({ "sessionCapabilities": { "fork": {} } }),
            false,
            "other",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (fork, wait) = fork_of_old(agent);
        let Running { runtime, seen, .. } = session_agent(dir.path(), caps.clone(), forgotten)
            .history(earlier())
            .setup(|setup| setup.fork = fork)
            .start();
        let (events, prompt) = run_prompt(&runtime, &seen, "next");
        assert_eq!(
            opened(&events),
            ["fake:fresh"],
            "{caps} {forgotten} {agent}"
        );
        assert_eq!(prompt.len(), 2, "told the conversation first: {prompt:?}");
        assert!(prompt[0]["text"]
            .as_str()
            .unwrap()
            .contains("earlier request"));
        assert!(wait.recv_timeout(Duration::from_secs(5)).is_err());
    }
}

#[test]
fn a_new_session_is_recorded_and_told_a_recap_once() {
    let dir = tempfile::tempdir().unwrap();
    // No way to resume: the agent advertises none.
    let Running { runtime, seen, .. } = session_agent(dir.path(), json!({}), false)
        .resume(old_session("fake"))
        .history(earlier())
        .start();
    let (events, prompt) = run_prompt(&runtime, &seen, "next");
    assert_eq!(
        methods(&seen),
        ["initialize", "session/new", "session/prompt"]
    );
    assert_eq!(opened(&events), ["fake:fresh"]);
    assert_eq!(prompt.len(), 2);
    let recap = prompt[0]["text"].as_str().unwrap();
    assert!(recap.contains("earlier request") && recap.contains("earlier answer"));
    assert_eq!(prompt[1]["text"], "next");
    // The recap is not part of what the panel logs as the request.
    let logged = events.iter().find_map(|e| match e {
        AgentEvent::MessageEnd(Message::User(user)) => Some(user.plain_text()),
        _ => None,
    });
    assert_eq!(logged.as_deref(), Some("next"));

    seen.lock().unwrap().clear();
    let (_, prompt) = run_prompt(&runtime, &seen, "again");
    assert_eq!(prompt, [json!({ "type": "text", "text": "again" })]);
}

#[test]
fn a_new_session_is_recorded_only_with_its_first_request() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = session_agent(dir.path(), json!({}), false).start();
    // Opened at start, before any request: the agent keeps nothing of it
    // yet, so a log naming it could not resume it.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut events = Vec::new();
    while !methods(&seen).contains(&"session/new".to_string()) {
        assert!(Instant::now() < deadline, "no session opened");
        events.extend(runtime.drain());
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(50));
    events.extend(runtime.drain());
    assert!(opened(&events).is_empty(), "recorded too early: {events:?}");
    let (events, _) = run_prompt(&runtime, &seen, "first");
    assert_eq!(opened(&events), ["fake:fresh"]);
}

#[test]
fn a_session_the_agent_lost_or_never_had_starts_anew_with_the_recap() {
    for (forgotten, resume) in [(true, old_session("fake")), (false, old_session("other"))] {
        let dir = tempfile::tempdir().unwrap();
        let Running { runtime, seen, .. } = session_agent(
            dir.path(),
            json!({ "sessionCapabilities": { "resume": {} } }),
            forgotten,
        )
        .resume(resume)
        .history(earlier())
        .start();
        let (events, prompt) = run_prompt(&runtime, &seen, "next");
        assert!(methods(&seen).contains(&"session/new".to_string()));
        assert_eq!(
            methods(&seen).contains(&"session/resume".to_string()),
            forgotten,
            "another agent's session is never asked for"
        );
        assert_eq!(opened(&events), ["fake:fresh"]);
        assert_eq!(prompt.len(), 2);
    }
}

#[test]
fn with_its_window_known_a_new_session_is_told_the_whole_record() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = session_agent(dir.path(), json!({}), false)
        .history(earlier())
        .start();
    // Remembered from an earlier run of the agent on this model.
    let windows = dir.path().join("acp-windows.json");
    windows::remember(
        &windows,
        &windows::key(AcpFlavor::Generic, "fake", "default"),
        200_000,
    );
    runtime.shared.windows.set(windows).unwrap();
    let (_, prompt) = run_prompt(&runtime, &seen, "next");
    let told = prompt[0]["text"].as_str().unwrap();
    assert!(told.contains("follows as a record"), "{told}");
    assert!(told.contains("<user>\nearlier request\n</user>"));
    assert!(told.contains("<assistant>\nearlier answer\n</assistant>"));
    assert_eq!(prompt[1]["text"], "next");
}

#[test]
fn a_fresh_conversation_gets_no_recap() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = session_agent(dir.path(), json!({}), false).start();
    let (events, prompt) = run_prompt(&runtime, &seen, "first");
    assert_eq!(opened(&events), ["fake:fresh"]);
    assert_eq!(prompt, [json!({ "type": "text", "text": "first" })]);
}

#[test]
fn a_resumed_claude_code_session_from_a_log_with_plan_mode_is_told_it_is_off() {
    let plan = PlanPrompt::default();
    let caps = json!({ "sessionCapabilities": { "resume": {} } });
    for (plan_seen, forgotten, told) in [
        (true, false, true),
        // A log without plan mode, or a session gone and opened anew with a
        // recap: nothing to take back.
        (false, false, false),
        (true, true, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let Running { runtime, seen, .. } = session_agent(dir.path(), caps.clone(), forgotten)
            .resume(old_session("fake"))
            .history(earlier())
            .flavor(AcpFlavor::ClaudeCode)
            .setup(|setup| setup.plan_seen = plan_seen)
            .start();
        let (_, prompt) = run_prompt(&runtime, &seen, "next");
        let leaves = prompt
            .iter()
            .any(|block| block["text"].as_str().unwrap().contains(&plan.leave));
        assert_eq!(leaves, told, "{plan_seen} {forgotten}: {prompt:?}");
    }
}
