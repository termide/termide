//! Tool-call bookkeeping: calls as they start, take arguments and end, and
//! the session log of them.

use super::*;

impl Shared {
    /// Show a call that starts, and hold it for the log.
    pub(crate) fn start_tool_call(&self, call: ToolCall) {
        self.intent.push_calls(std::iter::once(&call));
        let _ = self
            .events
            .send(AgentEvent::ToolExecutionStart { call: call.clone() });
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        calls.unlogged.push(call.clone());
        calls.open.push(call);
    }

    /// Take the fuller raw input of a running call: its log entry, the
    /// arguments a call of termide's own tool is known by, and the shown
    /// block. Nothing happens for a call not started or with nothing new.
    pub(crate) fn update_tool_arguments(&self, id: &str, update: &Value) {
        let input = &update["rawInput"];
        let call = {
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(open) = calls.open.iter_mut().find(|call| call.id == id) else {
                return;
            };
            let mut host_calls = self
                .host_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let arguments = match host_calls.get_mut(id) {
                // termide's own tool: the raw input is its arguments, or
                // carries them when Codex names the server and the tool.
                Some((_, known)) => {
                    let fresh = match host_tool_of(update) {
                        Some((_, arguments)) => arguments,
                        None => input.clone(),
                    };
                    *known = fresh.clone();
                    fresh
                }
                // The agent's own tool keeps the title beside its raw input.
                None => {
                    let mut arguments = open.arguments.clone();
                    for (key, value) in input.as_object().into_iter().flatten() {
                        arguments[key] = value.clone();
                    }
                    arguments
                }
            };
            if arguments == open.arguments {
                return;
            }
            open.arguments = arguments.clone();
            let shown = open.clone();
            if let Some(unlogged) = calls.unlogged.iter_mut().find(|call| call.id == id) {
                unlogged.arguments = arguments;
            }
            shown
        };
        let _ = self.events.send(AgentEvent::ToolCallUpdate { call });
    }

    /// Log the calls started and not yet logged, as one assistant message.
    pub(crate) fn log_started_calls(&self) {
        let calls = std::mem::take(
            &mut self
                .calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .unlogged,
        );
        if calls.is_empty() {
            return;
        }
        let message = AssistantMessage {
            content: calls.into_iter().map(AssistantContent::ToolCall).collect(),
            stop_reason: StopReason::ToolUse,
            usage: Usage::default(),
            provider: ACP_PROVIDER.into(),
            model: self.model_name(),
            error_message: None,
            failure: None,
            timestamp: now_millis(),
        };
        let _ = self
            .events
            .send(AgentEvent::MessageEnd(Message::Assistant(message)));
    }

    /// Log `result` after the calls it answers; a result for a call that was
    /// never shown starting stays out of the log, which has no call for it.
    pub(crate) fn log_tool_result(&self, result: ToolResultMessage) {
        let started = {
            let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
            let index = calls
                .open
                .iter()
                .position(|call| call.id == result.tool_call_id);
            index.map(|index| calls.open.remove(index)).is_some()
        };
        if !started {
            return;
        }
        self.log_started_calls();
        let _ = self
            .events
            .send(AgentEvent::MessageEnd(Message::ToolResult(result)));
        self.flush_steered();
    }

