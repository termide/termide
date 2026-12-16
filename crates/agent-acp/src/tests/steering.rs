//! Messages typed while the agent works: steered into its turn or queued
//! for the next.

use super::*;

/// An agent that steers: its turn for "first" streams a word, then waits
/// for a `_session/steering` request, answers it `outcome`, streams
/// another word and ends. Every prompt's text is recorded. With
/// `"injected, call dropped"` it starts a call after the word and, the
/// message taken, goes on without ever answering it, as Claude Code
/// does with a call it was streaming.
fn steering_agent(dir: &Path, outcome: &'static str) -> Running {
    FakeAgent::new(dir)
        .on("initialize", |_, _| {
            Reply::Result(json!({ "protocolVersion": 1, "agentCapabilities": {},
                "_meta": { "steering": { "supported": true } } }))
        })
        .on("session/prompt", move |peer, message| {
            let out = peer.out.clone();
            if message["params"]["prompt"][0]["text"] != "first" {
                out.chunk("s1", "later");
                return Reply::Result(json!({ "stopReason": "end_turn" }));
            }
            out.chunk("s1", "working");
            if outcome == "injected, call dropped" {
                out.update(
                    "s1",
                    json!({ "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "comment", "kind": "other", "status": "in_progress", "rawInput": { "issue": "X-1" } }),
                );
            }
            let Some(steer) = peer.wait_for(|m| m["method"] == "_session/steering") else {
                return Reply::Hangup;
            };
            if outcome == "hangup" {
                Reply::Hangup
            } else if outcome.starts_with("injected") {
                out.reply(&steer["id"], json!({ "outcome": "injected" }));
                out.chunk("s1", "noted");
                Reply::Result(json!({ "stopReason": "end_turn" }))
            } else {
                // The turn is over before the message could join it.
                out.reply(&message["id"], json!({ "stopReason": "end_turn" }));
                out.reply(
                    &steer["id"],
                    json!({ "outcome": outcome, "reason": "noRunningTurn" }),
                );
                Reply::Later
            }
        })
        .start()
}

/// Run "first", steer "more" once the turn streams, and collect the
/// events until the run ends.
fn steer_into_first(runtime: &AcpRuntime) -> Vec<AgentEvent> {
    runtime.prompt(UserMessage::text("first")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut events = Vec::new();
    let mut steered = false;
    loop {
        events.extend(runtime.drain());
        let streaming = events.iter().any(
            |e| matches!(e, AgentEvent::MessageUpdate(StreamEvent::TextDelta(t)) if t == "working"),
        );
        if streaming && !steered {
            runtime.steer(UserMessage::text("more"));
            steered = true;
        }
        if steered
            && events
                .iter()
                .filter(|e| matches!(e, AgentEvent::AgentEnd))
                .count()
                >= 1
        {
            return events;
        }
        assert!(Instant::now() < deadline, "no end: {events:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_message_typed_during_a_turn_joins_it_when_the_agent_steers() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = steering_agent(dir.path(), "injected");
    let events = steer_into_first(&runtime);
    assert_eq!(
        logged(&events),
        [
            "user:first",
            "assistant:working",
            "user:more",
            "assistant:noted"
        ]
    );
    let steering = seen_where(&seen, |m| m["method"] == "_session/steering");
    assert_eq!(steering[0]["params"]["prompt"][0]["text"], "more");
    assert_eq!(
        steering[0]["params"]["_meta"]["steering"]["idleBehavior"],
        "promptRequired"
    );
    // It went into the turn, not as a turn of its own.
    let prompts = seen_where(&seen, |m| m["method"] == "session/prompt");
    assert_eq!(prompts.len(), 1);
    assert_eq!(runtime.queue_lens(), (0, 0));
}

/// A call the agent drops when the message comes in, never answered,
/// does not hold the message back to the turn's end: it is logged
/// before the answer to it, and stays in the queue strip until then.
#[test]
fn a_message_taken_past_a_dropped_call_is_logged_before_its_answer() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = steering_agent(dir.path(), "injected, call dropped");
    let events = steer_into_first(&runtime);
    let logged: Vec<String> = logged(&events)
        .into_iter()
        .filter(|m| m != "assistant:")
        .collect();
    assert_eq!(
        logged,
        [
            "user:first",
            "assistant:working",
            "user:more",
            "assistant:noted"
        ]
    );
    let dropped = events.iter().find_map(|e| match e {
        AgentEvent::MessageEnd(Message::ToolResult(r)) if r.tool_call_id == "t1" => Some(r),
        _ => None,
    });
    assert!(dropped.is_some_and(|r| r.is_error), "{events:?}");
    // The strip never empties while "more" is out of sight.
    let shown = events
        .iter()
        .position(
            |e| matches!(e, AgentEvent::MessageEnd(Message::User(u)) if u.plain_text() == "more"),
        )
        .unwrap();
    let first_steer = events
        .iter()
        .position(|e| matches!(e, AgentEvent::QueueUpdate { steering: 1, .. }))
        .unwrap();
    assert!(
        !events[first_steer..shown]
            .iter()
            .any(|e| matches!(e, AgentEvent::QueueUpdate { steering: 0, .. })),
        "{events:?}"
    );
    assert_eq!(runtime.queue_lens(), (0, 0));
}

/// An agent that dies with a steered message unanswered leaves no message
/// counted as handed over: it goes back to the queue, which the panel
/// takes back from the stopped agent.
#[test]
fn a_message_steered_into_an_agent_that_dies_is_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = steering_agent(dir.path(), "hangup");
    let events = steer_into_first(&runtime);
    assert!(runtime.shared.steering_out.lock().unwrap().is_empty());
    assert_eq!(runtime.shared.in_flight(), 0);
    assert!(runtime.has_stopped());
    assert_eq!(runtime.queue_lens(), (1, 0), "{events:?}");
    let taken: Vec<String> = runtime
        .take_queued()
        .iter()
        .map(UserMessage::plain_text)
        .collect();
    assert_eq!(taken, ["more"]);
    assert_eq!(runtime.queue_lens(), (0, 0));
    assert_eq!(
        seen_where(&seen, |m| m["method"] == "session/prompt").len(),
        1
    );
}

/// Messages queued for an agent that takes no steering stay queued when
/// it dies mid-turn: none goes as a turn that cannot go, and the panel
/// takes them all back, in the order they were sent.
#[test]
fn messages_queued_for_an_agent_that_dies_are_given_back() {
    let dir = tempfile::tempdir().unwrap();
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let Running { runtime, seen, .. } = FakeAgent::new(dir.path())
        .on("session/prompt", move |peer, _| {
            peer.out.chunk("s1", "working");
            let _ = gate.recv();
            Reply::Hangup
        })
        .start();
    runtime.prompt(UserMessage::text("first")).unwrap();
    let mut events = events_until(
        &runtime,
        |e| matches!(e, AgentEvent::MessageUpdate(StreamEvent::TextDelta(t)) if t == "working"),
    );
    runtime.steer(UserMessage::text("more"));
    runtime.steer(UserMessage::text("again"));
    go.send(()).unwrap();
    events.extend(events_until(&runtime, |e| {
        matches!(e, AgentEvent::AgentEnd)
    }));
    let users: Vec<String> = logged(&events)
        .into_iter()
        .filter(|m| m.starts_with("user:"))
        .collect();
    assert_eq!(users, ["user:first"], "{events:?}");
    assert!(runtime.has_stopped());
    assert_eq!(runtime.queue_lens(), (2, 0));
    let taken: Vec<String> = runtime
        .take_queued()
        .iter()
        .map(UserMessage::plain_text)
        .collect();
    assert_eq!(taken, ["more", "again"]);
    assert_eq!(runtime.queue_lens(), (0, 0));
    assert_eq!(
        seen_where(&seen, |m| m["method"] == "session/prompt").len(),
        1
    );
}

#[test]
fn a_message_the_turn_could_not_take_goes_as_the_next_turn() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = steering_agent(dir.path(), "promptRequired");
    let mut events = steer_into_first(&runtime);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !logged(&events).contains(&"assistant:later".to_string()) {
        assert!(Instant::now() < deadline, "no second turn: {events:?}");
        std::thread::sleep(Duration::from_millis(5));
        events.extend(runtime.drain());
    }
    assert_eq!(
        logged(&events),
        [
            "user:first",
            "assistant:working",
            "user:more",
            "assistant:later"
        ]
    );
    let prompts = seen_where(&seen, |m| {
        m["method"] == "session/prompt" && m["params"]["prompt"][0]["text"] == "more"
    });
    assert_eq!(prompts.len(), 1);
}

#[test]
fn a_message_typed_while_the_agent_compacts_joins_the_turn_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    let shared = &runtime.shared;
    let deadline = Instant::now() + Duration::from_secs(5);
    while shared.session_id().is_err() {
        assert!(Instant::now() < deadline, "no session");
        std::thread::sleep(Duration::from_millis(5));
    }
    // A turn of an agent that steers is running.
    shared.steering.store(true, Ordering::Release);
    shared.turn_running.store(true, Ordering::Release);
    shared.on_update(&json!({
        "sessionUpdate": "compaction_update", "compactionId": "c1", "status": "in_progress",
    }));
    let message = UserMessage::text("more");
    runtime.steer(message.clone());
    // Steered now, it would abort the compaction: it waits.
    assert_eq!(*shared.queue.lock().unwrap(), [message]);
    assert!(shared.steering_out.lock().unwrap().is_empty());
    shared.on_update(&json!({
        "sessionUpdate": "compaction_update", "compactionId": "c1", "status": "failed",
        "error": "aborted",
    }));
    let steering = loop {
        let steering = seen_where(&seen, |m| m["method"] == "_session/steering");
        if !steering.is_empty() {
            break steering;
        }
        assert!(Instant::now() < deadline, "the message never went");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(steering[0]["params"]["prompt"][0]["text"], "more");
}

/// A message typed while a turn runs leaves the queue strip as soon as
/// the next turn takes it, not when that turn ends.
#[test]
fn a_message_taken_by_the_next_turn_leaves_the_queue_at_once() {
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let (prompted_tx, prompted_rx) = std::sync::mpsc::channel::<()>();
    let mut prompts = 0;
    let Running {
        runtime,
        permissions,
        ..
    } = FakeAgent::new("/tmp")
        .timeout_secs(1)
        .on("session/prompt", move |_, _| {
            prompts += 1;
            if prompts == 1 {
                // The first turn runs until the test lets it end.
                prompted_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            }
            Reply::Result(json!({ "stopReason": "end_turn" }))
        })
        .start();
    runtime.prompt(UserMessage::text("first")).unwrap();
    prompted_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    runtime.steer(UserMessage::text("later"));
    release_tx.send(()).unwrap();
    let events = drain_until_end(&runtime, &permissions, PermissionAnswer::Deny);

    let taken = events
        .iter()
        .position(
            |e| matches!(e, AgentEvent::MessageEnd(Message::User(u)) if u.plain_text() == "later"),
        )
        .expect("the queued message runs as the next turn");
    let after: Vec<&AgentEvent> = events[taken..]
        .iter()
        .filter(|e| matches!(e, AgentEvent::QueueUpdate { .. } | AgentEvent::TurnEnd))
        .collect();
    assert!(
        matches!(
            after.first(),
            Some(AgentEvent::QueueUpdate {
                steering: 0,
                follow_up: 0
            })
        ),
        "the queue empties before the turn ends: {after:?}"
    );
}
