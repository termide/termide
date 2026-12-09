//! The agent's tool calls and plan, as they reach the panel and its log.

use super::*;

#[test]
fn a_call_of_termides_tool_ends_with_the_details_its_reply_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode)
        .host_tools(echo_host())
        .start();
    let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
    let server = &new["params"]["mcpServers"][0];
    let url = server["url"].as_str().unwrap();
    let auth = server["headers"][0]["value"].as_str().unwrap();
    // As Claude Code goes about it: the call is announced, its arguments
    // follow, the server runs it, and the end carries the reply's text.
    let shared = &runtime.shared;
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "other",
        "status": "pending", "title": "mcp__termide__echo", "rawInput": {},
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1",
        "rawInput": { "text": "hi" },
    }));
    let reply = post_mcp(
        url,
        auth,
        &json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                     "params": { "name": "echo", "arguments": { "text": "hi" } } }),
    );
    assert!(reply["result"].get("details").is_none());
    assert!(!reply.to_string().contains("said"), "not for the model");
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
        "content": [{ "type": "content", "content": { "type": "text", "text": "echoed" } }],
    }));
    let ended = runtime.drain().into_iter().find_map(|e| match e {
        AgentEvent::ToolExecutionEnd { result } => Some(result),
        _ => None,
    });
    let ended = ended.expect("the call ends");
    assert_eq!(ended.tool_name, "echo");
    // The server ran it as the call the agent announced, by its id.
    assert_eq!(
        ended.details,
        Some(json!({ "said": "echoed", "call": "t1" }))
    );
}

/// Claude Code reports the picture termide's tool returned as a line of
/// text naming the file it saved it to: the block shows the picture all
/// the same, from what the server kept.
#[test]
fn a_call_of_termides_tool_ends_with_the_pictures_its_report_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode)
        .host_tools(echo_host())
        .start();
    let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
    let server = &new["params"]["mcpServers"][0];
    let url = server["url"].as_str().unwrap();
    let auth = server["headers"][0]["value"].as_str().unwrap();
    let shared = &runtime.shared;
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "other",
        "status": "pending", "title": "mcp__termide__echo",
        "rawInput": { "text": "picture" },
    }));
    let reply = post_mcp(
        url,
        auth,
        &json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                     "params": { "name": "echo", "arguments": { "text": "picture" } } }),
    );
    assert_eq!(reply["result"]["content"][1]["type"], "image");
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
        "content": [{ "type": "content", "content": { "type": "text",
                      "text": "echoed\n[Image: source: /tmp/blob.png]" } }],
    }));
    let ended = runtime.drain().into_iter().find_map(|e| match e {
        AgentEvent::ToolExecutionEnd { result } => Some(result),
        _ => None,
    });
    let ended = ended.expect("the call ends");
    assert_eq!(ended.images().collect::<Vec<_>>(), [("image/png", "AAAA")]);
    assert_eq!(ended.details.unwrap()["said"], "echoed");
}

/// A picture the agent's own tool returns, sent as ACP image content.
#[test]
fn an_agents_own_call_ends_with_the_pictures_it_reports() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    let shared = &runtime.shared;
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "read",
        "status": "pending", "title": "Read a.png", "rawInput": { "file_path": "a.png" },
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
        "content": [
            { "type": "content", "content": { "type": "image",
              "mimeType": "image/png", "data": "BBBB" } },
        ],
    }));
    let ended = runtime.drain().into_iter().find_map(|e| match e {
        AgentEvent::ToolExecutionEnd { result } => Some(result),
        _ => None,
    });
    let ended = ended.expect("the call ends");
    assert_eq!(ended.images().collect::<Vec<_>>(), [("image/png", "BBBB")]);
}

#[test]
fn a_call_whose_raw_input_streams_shows_and_logs_it_in_full() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    // Claude Code sends the raw input as it parses: the first key alone,
    // then the rest. The call starts on the first and fills in after.
    let shared = &runtime.shared;
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "t1", "kind": "other",
        "status": "pending", "title": "mcp__termide__task", "rawInput": {},
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1",
        "rawInput": { "agent": "default" },
    }));
    let full = json!({ "agent": "default", "prompt": "check the diff" });
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1", "rawInput": full,
    }));
    // The same input again changes nothing, so it says nothing.
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1", "rawInput": full,
    }));
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "t1", "status": "completed",
        "content": [{ "type": "content", "content": { "type": "text", "text": "done" } }],
    }));
    let events = runtime.drain();
    let updates: Vec<&ToolCall> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolCallUpdate { call } => Some(call),
            _ => None,
        })
        .collect();
    assert_eq!(updates.len(), 1, "{events:?}");
    assert_eq!(updates[0].name, "task");
    assert_eq!(updates[0].arguments, full);
    let logged = events.iter().find_map(|e| match e {
        AgentEvent::MessageEnd(Message::Assistant(message)) => match &message.content[..] {
            [AssistantContent::ToolCall(call)] => Some(call.arguments.clone()),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(logged, Some(full), "{events:?}");
}

#[test]
fn a_call_announced_without_arguments_shows_once_they_arrive() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    let shared = &runtime.shared;
    shared.on_update(&json!({ "sessionUpdate": "tool_call", "toolCallId": "t1",
            "title": "mcp__termide__shell", "kind": "other", "rawInput": {}, "status": "pending" }));
    let starts = |events: &[AgentEvent]| -> Vec<ToolCall> {
        events
            .iter()
            .filter_map(|e| match e {
                AgentEvent::ToolExecutionStart { call } => Some(call.clone()),
                _ => None,
            })
            .collect()
    };
    assert!(
        starts(&runtime.drain()).is_empty(),
        "not before its arguments"
    );
    shared.on_update(
        &json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1",
            "title": "mcp__termide__shell", "rawInput": { "command": "ls" } }),
    );
    shared.on_update(
        &json!({ "sessionUpdate": "tool_call_update", "toolCallId": "t1",
            "status": "completed", "content": [] }),
    );
    let events = runtime.drain();
    let started = starts(&events);
    assert_eq!(started.len(), 1, "{events:?}");
    assert_eq!(started[0].name, "shell");
    assert_eq!(started[0].arguments, json!({ "command": "ls" }));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::ToolExecutionEnd { .. })));
}

