//! What each known agent is given and told: termide's prompt, tools, MCP
//! servers and modes.

use super::*;

#[test]
fn claude_code_gets_termides_prompt_and_tools_and_none_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let mut tools = termide_agent_core::ToolRegistry::new();
    tools.insert(Arc::new(Echo));
    let host = HostTools {
        tools,
        hooks: Box::new(termide_agent_core::NoHooks),
        context: ToolContext::new(PathBuf::new()),
        skills: Vec::new(),
        session_id: None,
    };
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode)
        .host_tools(host)
        .start();
    let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
    let params = &new["params"];
    assert_eq!(params["_meta"]["systemPrompt"], "termide's prompt");
    let options = &params["_meta"]["claudeCode"]["options"];
    assert_eq!(options["tools"], json!([]));
    assert_eq!(options["settingSources"], json!([]));
    assert_eq!(options["promptSuggestions"], false);
    assert_eq!(options["allowedTools"], json!(["mcp__termide"]));
    let server = &params["mcpServers"][0];
    assert_eq!(server["type"], "http");
    assert_eq!(server["name"], "termide");
    assert!(server["url"]
        .as_str()
        .unwrap()
        .starts_with("http://127.0.0.1:"));
    assert!(server["headers"][0]["value"]
        .as_str()
        .unwrap()
        .starts_with("Bearer "));
    assert!(runtime.capabilities().follows_mode);
    assert!(runtime.capabilities().runs_host_tools);
    // A change of the set reaches the running server.
    let url = server["url"].as_str().unwrap();
    let auth = server["headers"][0]["value"].as_str().unwrap();
    assert_eq!(served_tools(url, auth), ["echo"]);
    runtime
        .update_host_tools(termide_agent_core::ToolRegistry::new())
        .unwrap();
    assert!(served_tools(url, auth).is_empty());
    // Its calls of termide's tools show under their own names.
    let call = tool_call_of(&json!({
        "toolCallId": "t1", "title": "mcp__termide__shell", "kind": "other",
        "rawInput": { "command": "ls" }
    }));
    assert_eq!(
        (call.name.as_str(), &call.arguments),
        ("shell", &json!({ "command": "ls" }))
    );
    // claude-agent-acp 0.109.1 titles it `termide: shell`; the tool's full
    // name is in its meta.
    let call = tool_call_of(&json!({
        "toolCallId": "t1", "title": "termide: shell", "kind": "other",
        "_meta": { "claudeCode": { "toolName": "mcp__termide__shell" } },
        "rawInput": { "command": "ls" }
    }));
    assert_eq!(
        (call.name.as_str(), &call.arguments),
        ("shell", &json!({ "command": "ls" }))
    );
    // A tool the model made up comes as kind `other`: the block takes
    // the name it called, not the kind.
    let call = tool_call_of(&json!({
        "toolCallId": "t2", "title": "shell", "kind": "other",
        "rawInput": { "command": "ls" }
    }));
    assert_eq!(
        (call.name.as_str(), &call.arguments),
        ("shell", &json!({ "command": "ls" }))
    );
    // A kind that names an action keeps it, the title beside.
    let call = tool_call_of(&json!({
        "toolCallId": "t3", "title": "Reading x.rs", "kind": "read",
        "rawInput": { "path": "x.rs" }
    }));
    assert_eq!(call.name, "read");
    assert_eq!(call.arguments["title"], "Reading x.rs");
    // Codex's own calls: a command by its raw input or its title, the
    // file of a read in its locations, of an edit in its diff.
    let call = tool_call_of(&json!({
        "toolCallId": "t4", "title": "cargo test", "kind": "execute",
        "rawInput": { "command": ["cargo", "test"], "cwd": "/p" }
    }));
    assert_eq!(
        (call.name.as_str(), &call.arguments["command"]),
        ("shell", &json!("cargo test"))
    );
    let call = tool_call_of(&json!({
        "toolCallId": "t5", "title": "ls -la", "kind": "execute"
    }));
    assert_eq!(call.arguments["command"], "ls -la");
    let call = tool_call_of(&json!({
        "toolCallId": "t6", "title": "Read file 'src/x.rs'", "kind": "read",
        "locations": [{ "path": "src/x.rs" }]
    }));
    assert_eq!(
        (call.name.as_str(), &call.arguments["path"]),
        ("read", &json!("src/x.rs"))
    );
    let call = tool_call_of(&json!({
        "toolCallId": "t7", "title": "Editing files", "kind": "edit",
        "content": [{ "type": "diff", "path": "/p/src/x.rs", "oldText": "a", "newText": "b" }]
    }));
    assert_eq!(
        (call.name.as_str(), &call.arguments["path"]),
        ("edit", &json!("/p/src/x.rs"))
    );
}