    /// At the turn's end, give each call still without a result one saying
    /// it did not finish, so the log holds no call left unanswered.
    pub(crate) fn close_unfinished_calls(&self) {
        self.close_open_calls("The turn ended before this call finished.");
        // A call decided and never run, a refused one, leaves no result.
        self.decided
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Give each call still open a result saying `why` it has none.
    pub(crate) fn close_open_calls(&self, why: &str) {
        let open = std::mem::take(
            &mut self
                .calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .open,
        );
        if open.is_empty() {
            return;
        }
        // Closed without an answer, they are done with: what was kept for
        // their answer goes too.
        let mut host_calls = self
            .host_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for call in &open {
            host_calls.remove(&call.id);
        }
        drop(host_calls);
        let mut decided = self.decided.lock().unwrap_or_else(PoisonError::into_inner);
        for call in &open {
            decided.remove(&call.id);
        }
        drop(decided);
        self.log_started_calls();
        for call in open {
            let result = ToolResultMessage::error(&call, why);
            let _ = self
                .events
                .send(AgentEvent::MessageEnd(Message::ToolResult(result)));
        }
    }

    /// Remember a call of termide's own tool by its id, until it finishes.
    pub(crate) fn note_host_call(&self, update: &Value) {
        if let Some(host) = host_tool_of(update) {
            let id = update["toolCallId"].as_str().unwrap_or("").to_string();
            self.host_calls
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(id, host);
        }
    }

    pub(crate) fn finish_tool_call(&self, update: &Value) {
        let mut call = tool_call_of(update);
        let host = self
            .host_calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&call.id);
        // termide ran it: the details and pictures its tool gave, which the
        // agent's report leaves out, so its block draws as for the built-in
        // agent.
        let host_finished = host.and_then(|(name, arguments)| {
            call.name = name;
            let server = self
                .mcp_server
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let server = server.as_ref()?;
            // Closed while termide still runs it: the agent moved it to the
            // background, and the panel shows it until it ends.
            if server
                .running_calls()
                .iter()
                .any(|running| running.name == call.name && running.arguments == arguments)
            {
                self.background
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(ToolCall {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        arguments: arguments.clone(),
                        extra_content: None,
                    });
            }
            server.take_finished(&call.name, &arguments)
        });
        let decided = self
            .decided
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&call.id);
        let (host_details, mut images, permission) = match host_finished {
            Some(finished) => (finished.details, finished.images, finished.permission),
            None => (None, Vec::new(), None),
        };
        let permission = permission.or(decided.map(Box::new));
        if images.is_empty() {
            images = content_images(&update["content"]);
        }
        // Codex reports an MCP call's result as the MCP result, not as content.
        let mut text = content_text(&update["content"]);
        if text.is_empty() {
            text = mcp_result_text(&update["rawOutput"]["result"]);
        }
        let failed = update["status"].as_str() == Some("failed");
        let mut result = if failed {
            ToolResultMessage::error(
                &call,
                if text.is_empty() {
                    "failed".into()
                } else {
                    text
                },
            )
        } else {
            ToolResultMessage::text(&call, text).with_images(images)
        };
        if let Some(details) = host_details {
            result = result.with_details(details);
        } else if let Some(path) = update["locations"][0]["path"].as_str() {
            result = result.with_details(json!({ "path": absolute(&self.cwd, path) }));
        }
        result.permission = permission;
        let _ = self.events.send(AgentEvent::ToolExecutionEnd {
            result: result.clone(),
        });
        self.log_tool_result(result);
    }
}

/// The agent's tool calls as the session log keeps the built-in loop's: an
/// assistant message with the calls, then a result for each. The agent
/// reports a call when it starts and its result when it ends, so the calls
/// started are held back until the first of them ends — calls made together
/// share one message, as the built-in loop's do — and a call the turn left
/// without a result gets one saying so.
#[derive(Default)]
pub(crate) struct CallLog {
    /// Started calls not yet in the log.
    unlogged: Vec<ToolCall>,
    /// Started calls without a result yet.
    pub(crate) open: Vec<ToolCall>,
}

/// How the calls of termide's tools reach the transcript from Claude Code:
/// named after the MCP server that serves them.
pub(crate) const HOST_TOOL_PREFIX: &str = "mcp__termide__";

/// Where among the server's `running` calls the call `call` is: by its id,
/// which the server knows it by once the agent announced it before it ran;
/// else by its tool and arguments.
pub(crate) fn running_one(
    call: &ToolCall,
    running: &[termide_agent_mcp::RunningCall],
) -> Option<usize> {
    running.iter().position(|r| r.id == call.id).or_else(|| {
        running
            .iter()
            .position(|r| r.name == call.name && r.arguments == call.arguments)
    })
}

/// The ACP tool call as the panel's [`ToolCall`]: the kind stands as the
/// name (`edit`, `execute`, `read`, …), so the transcript line and the
/// editor reload behave as for built-in tools, and the title travels in the
/// arguments when the agent gives no raw input.
pub(crate) fn tool_call_of(update: &Value) -> ToolCall {
    // A call of termide's own tool shows as that tool, as the built-in loop
    // shows it.
    if let Some((name, arguments)) = host_tool_of(update) {
        return ToolCall {
            id: update["toolCallId"].as_str().unwrap_or("").to_string(),
            name,
            arguments,
            extra_content: None,
        };
    }
    let title = update["title"].as_str().unwrap_or("").to_string();
    let mut arguments = update
        .get("rawInput")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let kind = update["kind"].as_str().unwrap_or("other");
    // `other` names no tool: the title does — what the model called, such as
    // a `shell` it made up in place of `mcp__termide__shell` — so the block
    // reads as that call, not as the ACP kind.
    let name = if kind == "other" && !title.is_empty() {
        title
    } else {
        fill_own_call(update, kind, &title, &mut arguments);
        if !title.is_empty() {
            arguments["title"] = json!(title);
        }
        match kind {
            "execute" => SHELL_TOOL.to_string(),
            kind => kind.to_string(),
        }
    };
    ToolCall {
        id: update["toolCallId"].as_str().unwrap_or("").to_string(),
        name,
        arguments,
        extra_content: None,
    }
}