/// The agent's calls reach the session log as the built-in loop's do:
/// calls made together in one message ahead of their results, and a call
/// the turn left unfinished answered with an error, never left open.
#[test]
fn calls_are_logged_with_their_results_like_the_native_loops() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    let shared = &runtime.shared;
    let call = |id: &str, command: &str| {
        json!({ "sessionUpdate": "tool_call", "toolCallId": id,
                "title": "mcp__termide__shell", "kind": "other",
                "rawInput": { "command": command }, "status": "pending" })
    };
    let done = |id: &str, text: &str| {
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed",
                "content": [{ "type": "content", "content": { "type": "text", "text": text } }] })
    };
    shared.on_update(&call("t1", "ls"));
    shared.on_update(&call("t2", "pwd"));
    shared.on_update(&done("t2", "/p"));
    shared.on_update(&done("t1", "a.rs"));
    shared.on_update(&call("t3", "sleep 9"));
    shared.close_unfinished_calls();

    let logged: Vec<String> = runtime
        .drain()
        .into_iter()
        .filter_map(|e| match e {
            AgentEvent::MessageEnd(Message::Assistant(a)) => Some(format!(
                "calls:{}",
                a.tool_calls()
                    .map(|c| format!("{}={}", c.id, c.arguments["command"].as_str().unwrap_or("")))
                    .collect::<Vec<_>>()
                    .join(",")
            )),
            AgentEvent::MessageEnd(Message::ToolResult(r)) => Some(format!(
                "result:{}:{}:{}",
                r.tool_call_id,
                r.is_error,
                r.plain_text()
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        logged,
        [
            "calls:t1=ls,t2=pwd",
            "result:t2:false:/p",
            "result:t1:false:a.rs",
            "calls:t3=sleep 9",
            "result:t3:true:The turn ended before this call finished.",
        ]
    );
}

#[test]
fn a_codex_call_of_termides_tool_shows_as_it_and_is_not_asked_twice() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::Codex)
        .capabilities(json!({}))
        .mode(Mode::Configured)
        .start();
    let shared = &runtime.shared;
    // As Codex sends them: the call names the server and the tool, the
    // permission request names the call alone, the end carries the MCP
    // result.
    shared.on_update(&json!({
        "sessionUpdate": "tool_call", "toolCallId": "c1", "kind": "execute",
        "status": "in_progress", "title": "mcp.termide.vault__secret_word",
        "rawInput": { "server": "termide", "tool": "vault__secret_word", "arguments": { "a": 1 } },
        "_meta": { "is_mcp_tool_call": true },
    }));
    let answer = shared.ask_permission(&json!({
        "toolCall": { "toolCallId": "c1", "kind": "execute", "status": "pending" },
        "options": [
            { "kind": "allow_once", "optionId": "allow_once" },
            { "kind": "reject_once", "optionId": "cancel" },
        ],
        "_meta": { "is_mcp_tool_approval": true },
    }));
    assert_eq!(answer["outcome"]["optionId"], "allow_once");
    shared.on_update(&json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        "rawOutput": { "result": { "content": [{ "type": "text", "text": "pineapple" }] } },
    }));
    let events = runtime.drain();
    let started = events.iter().find_map(|e| match e {
        AgentEvent::ToolExecutionStart { call } => Some(call.clone()),
        _ => None,
    });
    let started = started.expect("the call starts");
    assert_eq!(
        (started.name.as_str(), &started.arguments),
        ("vault__secret_word", &json!({ "a": 1 }))
    );
    let ended = events.iter().find_map(|e| match e {
        AgentEvent::ToolExecutionEnd { result } => Some(result.clone()),
        _ => None,
    });
    let ended = ended.expect("the call ends");
    assert_eq!(
        (ended.tool_name.as_str(), ended.plain_text().as_str()),
        ("vault__secret_word", "pineapple")
    );
    // Ended, it is a call like any other again.
    assert!(shared.host_calls.lock().unwrap().is_empty());
}

#[test]
fn the_agents_plan_reaches_the_panel_as_its_checklist() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::Codex).start();
    let shared = &runtime.shared;
    runtime.drain();
    shared.on_update(&json!({
        "sessionUpdate": "plan",
        "entries": [
            { "content": "Read", "priority": "high", "status": "completed" },
            { "content": "Fix", "priority": "medium", "status": "in_progress" },
        ],
    }));
    // A load replays the conversation: its old plans are not the list now.
    shared.replaying.store(true, Ordering::Release);
    shared.on_update(&json!({
        "sessionUpdate": "plan",
        "entries": [{ "content": "Old", "priority": "low", "status": "pending" }],
    }));
    shared.replaying.store(false, Ordering::Release);
    let lists: Vec<Vec<ChecklistItem>> = runtime
        .drain()
        .into_iter()
        .filter_map(|e| match e {
            AgentEvent::Checklist { items } => Some(items),
            _ => None,
        })
        .collect();
    assert_eq!(
        lists,
        [vec![
            ChecklistItem::new("Read", ChecklistStatus::Done),
            ChecklistItem::new("Fix", ChecklistStatus::InProgress),
        ]]
    );
}
