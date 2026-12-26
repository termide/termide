//! The agent working by itself after its turn, as Claude Code does.

use super::*;

/// An agent that answers a prompt at once and then, like Claude Code
/// when a task it moved to the background finishes, goes on by itself:
/// `after` is streamed a moment after the turn's answer, as no turn's.
fn self_starting_agent(dir: &Path, after: &'static str) -> AcpRuntime {
    let mut first = true;
    let runtime = FakeAgent::new(dir)
        .on("session/prompt", move |peer, message| {
            let text = message["params"]["prompt"][0]["text"]
                .as_str()
                .unwrap_or("");
            peer.out.chunk("s1", &format!("re:{text}"));
            if std::mem::take(&mut first) {
                let later = peer.out.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(150));
                    later.chunk("s1", after);
                });
            }
            Reply::Result(json!({ "stopReason": "end_turn" }))
        })
        .start()
        .runtime;
    runtime
        .shared
        .quiet_after_text_ms
        .store(300, Ordering::Release);
    runtime.shared.quiet_ms.store(300, Ordering::Release);
    runtime
}

#[test]
fn an_agent_going_on_after_its_turn_is_a_run_until_it_falls_quiet() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = self_starting_agent(dir.path(), "background done");
    runtime.prompt(UserMessage::text("first")).unwrap();
    let mut events = events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    // The agent's own output opens a run: the panel is busy meanwhile.
    events.extend(events_until(&runtime, |e| {
        matches!(e, AgentEvent::AgentStart)
    }));
    assert!(runtime.is_busy());
    events.extend(events_until(&runtime, |e| {
        matches!(e, AgentEvent::AgentEnd)
    }));
    let ends = |events: &[AgentEvent]| {
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::AgentEnd))
            .count()
    };
    // Two runs: the turn and the agent's own, each closed.
    assert_eq!(ends(&events), 2, "{events:?}");
    assert!(!runtime.is_busy());
    assert_eq!(
        logged(&events),
        [
            "user:first",
            "assistant:re:first",
            "assistant:background done"
        ]
    );
}

/// Runs until `release` is set or the call is cancelled.
struct Held(Arc<AtomicBool>);

impl termide_agent_core::Tool for Held {
    fn name(&self) -> &str {
        "held"
    }
    fn description(&self) -> &str {
        "Run until released"
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object" })
    }
    fn execute(
        &self,
        call: &ToolCall,
        _ctx: &ToolContext,
        _on_update: &mut dyn FnMut(termide_agent_core::ToolUpdate),
        cancel: &CancelToken,
    ) -> ToolResultMessage {
        while !self.0.load(Ordering::Acquire) && !cancel.is_cancelled() {
            std::thread::sleep(Duration::from_millis(5));
        }
        ToolResultMessage::text(call, "done")
    }
}

/// Claude Code closes a call it moves to the background, but termide's
/// MCP server still runs it: the run lasts until it ends.
#[test]
fn a_call_termide_still_runs_keeps_the_agents_run_on() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = self_starting_agent(dir.path(), "noted");
    let release = Arc::new(AtomicBool::new(false));
    let mut tools = termide_agent_core::ToolRegistry::new();
    tools.insert(Arc::new(Held(Arc::clone(&release))));
    let server = McpServer::start(
        tools,
        Box::new(termide_agent_core::NoHooks),
        ToolContext::new(PathBuf::new()),
    )
    .unwrap();
    let (url, auth) = (server.url(), format!("Bearer {}", server.token()));
    *runtime.shared.mcp_server.lock().unwrap() = Some(server);
    let call = std::thread::spawn(move || {
        post_mcp(
            &url,
            &auth,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                         "params": { "name": "held", "arguments": {} } }),
        )
    });
    while !runtime.shared.serving_call() {
        std::thread::sleep(Duration::from_millis(5));
    }
    runtime.prompt(UserMessage::text("first")).unwrap();
    events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    // Well past the quiet that would end it, the call holds the run.
    std::thread::sleep(Duration::from_millis(1000));
    assert!(runtime.is_busy());
    assert!(!runtime
        .drain()
        .iter()
        .any(|e| matches!(e, AgentEvent::AgentEnd)));
    // Claude Code closes the call it moved to the background; termide
    // still runs it, so it is the panel's to show.
    runtime.shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "other",
        "status": "pending", "title": "mcp__termide__held", "rawInput": {},
    }));
    runtime.shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
        "content": [{ "type": "content", "content": { "type": "text", "text": "moved" } }],
    }));
    let background = runtime.background_calls();
    assert_eq!(background.len(), 1, "{background:?}");
    assert_eq!(background[0].call.id, "t1");
    assert_eq!(background[0].call.name, "held");
    // Its row's stop reaches it, by the block's id.
    assert!(!runtime.stop_background_call("t2"));
    assert!(runtime.stop_background_call("t1"));
    call.join().unwrap();
    assert!(!release.load(Ordering::Acquire), "stopped, not released");
    assert!(runtime.background_calls().is_empty());
    events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    assert!(!runtime.is_busy());
}

