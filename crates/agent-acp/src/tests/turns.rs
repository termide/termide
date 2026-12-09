//! A turn from prompt to end: streaming, asking, editing, failing, retrying.

use super::*;

/// An agent scripted for one prompt: it thinks, speaks, edits a file
/// through our fs methods after asking for permission, speaks again and
/// ends the turn; a second prompt is cancelled.
fn fake_agent(dir: &Path) -> (AcpRuntime, Receiver<PermissionEnvelope>) {
    let cwd = dir.to_path_buf();
    let Running {
        runtime,
        permissions,
        ..
    } = FakeAgent::new(dir)
        .on("initialize", |_, message| {
            assert_eq!(
                message["params"]["clientCapabilities"]["fs"]["writeTextFile"],
                true
            );
            Reply::Result(json!({ "protocolVersion": 1, "agentCapabilities": {} }))
        })
        .on("session/new", move |_, message| {
            assert_eq!(message["params"]["cwd"], json!(cwd));
            Reply::Result(json!({ "sessionId": "s1" }))
        })
        .on("session/prompt", |peer, message| {
            if message["params"]["prompt"][0]["text"] == "second" {
                // Wait for the cancel notification, then stop.
                if peer.wait_for(|m| m["method"] == "session/cancel").is_none() {
                    return Reply::Hangup;
                }
                return Reply::Result(json!({ "stopReason": "cancelled" }));
            }
            let out = peer.out.clone();
            out.update(
                "s1",
                json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "hmm" } }),
            );
            out.chunk("s1", "Editing ");
            out.chunk("s1", "now.");
            // Ask for permission and wait for the answer.
            let Some(answer) = peer.request(
                "session/request_permission",
                json!({
                    "sessionId": "s1",
                    "toolCall": { "toolCallId": "t1", "title": "Write notes.md", "kind": "edit", "rawInput": { "path": "notes.md" } },
                    "options": [
                        { "optionId": "o-once", "name": "Allow", "kind": "allow_once" },
                        { "optionId": "o-always", "name": "Always", "kind": "allow_always" },
                        { "optionId": "o-no", "name": "Reject", "kind": "reject_once" }
                    ] }),
            ) else {
                return Reply::Hangup;
            };
            assert_eq!(answer["result"]["outcome"]["optionId"], "o-once");
            out.update(
                "s1",
                json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Write notes.md", "kind": "edit", "status": "in_progress", "rawInput": { "path": "notes.md" } }),
            );
            // Write through the client and read it back.
            let Some(written) = peer.request(
                "fs/write_text_file",
                json!({ "sessionId": "s1", "path": "notes.md", "content": "one\ntwo\nthree\n" }),
            ) else {
                return Reply::Hangup;
            };
            assert!(written.get("error").is_none(), "{written}");
            let Some(read) = peer.request(
                "fs/read_text_file",
                json!({ "sessionId": "s1", "path": "notes.md", "line": 2, "limit": 1 }),
            ) else {
                return Reply::Hangup;
            };
            assert_eq!(read["result"]["content"], "two");
            let Some(terminal) = peer.request("terminal/create", json!({})) else {
                return Reply::Hangup;
            };
            assert_eq!(terminal["error"]["code"], -32601);
            out.update(
                "s1",
                json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1", "title": "Write notes.md", "kind": "edit", "status": "completed",
                    "content": [{ "type": "diff", "path": "notes.md", "oldText": "", "newText": "one\ntwo\nthree\n" }],
                    "locations": [{ "path": "notes.md" }] }),
            );
            out.chunk("s1", "Done.");
            Reply::Result(json!({ "stopReason": "end_turn" }))
        })
        .start();
    (runtime, permissions)
}

