//! `session/update` notifications, and the usage the agent reports.

use super::*;

impl Shared {
    /// One `session/update` into the events the panel understands.
    pub(crate) fn on_update(self: &Arc<Self>, update: &Value) {
        let kind = update["sessionUpdate"].as_str().unwrap_or("");
        if self.replaying.load(Ordering::Acquire)
            && matches!(
                kind,
                "user_message_chunk"
                    | "agent_message_chunk"
                    | "agent_thought_chunk"
                    | "tool_call"
                    | "tool_call_update"
                    | "plan"
                    | "compaction_update"
                    | "compaction_summary_chunk"
            )
        {
            return;
        }
        if matches!(kind, "tool_call" | "tool_call_update") && self.on_compaction_call(update) {
            return;
        }
        if kind == "tool_call" {
            self.turn_acted.store(true, Ordering::Release);
        }
        match kind {
            "agent_message_chunk" => {
                self.steered_on();
                let text = update["content"]["text"].as_str().unwrap_or("").to_string();
                let mut open = self
                    .open_message
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if open.is_none() {
                    *open = Some(String::new());
                    let _ = self.events.send(AgentEvent::MessageStart {
                        prompt_tokens: None,
                    });
                }
                if let Some(buffer) = open.as_mut() {
                    buffer.push_str(&text);
                }
                let _ = self
                    .events
                    .send(AgentEvent::MessageUpdate(StreamEvent::TextDelta(text)));
            }
            "agent_thought_chunk" => {
                self.steered_on();
                let text = update["content"]["text"].as_str().unwrap_or("").to_string();
                if self
                    .open_message
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .is_none()
                {
                    *self
                        .open_message
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = Some(String::new());
                    let _ = self.events.send(AgentEvent::MessageStart {
                        prompt_tokens: None,
                    });
                }
                self.open_thought
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push_str(&text);
                let _ = self
                    .events
                    .send(AgentEvent::MessageUpdate(StreamEvent::ThinkingDelta(text)));
            }
            "tool_call" => {
                // Text streamed so far becomes its own message before the call.
                self.close_message(StopReason::ToolUse, None);
                // A call announced before its arguments are known (Claude Code
                // streams them) waits for the update that brings them, so it
                // shows with its command or path.
                if !has_arguments(update) && !is_finished(update) {
                    let id = update["toolCallId"].as_str().unwrap_or("").to_string();
                    self.announced
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(id, update.clone());
                    return;
                }
                self.note_host_call(update);
                self.start_tool_call(tool_call_of(update));
                if is_finished(update) {
                    self.finish_tool_call(update);
                }
            }
            "tool_call_update" => {
                let id = update["toolCallId"].as_str().unwrap_or("");
                if has_arguments(update) || is_finished(update) {
                    let announced = self
                        .announced
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(id);
                    if let Some(mut call) = announced {
                        for (key, value) in update.as_object().into_iter().flatten() {
                            if !value.is_null() {
                                call[key] = value.clone();
                            }
                        }
                        self.note_host_call(&call);
                        self.start_tool_call(tool_call_of(&call));
                    } else if has_arguments(update) {
                        // Claude Code streams the raw input: the call started
                        // on its first keys, and later updates bring the rest.
                        self.update_tool_arguments(id, update);
                    }
                }
                if is_finished(update) {
                    self.finish_tool_call(update);
                }
            }
            "usage_update" => {
                if let (Some(used), Some(size)) = (update["used"].as_u64(), update["size"].as_u64())
                {
                    // Kept as the agent states it; the user's limit is
                    // applied where it is read.
                    if let Some(path) = self.windows.get() {
                        windows::remember(path, &self.window_key(), size);
                    }
                    let size = match self.context_limit.load(Ordering::Acquire) {
                        0 => size,
                        limit => size.min(limit),
                    };
                    *self.context.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some((used, size));
                }
                let limit = &update["_meta"]["_claude/rateLimit"];
                if limit.is_object() {
                    *self
                        .limit_reset
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = rejected_until(limit);
                }
            }
            "compaction_update" => self.on_compaction_update(update),
            // The agent's plan, the whole of it each time: the panel's task
            // list.
            "plan" => {
                let items = termide_agent_core::checklist::from_acp_entries(&update["entries"]);
                let _ = self.events.send(AgentEvent::Checklist { items });
            }
            "compaction_summary_chunk" => {
                let text = update["content"]["text"].as_str().unwrap_or("");
                let Some(id) = update["compactionId"].as_str() else {
                    return;
                };
                if self.open_compaction(id) {
                    if let Some(open) = self
                        .compaction
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .as_mut()
                    {
                        open.summary.push_str(text);
                    }
                    let _ = self
                        .events
                        .send(AgentEvent::CompactionUpdate(StreamEvent::TextDelta(
                            text.to_string(),
                        )));
                }
            }
            "current_model_update" => {
                if let Some(id) = update["modelId"].as_str() {
                    *self
                        .current_model
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = Some(id.to_string());
                }
            }
            "available_commands_update" => {
                let commands = update["availableCommands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|command| {
                        Some(AgentCommand {
                            name: command["name"]
                                .as_str()?
                                .trim_start_matches('/')
                                .to_string(),
                            description: command["description"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string(),
                            hint: command["input"]["hint"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string(),
                        })
                    })
                    .collect();
                *self.commands.lock().unwrap_or_else(PoisonError::into_inner) = commands;
            }
            // The agent changed its options itself: the model among them.
            "config_option_update" => {
                if let Some(options) = update["configOptions"].as_array() {
                    self.adopt_options(options);
                }
            }
            other => log::debug!("acp {}: update {other} ignored", self.name),
        }
    }
}

/// The reset of a limit Claude Code reports rejected (`_claude/rateLimit`:
/// `status` and `resetsAt` in Unix seconds); `None` while it allows.
pub(crate) fn rejected_until(limit: &Value) -> Option<u64> {
    (limit["status"].as_str() == Some("rejected"))
        .then(|| limit["resetsAt"].as_u64())
        .flatten()
}

/// The token usage a `session/prompt` result reports, when it does.
pub(crate) fn usage_of(result: &Value, flavor: AcpFlavor) -> Usage {
    let usage = &result["usage"];
    let count = |key: &str| usage[key].as_u64().unwrap_or(0);
    let mut usage = Usage {
        input: count("inputTokens"),
        output: count("outputTokens"),
        cache_read: count("cachedReadTokens"),
        cache_write: count("cachedWriteTokens"),
        // Codex's reasoning, within its output; Claude Code never counts
        // its thinking apart.
        thinking: count("thoughtTokens"),
    };
    // Gemini CLI passes on the Gemini API's counts as they are: the prompt
    // with its cached part in it, and the output without the thoughts.
    if flavor == AcpFlavor::GeminiCli {
        usage.input = usage.input.saturating_sub(usage.cache_read);
        usage.output += usage.thinking;
    }
    usage
}

/// What a `session/prompt` result's `_meta.quota.model_usage` counts beyond
/// its `usage`, by model. Claude Code's `usage` is its conversation's own
/// turns, while its rows by model also count its subagents, summaries and
/// helper calls; Codex's single row is its `usage`, so nothing is beyond.
///
/// The turns are taken out of one row: among those that hold them whole, one
/// on `current` (the session's model, named its own way) or else the
/// largest; with none holding them, the largest row.
pub(crate) fn usage_beyond(result: &Value, usage: &Usage, current: &str) -> Vec<(String, Usage)> {
    let Some(rows) = result["_meta"]["quota"]["model_usage"].as_array() else {
        return Vec::new();
    };
    let mut rows: Vec<(String, Usage)> = rows
        .iter()
        .filter_map(|row| {
            Some((
                bare_model(row["model"].as_str()?),
                token_count(&row["token_count"]),
            ))
        })
        .collect();
    let covers = |row: &Usage| {
        row.input >= usage.input
            && row.output >= usage.output
            && row.cache_read >= usage.cache_read
            && row.cache_write >= usage.cache_write
    };
    let current = bare_model(current).to_lowercase();
    let named = |model: &str| {
        let model = model.to_lowercase();
        !current.is_empty() && (model.contains(&current) || current.contains(&model))
    };
    let host = rows
        .iter()
        .enumerate()
        .filter(|(_, (_, row))| covers(row))
        .max_by_key(|(_, (model, row))| (named(model), row.total()))
        .or_else(|| {
            rows.iter()
                .enumerate()
                .max_by_key(|(_, (_, row))| row.total())
        })
        .map(|(index, _)| index);
    if let Some(index) = host {
        rows[index].1 = rows[index].1.less(usage);
    }
    rows.retain(|(_, row)| row.total() > 0);
    rows
}

/// A model id without the context-size suffix Claude Code decorates it
/// with, `claude-sonnet-5[1m]` read as `claude-sonnet-5`.
pub(crate) fn bare_model(model: &str) -> String {
    match model.find('[') {
        Some(at) if model.ends_with(']') => model[..at].to_string(),
        _ => model.to_string(),
    }
}

/// A `_meta.quota` `token_count`: Codex's shape, which Claude Code's
/// follows but for spelling its cache writes its own way.
pub(crate) fn token_count(count: &Value) -> Usage {
    let count = |key: &str| count[key].as_u64().unwrap_or(0);
    Usage {
        input: count("inputTokens"),
        output: count("outputTokens"),
        cache_read: count("cachedInputTokens"),
        cache_write: count("cachedWriteTokens").max(count("cacheWriteInputTokens")),
        thinking: count("reasoningOutputTokens"),
    }
}