/// Prompt `text` and wait for the turn to end; the text blocks the agent
/// got for it.
fn prompt_blocks(runtime: &AcpRuntime, seen: &Arc<Mutex<Vec<Value>>>, text: &str) -> Vec<String> {
    runtime.prompt(UserMessage::text(text)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !runtime
        .drain()
        .iter()
        .any(|e| matches!(e, AgentEvent::AgentEnd))
    {
        assert!(Instant::now() < deadline, "the turn never ended");
        std::thread::sleep(Duration::from_millis(5));
    }
    let sent = seen_where(seen, |m| {
        m["method"] == "session/prompt"
            && m["params"]["prompt"]
                .as_array()
                .and_then(|blocks| blocks.last())
                .is_some_and(|block| block["text"] == text)
    })
    .remove(0);
    sent["params"]["prompt"]
        .as_array()
        .unwrap()
        .iter()
        .map(|block| block["text"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn claude_code_is_told_of_a_plan_mode_switch_before_the_next_turn() {
    let dir = tempfile::tempdir().unwrap();
    let mode = ModeHandle::new(Mode::Plan);
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode)
        .mode_handle(mode.clone())
        .start();
    let plan = PlanPrompt::default();
    // Started in plan mode: its system prompt says nothing of it, the first
    // turn opens with the instructions.
    let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
    assert_eq!(new["params"]["_meta"]["systemPrompt"], "termide's prompt");
    let one = prompt_blocks(&runtime, &seen, "one");
    assert!(one[0].contains(&plan.instructions), "{one:?}");
    assert_eq!(one[1], "one");
    assert_eq!(prompt_blocks(&runtime, &seen, "one more"), ["one more"]);
    mode.set(Mode::Edit);
    let two = prompt_blocks(&runtime, &seen, "two");
    assert_eq!(two.len(), 2, "{two:?}");
    assert!(two[0].starts_with("<system-reminder>") && two[0].contains(&plan.leave));
    assert_eq!(prompt_blocks(&runtime, &seen, "three"), ["three"]);
    mode.set(Mode::Plan);
    let four = prompt_blocks(&runtime, &seen, "four");
    assert!(four[0].contains(&plan.instructions), "{four:?}");
    assert_eq!(four[1], "four");

    // Codex is put in its own plan mode instead: no note.
    let mode = ModeHandle::new(Mode::Plan);
    let Running {
        runtime: codex,
        seen,
        ..
    } = recording_agent(dir.path(), AcpFlavor::Codex)
        .mode_handle(mode.clone())
        .start();
    mode.set(Mode::Edit);
    assert_eq!(prompt_blocks(&codex, &seen, "go"), ["go"]);
}

/// The agent compacting its context, as Claude Code reports it.
fn compact(runtime: &AcpRuntime, id: &str) {
    let shared = &runtime.shared;
    shared.on_update(&json!({
        "sessionUpdate": "compaction_update", "compactionId": id, "status": "in_progress",
    }));
    shared.on_update(&json!({
        "sessionUpdate": "compaction_update", "compactionId": id, "status": "completed",
        "summary": [{ "type": "text", "text": "## Kept" }],
    }));
    runtime.drain();
}

#[test]
fn claude_code_is_told_the_plan_mode_again_after_it_compacts() {
    let dir = tempfile::tempdir().unwrap();
    let mode = ModeHandle::new(Mode::default());
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode)
        .mode_handle(mode.clone())
        .start();
    let plan = PlanPrompt::default();
    // Never in plan mode: a compaction leaves nothing to tell.
    assert_eq!(prompt_blocks(&runtime, &seen, "one"), ["one"]);
    compact(&runtime, "c1");
    assert_eq!(prompt_blocks(&runtime, &seen, "two"), ["two"]);

    mode.set(Mode::Plan);
    let three = prompt_blocks(&runtime, &seen, "three");
    assert!(three[0].contains(&plan.instructions), "{three:?}");
    // The instructions went with the history: told again.
    compact(&runtime, "c2");
    let four = prompt_blocks(&runtime, &seen, "four");
    assert!(four[0].contains(&plan.instructions), "{four:?}");
    assert_eq!(prompt_blocks(&runtime, &seen, "five"), ["five"]);

    mode.set(Mode::Edit);
    let six = prompt_blocks(&runtime, &seen, "six");
    assert!(six[0].contains(&plan.leave), "{six:?}");
    // The summary may still speak of plan mode: `leave` again.
    compact(&runtime, "c3");
    let seven = prompt_blocks(&runtime, &seen, "seven");
    assert!(seven[0].contains(&plan.leave), "{seven:?}");
    assert_eq!(prompt_blocks(&runtime, &seen, "eight"), ["eight"]);
}

#[test]
fn claude_code_is_told_of_a_change_of_its_tools_before_the_next_turn() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode)
        .host_tools(echo_host())
        .mode(Mode::Configured)
        .start();
    assert_eq!(prompt_blocks(&runtime, &seen, "one"), ["one"]);
    // `recall` switched off, an MCP server's tool come.
    let mut tools = termide_agent_core::ToolRegistry::new();
    tools.insert(Arc::new(Echo));
    tools.insert(Arc::new(Named("skill")));
    tools.insert(Arc::new(Named("db__query")));
    runtime.update_host_tools(tools).unwrap();
    let two = prompt_blocks(&runtime, &seen, "two");
    assert_eq!(two.len(), 2, "{two:?}");
    assert!(
        two[0].contains("Now available: mcp__termide__db__query.")
            && two[0].contains("do not call them: mcp__termide__recall."),
        "{two:?}"
    );
    // Told once.
    assert_eq!(prompt_blocks(&runtime, &seen, "three"), ["three"]);
}