#[test]
fn a_turn_streams_asks_edits_and_ends_like_the_native_loop() {
    let dir = tempfile::tempdir().unwrap();
    let (runtime, permissions) = fake_agent(dir.path());
    // Sent before the handshake finished: queued, then delivered.
    runtime.prompt(UserMessage::text("first")).unwrap();
    assert!(runtime.is_busy());
    assert_eq!(
        runtime.prompt(UserMessage::text("x")),
        Err(PromptError::Busy)
    );
    let events = drain_until_end(&runtime, &permissions, PermissionAnswer::AllowSession);
    assert!(!runtime.is_busy());
    // The reasoning is kept with the text it led to, for the log.
    let first = events.iter().find_map(|e| match e {
        AgentEvent::MessageEnd(Message::Assistant(a)) => Some(a),
        _ => None,
    });
    assert_eq!(
        first.map(AssistantMessage::thinking_text).as_deref(),
        Some("hmm")
    );

    let mut kinds: Vec<String> = events
        .iter()
        .map(|e| match e {
            AgentEvent::AgentStart => "start".into(),
            AgentEvent::TurnStart => "turn".into(),
            AgentEvent::MessageStart { .. } => "msg-start".into(),
            AgentEvent::MessageUpdate(StreamEvent::TextDelta(t)) => format!("text:{t}"),
            AgentEvent::MessageUpdate(StreamEvent::ThinkingDelta(_)) => "think".into(),
            AgentEvent::MessageUpdate(_) => "update".into(),
            AgentEvent::MessageEnd(Message::User(u)) => format!("user:{}", u.plain_text()),
            AgentEvent::MessageEnd(Message::Assistant(a)) => {
                let calls: Vec<&str> = a.tool_calls().map(|c| c.name.as_str()).collect();
                if calls.is_empty() {
                    format!("assistant:{}:{:?}", a.plain_text(), a.stop_reason)
                } else {
                    format!("calls:{}", calls.join(","))
                }
            }
            AgentEvent::MessageEnd(Message::ToolResult(r)) => format!("result:{}", r.tool_name),
            AgentEvent::ToolExecutionStart { call } => {
                format!("tool-start:{}:{}", call.name, call.arguments["title"])
            }
            AgentEvent::ToolExecutionUpdate { .. } => "tool-update".into(),
            AgentEvent::ToolExecutionEnd { result } => format!(
                "tool-end:{}:{}",
                result.tool_name,
                result
                    .details
                    .as_ref()
                    .map(|d| d["path"].as_str().unwrap_or("").ends_with("notes.md"))
                    .unwrap_or(false)
            ),
            AgentEvent::TurnEnd => "turn-end".into(),
            AgentEvent::QueueUpdate { .. } => "queue".into(),
            AgentEvent::AgentEnd => "end".into(),
            AgentEvent::ExternalSession { session_id, .. } => format!("session:{session_id}"),
            _ => "other".into(),
        })
        .collect();
    // The handshake runs on its own thread, so where the session it
    // opened is reported among the turn's first events is not fixed.
    let opened = kinds.iter().position(|k| k == "session:s1");
    assert!(opened.is_some(), "the new session is reported: {kinds:?}");
    kinds.remove(opened.unwrap());
    assert_eq!(
        kinds,
        [
            "start",
            "turn",
            "user:first",
            "queue",
            "msg-start",
            "think",
            "text:Editing ",
            "text:now.",
            "assistant:Editing now.:ToolUse",
            "tool-start:edit:\"Write notes.md\"",
            "tool-start:write:null",
            "tool-end:write:true",
            "tool-end:edit:true",
            // The agent's call reaches the log as the built-in loop's
            // would; the client-side write it made is not a call of its.
            "calls:edit",
            "result:edit",
            "msg-start",
            "text:Done.",
            "assistant:Done.:Stop",
            "turn-end",
            "queue",
            "end"
        ]
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).unwrap(),
        "one\ntwo\nthree\n"
    );
    assert_eq!(
        runtime.update(Box::new(|_| {})),
        Err(PromptError::Unsupported)
    );

    // The second prompt is cancelled through session/cancel.
    runtime.prompt(UserMessage::text("second")).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    runtime.steer(UserMessage::text("later"));
    assert_eq!(runtime.queue_lens(), (1, 0));
    runtime.abort();
    let events = drain_until_end(&runtime, &permissions, PermissionAnswer::Deny);
    assert!(events.iter().any(|e| matches!(e, AgentEvent::MessageEnd(Message::Assistant(a)) if a.stop_reason == StopReason::Aborted)));
    // An abort drops what was steered.
    assert_eq!(runtime.queue_lens(), (0, 0));
}

