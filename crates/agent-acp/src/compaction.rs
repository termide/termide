//! Compactions the agent runs on its own context.

use super::*;

impl Shared {
    /// Make the compaction `id` the open one, starting it when it is new;
    /// `false` for one that already ended, whose late reports are dropped.
    pub(crate) fn open_compaction(&self, id: &str) -> bool {
        if self
            .compaction_ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_deref()
            == Some(id)
        {
            return false;
        }
        if self
            .compaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|open| open.id == id)
        {
            return true;
        }
        // Text streamed so far is its own message, before the compaction.
        self.close_message(StopReason::ToolUse, None);
        let tokens_before = self
            .context
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .map_or(0, |(used, _)| used);
        let reason = if self.prompted_compact() {
            CompactionReason::Manual
        } else {
            CompactionReason::Threshold
        };
        *self
            .compaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(OpenCompaction {
            id: id.to_string(),
            summary: String::new(),
            tokens_before,
            reason,
            started: Instant::now(),
        });
        let _ = self.events.send(AgentEvent::CompactionStart {
            reason,
            prompt_tokens: tokens_before,
        });
        true
    }

    /// Whether the turn running was asked for with the agent's `/compact`.
    pub(crate) fn prompted_compact(&self) -> bool {
        self.last_prompt
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|blocks| blocks.last())
            .and_then(|block| block["text"].as_str())
            .and_then(|text| text.trim_start().strip_prefix("/compact"))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    }

    /// A `compaction_update`: the compaction it names starts, takes the
    /// summary it carries, and ends on a final status. A finished one
    /// replaces the history with its summary, as the built-in loop's does.
    pub(crate) fn on_compaction_update(self: &Arc<Self>, update: &Value) {
        let Some(id) = update["compactionId"].as_str() else {
            return;
        };
        if !self.open_compaction(id) {
            return;
        }
        // A summary given replaces what came in chunks; `null` or `[]`
        // clears it, and its absence keeps it.
        if let Some(summary) = update.get("summary") {
            if let Some(open) = self
                .compaction
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_mut()
            {
                open.summary = blocks_text(summary);
            }
        }
        let status = update["status"].as_str().unwrap_or("");
        if !matches!(status, "completed" | "failed" | "cancelled") {
            // `in_progress`, or a status this client does not know.
            return;
        }
        let error = update["error"].as_str().filter(|error| !error.is_empty());
        self.end_compaction(status, error, None);
    }

    /// The made-up "Compact conversation" call an adapter that does not know
    /// the compaction capability reports its compaction as: it starts the
    /// compaction and its end ends it, with no summary, so the log keeps the
    /// history whole. `false` for any other call.
    pub(crate) fn on_compaction_call(self: &Arc<Self>, update: &Value) -> bool {
        let Some(id) = update["toolCallId"].as_str() else {
            return false;
        };
        let known = self
            .compaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_some_and(|open| open.id == id)
            || self
                .compaction_ended
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_deref()
                == Some(id);
        let fresh = update["sessionUpdate"] == "tool_call" && is_compaction_call(update);
        if !(known || fresh) {
            return false;
        }
        if !self.open_compaction(id) || !is_finished(update) {
            return true;
        }
        let status = update["status"].as_str().unwrap_or("");
        // Its error comes as the call's result, after a fixed prefix.
        let text = content_text(&update["content"]);
        let error = text.trim();
        let error = error
            .strip_prefix("Compaction failed:")
            .unwrap_or(error)
            .trim();
        let tokens_before = update["rawOutput"]["preTokens"].as_u64();
        self.end_compaction(status, Some(error).filter(|e| !e.is_empty()), tokens_before);
        true
    }

    /// End the open compaction with `status` (`completed`, `failed` or
    /// `cancelled`) and hand the turn the messages held while it ran.
    /// `tokens_before` is the agent's own count of the context it began
    /// with, when it gives one.
    pub(crate) fn end_compaction(
        self: &Arc<Self>,
        status: &str,
        error: Option<&str>,
        tokens_before: Option<u64>,
    ) {
        let Some(open) = self
            .compaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        *self
            .compaction_ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(open.id.clone());
        let tokens_before = tokens_before
            .filter(|tokens| *tokens > 0)
            .unwrap_or(open.tokens_before);
        let summary = open.summary.trim().to_string();
        let event = if status == "completed" {
            // The notes of plan mode went with the history.
            self.plan_told_stale();
            AgentEvent::Compacted {
                // Claude Code keeps nothing of the history verbatim.
                kept: 0,
                tokens_before,
                // Corrected by the `usage_update` that follows.
                tokens_after: (summary.chars().count() / 4) as u64,
                call: CompactionCall {
                    reason: open.reason,
                    stop_reason: StopReason::Stop,
                    duration_ms: open.started.elapsed().as_millis() as u64,
                    usage: Usage::default(),
                    thinking_chars: 0,
                    tool_calls: Vec::new(),
                    input_cut: Vec::new(),
                },
                summary,
            }
        } else {
            AgentEvent::CompactionFailed {
                error: error.unwrap_or(status).to_string(),
                tokens_before,
                call: None,
                reply: String::new(),
            }
        };
        let _ = self.events.send(event);
        self.steer_held();
    }

    /// Whether the agent is compacting its context: a message steered into
    /// the turn now would abort the compaction (Claude Code delivers a steer
    /// by interrupting the model call running), so it waits for the end.
    pub(crate) fn compacting(&self) -> bool {
        self.compaction
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }
}

/// A compaction the agent runs on its own context, as its
/// `compaction_update` and `compaction_summary_chunk` reported it so far.
pub(crate) struct OpenCompaction {
    id: String,
    /// The summary that replaces the history, as far as it came.
    pub(crate) summary: String,
    /// The context's fill when it began, as `usage_update` last stated it.
    tokens_before: u64,
    reason: CompactionReason,
    started: Instant,
}

/// Whether a `tool_call` is the "Compact conversation" call an adapter
/// without the compaction capability stands in for its compaction: Claude
/// Code's names its tool `compact`; failing that, its title and kind with
/// no arguments.
pub(crate) fn is_compaction_call(update: &Value) -> bool {
    update["_meta"]["claudeCode"]["toolName"] == "compact"
        || (update["title"] == "Compact conversation"
            && update["kind"] == "think"
            && !has_arguments(update))
}

/// The text of a list of ACP content blocks, its text blocks one after
/// another; empty for anything else.
pub(crate) fn blocks_text(blocks: &Value) -> String {
    blocks
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| block["text"].as_str())
        .collect()
}
