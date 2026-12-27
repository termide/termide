//! A turn stopped at a step boundary, for the session to go on elsewhere.

use super::*;

/// An agent whose first turn makes two calls together, says it streams, and
/// ends each once the test lets it; then it writes on until it is cancelled.
/// Later turns answer "carried on".
fn stepping_agent(dir: &Path) -> (Running, mpsc::Sender<()>) {
    let (go, gate) = mpsc::channel::<()>();
    let mut turns = 0;
    let running = FakeAgent::new(dir)
        .on("session/prompt", move |peer, _| {
            let out = peer.out.clone();
            turns += 1;
            if turns > 1 {
                out.chunk("s1", "carried on");
                return Reply::Result(json!({ "stopReason": "end_turn" }));
            }
            for id in ["t1", "t2"] {
                out.update(
                    "s1",
                    json!({ "sessionUpdate": "tool_call", "toolCallId": id, "title": "ls",
                        "kind": "execute", "status": "in_progress",
                        "rawInput": { "command": "ls" } }),
                );
            }
            for id in ["t1", "t2"] {
                if gate.recv().is_err() {
                    return Reply::Hangup;
                }
                out.update(
                    "s1",
                    json!({ "sessionUpdate": "tool_call_update", "toolCallId": id,
                        "status": "completed" }),
                );
            }
            out.chunk("s1", "a fragment");
            if peer.wait_for(|m| m["method"] == "session/cancel").is_none() {
                return Reply::Hangup;
            }
            Reply::Result(json!({ "stopReason": "cancelled",
                "usage": { "inputTokens": 7, "outputTokens": 3 } }))
        })
        .start();
    (running, go)
}

fn started(event: &AgentEvent) -> bool {
    matches!(event, AgentEvent::ToolExecutionStart { call } if call.id == "t2")
}

fn cancels(seen: &Seen) -> usize {
    let seen = seen.lock().unwrap();
    seen.iter()
        .filter(|m| m["method"] == "session/cancel")
        .count()
}

/// The step under way finishes: with one of its two calls still running the
/// turn is left alone, and once both have results it is cut there. The log
/// ends on the results, and what the turn spent is still counted.
#[test]
fn a_pause_cuts_the_turn_once_every_call_has_its_result() {
    let dir = tempfile::tempdir().unwrap();
    let (Running { runtime, seen, .. }, go) = stepping_agent(dir.path());
    runtime.prompt(UserMessage::text("first")).unwrap();
    let mut events = events_until(&runtime, started);
    runtime.pause();
    go.send(()).unwrap();
    events.extend(events_until(&runtime, |e| {
        matches!(e, AgentEvent::ToolExecutionEnd { .. })
    }));
    assert_eq!(cancels(&seen), 0, "a call of the step still runs");
    go.send(()).unwrap();
    events.extend(events_until(&runtime, |e| {
        matches!(e, AgentEvent::AgentEnd)
    }));
    assert!(events.contains(&AgentEvent::Paused), "{events:?}");
    assert_eq!(cancels(&seen), 1);
    let last = events.iter().rev().find_map(|e| match e {
        AgentEvent::MessageEnd(message) => Some(message),
        _ => None,
    });
    assert!(matches!(last, Some(Message::ToolResult(_))), "{last:?}");
    assert!(events.iter().any(
        |e| matches!(e, AgentEvent::Spent { by: Spender::Main, usage, .. } if usage.input == 7)
    ));
    wait_until(&runtime, "the pause", |r| !r.is_busy());

    // Not switched after all, the same session is told to go on.
    runtime.resume().unwrap();
    let events = events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    assert_eq!(logged(&events), ["assistant:carried on"]);
    let prompts = seen_where(&seen, |m| m["method"] == "session/prompt");
    assert_eq!(
        prompts[1]["params"]["prompt"][0]["text"],
        crate::pause::CARRY_ON_NOTE
    );
}

/// Messages waiting for the turn are all given back at the pause, for the
/// session to take along.
#[test]
fn a_pause_gives_back_every_message_that_waited() {
    let dir = tempfile::tempdir().unwrap();
    let (Running { runtime, .. }, go) = stepping_agent(dir.path());
    runtime.prompt(UserMessage::text("first")).unwrap();
    events_until(&runtime, started);
    runtime.steer(UserMessage::text("more"));
    runtime.pause();
    go.send(()).unwrap();
    go.send(()).unwrap();
    events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    wait_until(&runtime, "the pause", |r| !r.is_busy());
    assert_eq!(runtime.queue_lens(), (1, 0));
    let taken: Vec<String> = runtime
        .take_queued()
        .iter()
        .map(UserMessage::framed_text)
        .collect();
    assert_eq!(taken, ["more"]);
}

/// A pause withdrawn before the boundary leaves the turn alone.
#[test]
fn a_withdrawn_pause_does_not_cut_the_turn() {
    let dir = tempfile::tempdir().unwrap();
    let (Running { runtime, seen, .. }, go) = stepping_agent(dir.path());
    runtime.prompt(UserMessage::text("first")).unwrap();
    events_until(&runtime, started);
    runtime.pause();
    runtime.cancel_pause();
    go.send(()).unwrap();
    go.send(()).unwrap();
    events_until(
        &runtime,
        |e| matches!(e, AgentEvent::MessageUpdate(StreamEvent::TextDelta(t)) if t == "a fragment"),
    );
    assert_eq!(cancels(&seen), 0);
    // The user's stop is still a stop, not a pause.
    runtime.abort();
    let events = events_until(&runtime, |e| matches!(e, AgentEvent::AgentEnd));
    assert!(!events.contains(&AgentEvent::Paused));
}