#[test]
fn codex_is_put_in_the_modes_that_match_the_panels() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::Codex)
        .mode(Mode::Configured)
        .start();
    let option = |config: &'static str, value: &'static str| {
        move |m: &Value| {
            m["method"] == "session/set_config_option"
                && m["params"]["configId"] == config
                && m["params"]["value"] == value
        }
    };
    // At start: everything asks, so termide decides.
    seen_where(&seen, option("mode", "read-only"));
    seen_where(&seen, option("collaboration_mode", "default"));
    let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
    assert!(
        new["params"].get("_meta").is_none(),
        "Codex keeps its prompt"
    );
    runtime.set_mode(Mode::Edit);
    seen_where(&seen, option("mode", "workspace-write"));
    runtime.set_mode(Mode::All);
    seen_where(&seen, option("mode", "agent-full-access"));
    runtime.set_mode(Mode::Plan);
    seen_where(&seen, option("collaboration_mode", "plan"));
}

#[test]
fn codex_ends_in_the_last_of_quick_switches() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::Codex)
        .mode(Mode::Configured)
        .start();
    seen_where(&seen, |m| m["params"]["configId"] == "collaboration_mode");
    // Each switch is told on a thread of its own; told unordered, a quick
    // All then Plan could leave Codex in full access with plan's
    // collaboration mode.
    for _ in 0..10 {
        runtime.set_mode(Mode::All);
        runtime.set_mode(Mode::Plan);
    }
    // Once the agent stops being told anything, the last it was told of
    // each is plan's.
    let options = || -> Vec<Value> {
        seen.lock()
            .unwrap()
            .iter()
            .filter(|m| m["method"] == "session/set_config_option")
            .cloned()
            .collect()
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut told = options();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(300));
        let now = options();
        if now.len() == told.len() {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "never settled");
        told = now;
    }
    let last = |config: &str| {
        told.iter()
            .rev()
            .find(|m| m["params"]["configId"] == config)
            .map(|m| m["params"]["value"].clone())
    };
    assert_eq!(last("mode"), Some(Value::from("read-only")), "{told:?}");
    assert_eq!(
        last("collaboration_mode"),
        Some(Value::from("plan")),
        "{told:?}"
    );
}