#[test]
fn a_message_typed_while_the_agent_works_by_itself_goes_as_a_turn() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = self_starting_agent(dir.path(), "working");
    runtime
        .shared
        .quiet_after_text_ms
        .store(60_000, Ordering::Release);
    runtime.prompt(UserMessage::text("first")).unwrap();
    let mut events = events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    events.extend(events_until(
        &runtime,
        |e| matches!(e, AgentEvent::MessageUpdate(StreamEvent::TextDelta(t)) if t == "working"),
    ));
    assert!(runtime.is_busy());
    // The panel steers while busy; the agent's run gives way to a turn.
    runtime.steer(UserMessage::text("next"));
    events.extend(events_until(&runtime, |e| {
        matches!(e, AgentEvent::AgentEnd)
    }));
    assert_eq!(
        logged(&events),
        [
            "user:first",
            "assistant:re:first",
            "assistant:working",
            "user:next",
            "assistant:re:next"
        ]
    );
    assert!(!runtime.is_busy());
}

#[test]
fn stopping_the_agent_working_by_itself_ends_its_run() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = self_starting_agent(dir.path(), "working");
    runtime
        .shared
        .quiet_after_text_ms
        .store(60_000, Ordering::Release);
    runtime.prompt(UserMessage::text("first")).unwrap();
    events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    events_until(&runtime, |e| matches!(e, AgentEvent::AgentStart));
    runtime.abort();
    events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    assert!(!runtime.is_busy());
}

/// A failed turn's retry does not wait for the agent's own run to end: a
/// command it left running would put it off for as long as it lasts.
#[test]
fn a_retry_takes_over_from_the_agent_working_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let mut prompted = 0;
    let Running { runtime, seen, .. } = FakeAgent::new(dir.path())
        .on("session/prompt", move |peer, _| {
            prompted += 1;
            if prompted > 1 {
                peer.out.chunk("s1", "done");
                return Reply::Result(json!({ "stopReason": "end_turn" }));
            }
            let later = peer.out.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                later.chunk("s1", "working");
            });
            Reply::Error(json!({ "code": -32603, "message": "overloaded" }))
        })
        .start();
    runtime
        .shared
        .quiet_after_text_ms
        .store(60_000, Ordering::Release);
    runtime.prompt(UserMessage::text("first")).unwrap();
    events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    events_until(
        &runtime,
        |e| matches!(e, AgentEvent::MessageUpdate(StreamEvent::TextDelta(t)) if t == "working"),
    );
    assert!(runtime.is_busy() && runtime.works_by_itself());

    runtime.retry().unwrap();
    let events = events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    assert_eq!(logged(&events), ["assistant:working", "assistant:done"]);
    assert_eq!(
        seen_where(&seen, |m| m["method"] == "session/prompt").len(),
        2
    );
}