/// Give an agent's own command, read or edit of ACP `kind` the arguments
/// termide's tool of the kind takes, where its raw input `arguments` lacks
/// them: Codex gives a command as `command` words, or only as the call's
/// `title`, and the file of a read or an edit only in the call's locations or
/// its diff.
pub(crate) fn fill_own_call(call: &Value, kind: &str, title: &str, arguments: &mut Value) {
    match kind {
        "execute" if arguments["command"].as_str().is_none() => {
            let command = match &arguments["command"] {
                Value::Array(words) => words
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" "),
                _ => title.to_string(),
            };
            arguments["command"] = json!(command);
        }
        "read" | "edit" if arguments["path"].as_str().is_none() => {
            let path = call["locations"][0]["path"].as_str().or_else(|| {
                call["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|block| block["type"] == "diff")
                    .and_then(|diff| diff["path"].as_str())
            });
            if let Some(path) = path {
                arguments["path"] = json!(path);
            }
        }
        _ => {}
    }
}

/// The name and arguments of a call of a tool termide's MCP server serves:
/// Claude Code names it `mcp__termide__<tool>` in `_meta.claudeCode.toolName`
/// (and, before claude-agent-acp 0.109.1, in its title, now `termide: <tool>`)
/// with the arguments as its raw input; Codex names the server and the tool in
/// its raw input, and marks the call as an MCP one.
///
/// Such a call is let through unasked, since termide's server judges it as
/// it runs; so only what the agent's adapter says counts, not what the model
/// can write. A title or a raw input is the model's to fill in a command or
/// an edit of the agent's own, so either names termide's tool only on a call
/// of no kind of the agent's own (`other`) or one the adapter marks as MCP.
pub(crate) fn host_tool_of(update: &Value) -> Option<(String, Value)> {
    let input = &update["rawInput"];
    let object = |value: &Value| {
        Some(value)
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}))
    };
    let marked = update["_meta"]["is_mcp_tool_call"] == true;
    let own_kind = !matches!(update["kind"].as_str(), None | Some("other"));
    let claimed = |name: Option<&str>| {
        name.and_then(|name| name.strip_prefix(HOST_TOOL_PREFIX))
            .map(str::to_string)
    };
    let claude_name = claimed(update["_meta"]["claudeCode"]["toolName"].as_str())
        .or_else(|| claimed(update["title"].as_str()).filter(|_| marked || !own_kind));
    if let Some(name) = claude_name {
        return Some((name, object(input)));
    }
    let tool = input["tool"]
        .as_str()
        .filter(|_| input["server"] == SERVER_NAME && (marked || !own_kind))?;
    Some((tool.to_string(), object(&input["arguments"])))
}

/// Whether a tool call update carries the call's arguments.
pub(crate) fn has_arguments(update: &Value) -> bool {
    update["rawInput"]
        .as_object()
        .is_some_and(|input| !input.is_empty())
}

/// Whether a tool call update reports the call done.
pub(crate) fn is_finished(update: &Value) -> bool {
    matches!(
        update["status"].as_str(),
        Some("completed") | Some("failed")
    )
}

/// The text of a tool call's content blocks: plain content as is, diffs as
/// a unified-looking summary.
pub(crate) fn content_text(content: &Value) -> String {
    let mut out = String::new();
    for block in content.as_array().into_iter().flatten() {
        let piece = match block["type"].as_str() {
            Some("content") => block["content"]["text"].as_str().unwrap_or("").to_string(),
            Some("diff") => format!(
                "--- {path}\n+++ {path}\n{}",
                block["newText"].as_str().unwrap_or(""),
                path = block["path"].as_str().unwrap_or("")
            ),
            _ => String::new(),
        };
        if !piece.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&piece);
        }
    }
    out
}

/// The pictures among a tool call's ACP content, as `(media type, base64
/// data)`.
pub(crate) fn content_images(content: &Value) -> Vec<(String, String)> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "content" && block["content"]["type"] == "image")
        .filter_map(|block| {
            let image = &block["content"];
            Some((
                image["mimeType"].as_str()?.to_string(),
                image["data"].as_str()?.to_string(),
            ))
        })
        .collect()
}

/// The text of an MCP `tools/call` result's content.
pub(crate) fn mcp_result_text(result: &Value) -> String {
    let texts: Vec<&str> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| block["text"].as_str())
        .collect();
    texts.join("\n")
}