/// A refusal with no text before it, and a turn the agent's request limit
/// cut off, each end as an error that says so; an ordinary end does not.
#[test]
fn a_refused_or_request_limited_turn_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::Generic).start();
    let ending = |text: &str| -> Option<AssistantMessage> {
        runtime.prompt(UserMessage::text(text)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut events = Vec::new();
        while !events.iter().any(|e| matches!(e, AgentEvent::AgentEnd)) {
            assert!(Instant::now() < deadline, "the turn never ended");
            events.extend(runtime.drain());
            std::thread::sleep(Duration::from_millis(5));
        }
        events.into_iter().find_map(|event| match event {
            AgentEvent::MessageEnd(Message::Assistant(message)) => Some(message),
            _ => None,
        })
    };
    let refused = ending("stop:refusal").expect("a refusal leaves a message");
    assert_eq!(refused.stop_reason, StopReason::Error);
    assert!(refused
        .error_message
        .as_deref()
        .is_some_and(|text| text.contains("declined")));
    let limited = ending("stop:max_turn_requests").expect("the limit leaves a message");
    assert_eq!(limited.stop_reason, StopReason::Error);
    assert!(limited
        .error_message
        .as_deref()
        .is_some_and(|text| text.contains("max_turn_requests")));
    assert!(ending("stop:end_turn").is_none());
}

/// A usage limit is classified from the error's `errorKind` and text, its
/// reset taken from the `_claude/rateLimit` Claude Code reported; a retry
/// sends the failed turn's blocks again and logs no new message.
#[test]
fn a_limited_turn_is_classified_and_retried_as_it_was() {
    let mut prompted = 0;
    let Running {
        runtime,
        seen,
        permissions,
    } = FakeAgent::new("/tmp")
        .timeout_secs(1)
        .on("session/prompt", move |peer, _| {
            prompted += 1;
            if prompted > 1 {
                return Reply::Result(json!({ "stopReason": "end_turn" }));
            }
            peer.out.update(
                "s1",
                json!({ "sessionUpdate": "usage_update", "used": 10, "size": 100,
                    "_meta": { "_claude/rateLimit": { "status": "rejected", "resetsAt": 1_900_000_000u64 } } }),
            );
            Reply::Error(json!({ "code": -32603,
                "message": "Internal error: You've hit your session limit · resets 9:50pm (Europe/Samara)",
                "data": { "errorKind": "rate_limit" } }))
        })
        .start();
    runtime.prompt(UserMessage::text("do it")).unwrap();
    let events = drain_until_end(&runtime, &permissions, PermissionAnswer::Deny);
    let failure = events
        .iter()
        .find_map(|e| match e {
            AgentEvent::MessageEnd(Message::Assistant(a)) => a.failure,
            _ => None,
        })
        .expect("the failure is classified");
    assert_eq!(failure.kind, FailureKind::QuotaExhausted);
    assert_eq!(failure.resets_at, Some(1_900_000_000));

    runtime.retry().unwrap();
    let events = drain_until_end(&runtime, &permissions, PermissionAnswer::Deny);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::MessageEnd(Message::User(_)))),
        "a retry logs no new message: {events:?}"
    );
    let prompts: Vec<Value> = seen_where(&seen, |m| m["method"] == "session/prompt")
        .into_iter()
        .map(|m| m["params"]["prompt"].clone())
        .collect();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[0], prompts[1]);
}
