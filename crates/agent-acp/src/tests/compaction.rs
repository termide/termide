//! The agent compacting its context, as it reaches the panel.

use super::*;

#[test]
fn the_agents_own_compaction_reaches_the_panel_as_a_compaction() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    // Asked for, so the agent does not stand a tool call in for it.
    let init = seen_where(&seen, |m| m["method"] == "initialize").remove(0);
    assert_eq!(
        init["params"]["clientCapabilities"]["session"]["compaction"],
        json!({})
    );
    let shared = &runtime.shared;
    runtime.drain();
    shared.on_update(&json!({ "sessionUpdate": "usage_update", "used": 230_000, "size": 262_144 }));
    shared.on_update(&json!({
        "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Reading." },
    }));
    // As Claude Code goes about it: the start, the summary streamed,
    // the end with the summary whole, and the end again.
    shared.on_update(&json!({
        "sessionUpdate": "compaction_update", "compactionId": "c1", "status": "in_progress",
    }));
    shared.on_update(&json!({
        "sessionUpdate": "compaction_summary_chunk", "compactionId": "c1",
        "content": { "type": "text", "text": "## Kept" },
    }));
    let summary = "## Kept\nThe user wants the parser fixed.";
    let end = json!({
        "sessionUpdate": "compaction_update", "compactionId": "c1", "status": "completed",
        "summary": [{ "type": "text", "text": summary }],
    });
    shared.on_update(&end);
    shared.on_update(&json!({
        "sessionUpdate": "compaction_update", "compactionId": "c1", "status": "completed",
    }));
    let events = runtime.drain();
    let at = |pick: &dyn Fn(&AgentEvent) -> bool| events.iter().position(pick);
    let text_end = at(&|e| matches!(e, AgentEvent::MessageEnd(_))).expect("text closed");
    let start = at(&|e| {
        matches!(
            e,
            AgentEvent::CompactionStart {
                reason: CompactionReason::Threshold,
                prompt_tokens: 230_000
            }
        )
    })
    .expect("compaction starts");
    assert!(text_end < start, "{events:?}");
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::CompactionUpdate(StreamEvent::TextDelta(text)) if text == "## Kept"
    )));
    let ended: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Compacted {
                summary,
                kept,
                tokens_before,
                ..
            } => Some((summary.as_str(), *kept, *tokens_before)),
            _ => None,
        })
        .collect();
    assert_eq!(ended, [(summary, 0, 230_000)], "{events:?}");
    // No tool call stands for it.
    assert!(!events
        .iter()
        .any(|e| matches!(e, AgentEvent::ToolExecutionStart { .. })));
}

#[test]
fn an_interrupted_compaction_of_the_agent_ends_as_failed() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    let shared = &runtime.shared;
    runtime.drain();
    // Reported only at its end, as a runtime with no start may.
    shared.on_update(&json!({
        "sessionUpdate": "compaction_update", "compactionId": "c2", "status": "cancelled",
    }));
    shared.on_update(&json!({
        "sessionUpdate": "compaction_update", "compactionId": "c3", "status": "failed",
        "error": "aborted",
    }));
    let failed: Vec<String> = runtime
        .drain()
        .into_iter()
        .filter_map(|e| match e {
            AgentEvent::CompactionFailed { error, .. } => Some(error),
            AgentEvent::Compacted { .. } => panic!("nothing was compacted"),
            _ => None,
        })
        .collect();
    assert_eq!(failed, ["cancelled", "aborted"]);
}

#[test]
fn an_adapters_made_up_compact_call_reaches_the_panel_as_a_compaction() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    let shared = &runtime.shared;
    runtime.drain();
    shared.on_update(&json!({ "sessionUpdate": "usage_update", "used": 150_000, "size": 200_000 }));
    // As an adapter without the compaction capability reports it: a
    // call of kind think, its start, a heartbeat and its end.
    let meta = json!({ "claudeCode": { "toolName": "compact" } });
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "Compact conversation",
        "kind": "think", "status": "in_progress", "_meta": meta,
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "in_progress",
        "_meta": meta,
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "rawOutput": { "trigger": "automatic", "preTokens": 160_000, "postTokens": 9_000 },
        "_meta": meta,
    }));
    // The same call failing, reported only at its end.
    shared.on_update(&json!({
            "sessionUpdate": "tool_call", "toolCallId": "c2", "title": "Compact conversation",
            "kind": "think", "status": "failed",
            "content": [{ "type": "content", "content": { "type": "text", "text": "Compaction failed: aborted" } }],
            "_meta": meta,
        }));
    let events = runtime.drain();
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentEvent::CompactionStart {
                prompt_tokens: 150_000,
                ..
            }
        )),
        "{events:?}"
    );
    // No summary: the panel logs no compaction in place of the history.
    let ended: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Compacted {
                summary,
                tokens_before,
                ..
            } => Some((summary.as_str(), *tokens_before)),
            _ => None,
        })
        .collect();
    assert_eq!(ended, [("", 160_000)], "{events:?}");
    assert!(events.iter().any(|e| matches!(
        e,
        AgentEvent::CompactionFailed { error, .. } if error == "aborted"
    )));
    assert!(
        !events.iter().any(|e| matches!(
            e,
            AgentEvent::ToolExecutionStart { .. } | AgentEvent::ToolExecutionEnd { .. }
        )),
        "{events:?}"
    );
    // A call that merely thinks is still a call.
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "t1", "title": "Plan", "kind": "think",
        "status": "in_progress", "rawInput": { "thought": "x" },
    }));
    assert!(runtime
        .drain()
        .iter()
        .any(|e| matches!(e, AgentEvent::ToolExecutionStart { .. })));
}
