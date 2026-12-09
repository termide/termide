//! Side requests: the goal judge and the handoff.

use super::*;

/// An agent that forks and closes sessions when `forks` says so, and
/// answers every prompt with `answer`, streamed in the prompt's session.
fn side_agent(dir: &Path, forks: bool, answer: &'static str) -> Running {
    let sessions = if forks {
        json!({ "fork": {}, "close": {} })
    } else {
        json!({})
    };
    let agent = FakeAgent::new(dir)
        .capabilities(json!({ "sessionCapabilities": sessions }))
        .on("session/fork", |_, _| {
            Reply::Result(json!({ "sessionId": "f1" }))
        })
        .on("session/prompt", move |peer, message| {
            peer.out
                .chunk(message["params"]["sessionId"].clone(), answer);
            Reply::Result(json!({ "stopReason": "end_turn" }))
        })
        .start();
    wait_until(&agent.runtime, "the session opening", |runtime| {
        runtime.shared.session_id().is_ok()
    });
    agent
}

#[test]
fn the_goal_judge_asks_a_fork_of_the_session_and_closes_it() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = side_agent(dir.path(), true, "DONE\nthe tests pass");
    runtime.judge("make the tests pass".into()).unwrap();
    let events = events_until(&runtime, |e| matches!(e, AgentEvent::GoalJudged { .. }));
    assert!(events.contains(&AgentEvent::GoalJudged {
        outcome: termide_agent_core::GoalOutcome::Done,
        reason: "the tests pass".into(),
        reply: "DONE\nthe tests pass".into(),
    }));
    // Nothing of it reached the transcript.
    assert!(!events
        .iter()
        .any(|e| matches!(e, AgentEvent::MessageEnd(_))));
    let prompt = seen_where(&seen, |m| m["method"] == "session/prompt").remove(0);
    assert_eq!(prompt["params"]["sessionId"], "f1");
    let text = prompt["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(text.contains("make the tests pass"), "{text}");
    let close = seen_where(&seen, |m| m["method"] == "session/close").remove(0);
    assert_eq!(close["params"]["sessionId"], "f1");
    assert!(!runtime.is_busy());
}

#[test]
fn a_handoff_without_a_fork_is_a_turn_kept_from_the_panel() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = side_agent(dir.path(), false, "The brief.");
    runtime.handoff().unwrap();
    let events = events_until(&runtime, |e| matches!(e, AgentEvent::Handoff { .. }));
    assert!(events.contains(&AgentEvent::Handoff {
        brief: Ok("The brief.".into())
    }));
    assert!(!events
        .iter()
        .any(|e| matches!(e, AgentEvent::MessageEnd(_))));
    let prompt = seen_where(&seen, |m| m["method"] == "session/prompt").remove(0);
    assert_eq!(prompt["params"]["sessionId"], "s1");
    assert!(prompt["params"]["prompt"][0]["text"]
        .as_str()
        .unwrap()
        .ends_with(&HandoffPrompt::default().request));
    assert!(!seen
        .lock()
        .unwrap()
        .iter()
        .any(|m| m["method"] == "session/fork"));
    // The session is free again for the next request.
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.is_busy() {
        assert!(Instant::now() < deadline, "still busy");
        std::thread::sleep(Duration::from_millis(5));
    }
}