#[test]
fn the_calls_name_the_panels_session_log_so_recall_leaves_its_context_out() {
    let dir = tempfile::tempdir().unwrap();
    let host = HostTools {
        session_id: Some("log-7".into()),
        ..echo_host()
    };
    let Running { runtime, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode)
        .host_tools(host)
        .start();
    assert_eq!(runtime.shared.session_view().id.as_deref(), Some("log-7"));
    let Running { runtime: bare, .. } = recording_agent(dir.path(), AcpFlavor::ClaudeCode).start();
    assert_eq!(bare.shared.session_view().id, None);
}

#[test]
fn codex_and_gemini_keep_their_tools_and_are_served_the_mcp_servers() {
    for flavor in [AcpFlavor::Codex, AcpFlavor::GeminiCli] {
        let dir = tempfile::tempdir().unwrap();
        let Running { runtime, seen, .. } = recording_agent(dir.path(), flavor)
            .host_tools(echo_host())
            .mode(Mode::Configured)
            .start();
        // It lists its tools once, so its session waits until termide's
        // MCP servers have answered.
        std::thread::sleep(Duration::from_millis(100));
        assert!(!seen
            .lock()
            .unwrap()
            .iter()
            .any(|m| m["method"] == "session/new"));
        runtime.host_tools_settled();
        let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
        let params = &new["params"];
        assert!(params.get("_meta").is_none(), "it keeps its own prompt");
        let server = &params["mcpServers"][0];
        assert_eq!(server["name"], "termide");
        assert!(!runtime.capabilities().runs_host_tools);
        assert!(runtime.capabilities().takes_mcp_tools);
        // Of termide's own tools, only those it has no counterpart of:
        // `echo` would stand beside its own.
        let url = server["url"].as_str().unwrap();
        let auth = server["headers"][0]["value"].as_str().unwrap();
        assert_eq!(served_tools(url, auth), ["recall", "skill"]);
        // The skills are listed where its own prompt does not.
        let listed = post_mcp(
            url,
            auth,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        );
        let skill = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "skill")
            .unwrap()
            .clone();
        assert!(
            skill["description"]
                .as_str()
                .unwrap()
                .ends_with("- review <path>: Review a change"),
            "{skill}"
        );
        // An MCP server of termide's connected: its tools are served.
        let mut mcp = termide_agent_core::ToolRegistry::new();
        mcp.insert(Arc::new(Echo));
        runtime.update_host_tools(mcp).unwrap();
        assert_eq!(served_tools(url, auth), ["echo"]);
    }
}

#[test]
fn an_agent_without_http_servers_is_served_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::Codex)
        .capabilities(json!({}))
        .host_tools(echo_host())
        .mode(Mode::Configured)
        .start();
    let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
    assert_eq!(new["params"]["mcpServers"], json!([]));
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.capabilities().takes_mcp_tools {
        assert!(Instant::now() < deadline, "it still claims the tools");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(runtime
        .update_host_tools(termide_agent_core::ToolRegistry::new())
        .is_err());
}

#[test]
fn gemini_cli_is_put_in_the_mode_that_matches_the_panels() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::GeminiCli)
        .mode(Mode::Configured)
        .start();
    let mode = |value: &'static str| {
        move |m: &Value| m["method"] == "session/set_mode" && m["params"]["modeId"] == value
    };
    // At start: it asks, so termide decides.
    seen_where(&seen, mode("default"));
    let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
    assert!(
        new["params"].get("_meta").is_none(),
        "Gemini CLI keeps its prompt"
    );
    runtime.set_mode(Mode::Edit);
    seen_where(&seen, mode("autoEdit"));
    runtime.set_mode(Mode::All);
    seen_where(&seen, mode("yolo"));
    runtime.set_mode(Mode::Plan);
    seen_where(&seen, mode("plan"));
}

#[test]
fn another_agent_is_left_to_its_own_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let Running { runtime, seen, .. } = recording_agent(dir.path(), AcpFlavor::Generic).start();
    let new = seen_where(&seen, |m| m["method"] == "session/new").remove(0);
    assert_eq!(
        new["params"],
        json!({ "cwd": dir.path(), "mcpServers": [] })
    );
    assert!(!runtime.capabilities().follows_mode);
}
