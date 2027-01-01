//! Accumulates OpenAI-style `chat.completion.chunk` deltas into one
//! [`AssistantMessage`], emitting live [`StreamEvent`]s on the way.
//!
//! Pure and transport-free so the exact wire transcripts of real servers can
//! be replayed in tests.

use serde_json::Value;
use termide_agent_core::{
    now_millis, AssistantContent, AssistantMessage, StopReason, StreamEvent, ToolCall, Usage,
};

#[derive(Debug, Default)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
    extra_content: Option<Value>,
    /// The id the live events carry, fixed at `ToolCallStart`: the server's
    /// id when it came with the name, else `call_{index}` even if the real id
    /// arrives later, so start, delta and end always agree.
    event_id: Option<String>,
}

/// The most tool calls one answer may carry. The index of a call comes from
/// the network, so it bounds what a broken or hostile server can make the
/// accumulator allocate; calls beyond it are dropped.
const MAX_TOOL_CALLS: usize = 256;

/// The error of a stream that ended without saying the answer was complete.
pub const UNFINISHED_STREAM: &str = "the stream ended before the answer finished";

/// Builds the assistant message from a chunk stream.
#[derive(Debug, Default)]
pub struct Accumulator {
    text: String,
    reasoning: String,
    /// A gateway's structured reasoning (`reasoning_details`), its fragments
    /// joined.
    reasoning_details: Vec<Value>,
    /// Whether the model refused (`delta.refusal`); its text is in `text`.
    refused: bool,
    calls: Vec<PartialCall>,
    finish_reason: Option<String>,
    /// Whether the `[DONE]` sentinel arrived.
    done: bool,
    usage: Usage,
    /// Whether any content delta has been delivered; a failed request can
    /// only be retried transparently before this flips.
    pub received_content: bool,
}

impl Accumulator {
    /// Note the `[DONE]` sentinel: the stream ended where it meant to.
    pub fn mark_done(&mut self) {
        self.done = true;
    }

    /// Whether the stream said the answer was complete, with a finish reason
    /// or `[DONE]`. A connection that closes before either cut it short.
    pub fn ended(&self) -> bool {
        self.done || self.finish_reason.is_some()
    }

    /// Strip the SSE framing from one line. `None` for comments, blank lines
    /// and other fields; `Some(None)` for the `[DONE]` sentinel.
    pub fn payload(line: &str) -> Option<Option<&str>> {
        let data = line.strip_prefix("data:")?.trim_start();
        if data == "[DONE]" {
            return Some(None);
        }
        (!data.is_empty()).then_some(Some(data))
    }

    /// Fold one parsed chunk into the message.
    pub fn feed(&mut self, chunk: &Value, on_event: &mut dyn FnMut(StreamEvent)) {
        if let Some(usage) = chunk.get("usage").filter(|u| !u.is_null()) {
            self.usage = parse_usage(usage);
        }
        // llama.cpp's prompt-processing progress (asked for with
        // `return_progress`) rides on chunks before the first token; it is not
        // content, so a failure after it can still be retried.
        if let Some(progress) = chunk.get("prompt_progress").filter(|p| p.is_object()) {
            let field = |key| progress.get(key).and_then(Value::as_u64).unwrap_or(0);
            let total = field("total");
            if total > 0 {
                on_event(StreamEvent::PrefillProgress {
                    processed: field("processed").min(total),
                    total,
                    cached: field("cache").min(total),
                });
            }
        }
        let Some(choice) = chunk
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
        else {
            return;
        };
        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            self.finish_reason = Some(reason.to_string());
        }
        let Some(delta) = choice.get("delta") else {
            return;
        };

        if let Some(text) = delta.get("content").and_then(Value::as_str) {
            if !text.is_empty() {
                self.received_content = true;
                self.text.push_str(text);
                on_event(StreamEvent::TextDelta(text.to_string()));
            }
        }
        // OpenAI's structured refusal: its text is shown as the answer's,
        // and the answer ends as a refusal.
        if let Some(text) = delta.get("refusal").and_then(Value::as_str) {
            if !text.is_empty() {
                self.received_content = true;
                self.refused = true;
                self.text.push_str(text);
                on_event(StreamEvent::TextDelta(text.to_string()));
            }
        }
        // Servers name the field one way or the other; vllm-mlx sends both
        // with the same text in every delta, so only the first non-empty one
        // counts.
        let reasoning = ["reasoning_content", "reasoning"]
            .into_iter()
            .filter_map(|key| delta.get(key).and_then(Value::as_str))
            .find(|text| !text.is_empty());
        if let Some(text) = reasoning {
            self.received_content = true;
            self.reasoning.push_str(text);
            on_event(StreamEvent::ThinkingDelta(text.to_string()));
        }
        if let Some(details) = delta.get("reasoning_details").and_then(Value::as_array) {
            for detail in details {
                join_detail(&mut self.reasoning_details, detail);
            }
        }
        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for call in calls {
                self.feed_tool_call(call, on_event);
            }
        }
    }

    fn feed_tool_call(&mut self, call: &Value, on_event: &mut dyn FnMut(StreamEvent)) {
        self.received_content = true;
        let function = call.get("function");
        let id = call.get("id").and_then(Value::as_str).unwrap_or_default();
        let name = function
            .and_then(|f| f.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let index = match call.get("index").and_then(Value::as_u64) {
            Some(index) => usize::try_from(index).unwrap_or(usize::MAX),
            None => self.unindexed_slot(id, name),
        };
        if index >= MAX_TOOL_CALLS {
            log::warn!("dropping a tool call with index {index}, past {MAX_TOOL_CALLS}");
            return;
        }
        while self.calls.len() <= index {
            self.calls.push(PartialCall::default());
        }
        let partial = &mut self.calls[index];
        if !id.is_empty() {
            partial.id = id.to_string();
        }
        // Gemini's thought signature, sent with the call once and wanted back.
        if let Some(extra) = call.get("extra_content").filter(|v| !v.is_null()) {
            partial.extra_content = Some(extra.clone());
        }
        if !name.is_empty() {
            partial.name = name.to_string();
        }
        if partial.event_id.is_none() && !partial.name.is_empty() {
            let id = if partial.id.is_empty() {
                format!("call_{index}")
            } else {
                partial.id.clone()
            };
            on_event(StreamEvent::ToolCallStart {
                id: id.clone(),
                name: partial.name.clone(),
            });
            partial.event_id = Some(id);
        }
        if let Some(fragment) = function
            .and_then(|f| f.get("arguments"))
            .and_then(Value::as_str)
        {
            if !fragment.is_empty() {
                partial.arguments.push_str(fragment);
                if let Some(id) = &partial.event_id {
                    on_event(StreamEvent::ToolCallDelta {
                        id: id.clone(),
                        arguments: fragment.to_string(),
                    });
                }
            }
        }
    }

    /// The slot of a call fragment that carries no `index`, as Gemini's
    /// OpenAI-compatible API sends them: a fragment that starts another call
    /// (a different id, or a name when the last call already has one) opens
    /// a new slot; any other continues the last call.
    fn unindexed_slot(&self, id: &str, name: &str) -> usize {
        let Some(last) = self.calls.last() else {
            return 0;
        };
        let new_id = !id.is_empty() && !last.id.is_empty() && id != last.id;
        let same_id = !id.is_empty() && id == last.id;
        let new_name = !name.is_empty() && !last.name.is_empty() && !same_id;
        if new_id || new_name {
            self.calls.len()
        } else {
            self.calls.len() - 1
        }
    }

    /// Close the stream. `stop_override` forces the stop reason (abort).
    pub fn finish(
        self,
        provider: &str,
        model: &str,
        stop_override: Option<StopReason>,
        on_event: &mut dyn FnMut(StreamEvent),
    ) -> AssistantMessage {
        let ended = self.ended();
        let mut content = Vec::new();
        // Encrypted reasoning comes as details alone, with no text to show.
        if !self.reasoning.is_empty() || !self.reasoning_details.is_empty() {
            content.push(AssistantContent::Thinking {
                text: self.reasoning,
                signature: None,
                redacted: false,
                details: (!self.reasoning_details.is_empty())
                    .then_some(Value::Array(self.reasoning_details)),
            });
        }
        if !self.text.is_empty() {
            content.push(AssistantContent::Text { text: self.text });
        }
        let mut has_calls = false;
        for (index, partial) in self.calls.into_iter().enumerate() {
            if partial.name.is_empty() {
                continue;
            }
            has_calls = true;
            let fallback = || format!("call_{index}");
            let event_id = partial.event_id.unwrap_or_else(fallback);
            on_event(StreamEvent::ToolCallEnd { id: event_id });
            // The message carries the server's id, wherever in the stream it
            // came: it is what the server expects back with the result.
            let id = if partial.id.is_empty() {
                fallback()
            } else {
                partial.id
            };
            content.push(AssistantContent::ToolCall(ToolCall {
                id,
                name: partial.name,
                arguments: parse_arguments(&partial.arguments),
                extra_content: partial.extra_content,
            }));
        }

        // An answer the provider's filter stopped is no answer: it ends as
        // an error that says so, not as a reply that merely stopped.
        // So is a refusal, and a stream that closed before it said the answer
        // was complete: what came may be cut anywhere, a call's arguments
        // included.
        let (stop_reason, error_message) = match (stop_override, self.finish_reason.as_deref()) {
            (Some(reason), _) => (reason, None),
            (None, _) if self.refused => (
                StopReason::Error,
                Some("The model declined to answer (refusal).".to_string()),
            ),
            (None, _) if !ended => (StopReason::Error, Some(UNFINISHED_STREAM.to_string())),
            (None, Some("length")) => (StopReason::Length, None),
            (None, Some("tool_calls" | "function_call")) => (StopReason::ToolUse, None),
            (None, Some("content_filter")) => (
                StopReason::Error,
                Some(
                    "The provider's content filter stopped the answer (content_filter)."
                        .to_string(),
                ),
            ),
            (None, _) if has_calls => (StopReason::ToolUse, None),
            (None, _) => (StopReason::Stop, None),
        };

        AssistantMessage {
            content,
            stop_reason,
            usage: self.usage,
            provider: provider.to_string(),
            model: model.to_string(),
            error_message,
            failure: None,
            timestamp: now_millis(),
        }
    }
}

/// Add one streamed `reasoning_details` entry to `details`: a fragment of a
/// part already there (the same type, index and id) continues its text, and
/// anything else opens a part of its own. Without an index only the last part
/// can go on, and encrypted data, which comes whole, never does.
fn join_detail(details: &mut Vec<Value>, detail: &Value) {
    let Some(fragment) = detail.as_object() else {
        return;
    };
    let indexed = fragment.get("index").is_some_and(|index| !index.is_null());
    let continues = |part: &Value| {
        let same = |key: &str| {
            let old = part.get(key).filter(|v| !v.is_null());
            old == fragment.get(key).filter(|v| !v.is_null())
        };
        let id_agrees = match (part.get("id"), fragment.get("id")) {
            (Some(old), Some(new)) if !old.is_null() && !new.is_null() => old == new,
            _ => true,
        };
        same("type") && same("index") && id_agrees && (indexed || !fragment.contains_key("data"))
    };
    let at = if indexed {
        details.iter().rposition(continues)
    } else {
        details
            .last()
            .is_some_and(continues)
            .then(|| details.len() - 1)
    };
    let Some(part) = at.and_then(|at| details[at].as_object_mut()) else {
        details.push(detail.clone());
        return;
    };
    for (key, value) in fragment {
        match (part.get_mut(key), value) {
            (_, Value::Null) => {}
            (Some(Value::String(old)), Value::String(new))
                if matches!(key.as_str(), "text" | "summary" | "data") =>
            {
                old.push_str(new);
            }
            _ => {
                part.insert(key.clone(), value.clone());
            }
        }
    }
}

fn parse_arguments(raw: &str) -> Value {
    if raw.trim().is_empty() {
        return Value::Object(Default::default());
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(value @ Value::Object(_)) => value,
        Ok(other) => {
            log::warn!("tool call arguments are not a JSON object: {other}");
            Value::String(raw.to_string())
        }
        Err(error) => {
            log::warn!("tool call arguments are not valid JSON ({error}): {raw}");
            Value::String(raw.to_string())
        }
    }
}

fn parse_usage(usage: &Value) -> Usage {
    let get = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let cache_read = usage
        .get("prompt_tokens_details")
        .and_then(|d| d.get("cached_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    // Reasoning models count their thinking within `completion_tokens`.
    let thinking = usage
        .get("completion_tokens_details")
        .and_then(|d| d.get("reasoning_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Usage {
        input: get("prompt_tokens").saturating_sub(cache_read),
        output: get("completion_tokens"),
        cache_read,
        cache_write: 0,
        thinking,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verbatim transcript from the omlx server (Qwen3.8 27B) on 2026-09-17.
    const OMLX_TOOL_CALL: &str = r#"data: {"id":"chatcmpl-92372d6f","object":"chat.completion.chunk","created":0,"model":"keepalive","choices":[{"index":0,"delta":{"role":"assistant","content":""},"finish_reason":null}]}

data: {"id":"chatcmpl-92372d6f","object":"chat.completion.chunk","created":1789654796,"model":"Qwen3.8-27B-MTPLX-Optimized-Quality","choices":[{"index":0,"delta":{"role":"assistant"}}]}

data: {"id":"chatcmpl-92372d6f","object":"chat.completion.chunk","created":1789654797,"model":"Qwen3.8-27B-MTPLX-Optimized-Quality","choices":[{"index":0,"delta":{"reasoning_content":"\nThe user is asking to use the tool to read the"}}]}

data: {"id":"chatcmpl-92372d6f","object":"chat.completion.chunk","created":1789654797,"model":"Qwen3.8-27B-MTPLX-Optimized-Quality","choices":[{"index":0,"delta":{"reasoning_content":" file README.md.\n"}}]}

data: {"id":"chatcmpl-92372d6f","object":"chat.completion.chunk","created":1789654798,"model":"Qwen3.8-27B-MTPLX-Optimized-Quality","choices":[{"index":0,"delta":{"content":"\n\n"}}]}

data: {"id":"chatcmpl-92372d6f","object":"chat.completion.chunk","created":1789654798,"model":"Qwen3.8-27B-MTPLX-Optimized-Quality","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_d2bac9fb","type":"function","function":{"name":"read","arguments":"{\"path\": \"README.md\"}"}}]}}]}

data: {"id":"chatcmpl-92372d6f","object":"chat.completion.chunk","created":1789654798,"model":"Qwen3.8-27B-MTPLX-Optimized-Quality","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}

data: [DONE]
"#;

    fn replay(transcript: &str) -> (AssistantMessage, Vec<StreamEvent>) {
        let mut events = Vec::new();
        let mut acc = Accumulator::default();
        for line in transcript.lines() {
            match Accumulator::payload(line) {
                None => {}
                Some(None) => {
                    acc.mark_done();
                    break;
                }
                Some(Some(data)) => {
                    let chunk: Value = serde_json::from_str(data).unwrap();
                    acc.feed(&chunk, &mut |e| events.push(e));
                }
            }
        }
        let message = acc.finish("omlx", "qwen", None, &mut |e| events.push(e));
        (message, events)
    }

    #[test]
    fn omlx_tool_call_transcript_yields_thinking_text_and_call() {
        let (message, events) = replay(OMLX_TOOL_CALL);
        assert_eq!(message.stop_reason, StopReason::ToolUse);
        assert_eq!(message.content.len(), 3);
        assert!(
            matches!(&message.content[0], AssistantContent::Thinking { text, .. } if text.contains("README.md"))
        );
        assert!(matches!(&message.content[1], AssistantContent::Text { text } if text == "\n\n"));
        let call = message.tool_calls().next().unwrap();
        assert_eq!(call.id, "call_d2bac9fb");
        assert_eq!(call.name, "read");
        assert_eq!(call.arguments["path"], "README.md");
        assert!(events.contains(&StreamEvent::ToolCallStart {
            id: "call_d2bac9fb".into(),
            name: "read".into()
        }));
        assert!(events.contains(&StreamEvent::ToolCallEnd {
            id: "call_d2bac9fb".into()
        }));
        // The keepalive chunk with empty content produced no text event.
        assert!(!events.contains(&StreamEvent::TextDelta(String::new())));
    }

    #[test]
    fn reasoning_sent_under_both_keys_counts_once() {
        // vllm-mlx sends `reasoning_content` and `reasoning` with the same
        // text in every delta (waybarrios/vllm-mlx#310).
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"reasoning_content":"think ","reasoning":"think "}}]}
data: {"choices":[{"index":0,"delta":{"reasoning":"more"}}]}
data: {"choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":"stop"}]}
data: [DONE]
"#;
        let (message, events) = replay(transcript);
        assert!(
            matches!(&message.content[0], AssistantContent::Thinking { text, .. } if text == "think more")
        );
        let thinking = events
            .iter()
            .filter(|e| matches!(e, StreamEvent::ThinkingDelta(_)))
            .count();
        assert_eq!(thinking, 2);
    }

    #[test]
    fn a_gateways_reasoning_details_are_joined_part_by_part() {
        // OpenRouter's shape: the text in fragments, its signature last, and
        // an encrypted part, which has no text to show.
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"reasoning":"Read ","reasoning_details":[{"type":"reasoning.text","text":"Read ","index":0,"format":"anthropic-claude-v1"}]}}]}
data: {"choices":[{"index":0,"delta":{"reasoning":"it.","reasoning_details":[{"type":"reasoning.text","text":"it.","index":0}]}}]}
data: {"choices":[{"index":0,"delta":{"reasoning_details":[{"type":"reasoning.text","signature":"sig","index":0}]}}]}
data: {"choices":[{"index":0,"delta":{"reasoning_details":[{"type":"reasoning.encrypted","data":"AAA","id":"e1","index":1},{"type":"reasoning.encrypted","data":"BBB","id":"e2","index":1}]},"finish_reason":"stop"}]}
data: [DONE]
"#;
        let (message, _) = replay(transcript);
        let [AssistantContent::Thinking {
            text,
            details: Some(details),
            ..
        }] = message.content.as_slice()
        else {
            panic!("{message:?}");
        };
        assert_eq!(text, "Read it.");
        assert_eq!(
            *details,
            serde_json::json!([
                { "type": "reasoning.text", "text": "Read it.", "index": 0,
                  "format": "anthropic-claude-v1", "signature": "sig" },
                { "type": "reasoning.encrypted", "data": "AAA", "id": "e1", "index": 1 },
                { "type": "reasoning.encrypted", "data": "BBB", "id": "e2", "index": 1 },
            ])
        );
    }

    #[test]
    fn llama_cpp_prompt_progress_is_reported_and_is_not_content() {
        // llama.cpp with `return_progress`: progress chunks with an empty
        // delta before the first token.
        let transcript = r#"data: {"choices":[{"index":0,"delta":{},"finish_reason":null}],"prompt_progress":{"total":48000,"cache":30000,"processed":39000,"time_ms":5200.5}}
data: {"choices":[{"index":0,"delta":{},"finish_reason":null}],"prompt_progress":{"total":48000,"cache":30000,"processed":48000,"time_ms":9800.1}}
data: {"choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":"stop"}]}
data: [DONE]
"#;
        let (_, events) = replay(transcript);
        let progress: Vec<_> = events
            .iter()
            .filter(|e| matches!(e, StreamEvent::PrefillProgress { .. }))
            .collect();
        assert_eq!(
            progress,
            vec![
                &StreamEvent::PrefillProgress {
                    processed: 39_000,
                    total: 48_000,
                    cached: 30_000
                },
                &StreamEvent::PrefillProgress {
                    processed: 48_000,
                    total: 48_000,
                    cached: 30_000
                },
            ]
        );

        let mut acc = Accumulator::default();
        let chunk: Value = serde_json::from_str(
            r#"{"choices":[],"prompt_progress":{"total":10,"cache":0,"processed":5}}"#,
        )
        .unwrap();
        acc.feed(&chunk, &mut |_| {});
        assert!(!acc.received_content);
    }

    #[test]
    fn fragmented_arguments_and_usage_are_assembled() {
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"edit","arguments":""}}]}}]}
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"path\":"}}]}}]}
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":" \"a.rs\"}"}}]}}]}
data: {"choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]}
data: {"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":7,"prompt_tokens_details":{"cached_tokens":100}}}
data: [DONE]
"#;
        let (message, events) = replay(transcript);
        let call = message.tool_calls().next().unwrap();
        assert_eq!(call.arguments["path"], "a.rs");
        // "stop" with tool calls present still counts as tool use.
        assert_eq!(message.stop_reason, StopReason::ToolUse);
        assert_eq!(
            message.usage,
            Usage {
                input: 20,
                output: 7,
                cache_read: 100,
                cache_write: 0,
                ..Default::default()
            }
        );
        let deltas = events
            .iter()
            .filter(|e| matches!(e, StreamEvent::ToolCallDelta { .. }))
            .count();
        assert_eq!(deltas, 2);
    }

    #[test]
    fn length_stop_and_broken_arguments_are_preserved() {
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","function":{"name":"shell","arguments":"{\"command\": \"ls"}}]},"finish_reason":"length"}]}
data: [DONE]
"#;
        let (message, _) = replay(transcript);
        assert_eq!(message.stop_reason, StopReason::Length);
        let call = message.tool_calls().next().unwrap();
        assert_eq!(call.arguments, Value::String("{\"command\": \"ls".into()));
    }

    #[test]
    fn a_filtered_answer_ends_as_an_error_that_says_so() {
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"content":"Sure"},"finish_reason":"content_filter"}]}
data: [DONE]
"#;
        let (message, _) = replay(transcript);
        assert_eq!(message.stop_reason, StopReason::Error);
        assert!(message
            .error_message
            .as_deref()
            .is_some_and(|text| text.contains("content_filter")));
    }

    #[test]
    fn a_refusal_ends_as_an_error_that_says_so_and_keeps_its_text() {
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"refusal":"I can't"}}]}
data: {"choices":[{"index":0,"delta":{"refusal":" help with that."},"finish_reason":"stop"}]}
data: [DONE]
"#;
        let (message, events) = replay(transcript);
        assert_eq!(message.stop_reason, StopReason::Error);
        assert!(message
            .error_message
            .as_deref()
            .is_some_and(|text| text.contains("refusal")));
        assert_eq!(message.plain_text(), "I can't help with that.");
        assert!(events.contains(&StreamEvent::TextDelta("I can't".into())));
    }

    #[test]
    fn a_stream_that_closes_before_its_end_is_unfinished() {
        // Neither a finish reason nor `[DONE]`: the connection just closed.
        let cut = r#"data: {"choices":[{"index":0,"delta":{"content":"Half an ans"}}]}
"#;
        let (message, _) = replay(cut);
        assert_eq!(message.stop_reason, StopReason::Error);
        assert_eq!(message.error_message.as_deref(), Some(UNFINISHED_STREAM));
        assert_eq!(message.plain_text(), "Half an ans");

        // Either marker alone is a complete answer.
        let reason_only = r#"data: {"choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]}
"#;
        assert_eq!(replay(reason_only).0.stop_reason, StopReason::Stop);
        let done_only = r#"data: {"choices":[{"index":0,"delta":{"content":"ok"}}]}
data: [DONE]
"#;
        assert_eq!(replay(done_only).0.stop_reason, StopReason::Stop);
    }

    #[test]
    fn a_tool_call_index_past_the_cap_is_dropped() {
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":18446744073709551615,"id":"x","function":{"name":"read","arguments":"{}"}}]}}]}
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":256,"id":"y","function":{"name":"read","arguments":"{}"}}]}}]}
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":255,"id":"z","function":{"name":"read","arguments":"{}"}}]},"finish_reason":"tool_calls"}]}
data: [DONE]
"#;
        let (message, _) = replay(transcript);
        let ids: Vec<_> = message.tool_calls().map(|call| call.id.as_str()).collect();
        assert_eq!(ids, ["z"]);
    }

    #[test]
    fn plain_text_answer_and_missing_ids() {
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"content":"Hello"}}]}
data: {"choices":[{"index":0,"delta":{"content":" world"},"finish_reason":"stop"}]}
data: [DONE]
"#;
        let (message, _) = replay(transcript);
        assert_eq!(message.stop_reason, StopReason::Stop);
        assert_eq!(message.plain_text(), "Hello world");

        let no_id = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"function":{"name":"read","arguments":"{}"}}]}}]}
data: [DONE]
"#;
        let (message, events) = replay(no_id);
        let call = message.tool_calls().next().unwrap();
        assert_eq!(call.id, "call_1");
        assert!(events
            .iter()
            .any(|e| matches!(e, StreamEvent::ToolCallStart { id, .. } if id == "call_1")));
    }

    #[test]
    fn a_late_id_keeps_the_events_on_the_announced_id() {
        // The name and the first arguments come before the server's id; a
        // second, ordinary call carries its id from the start.
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"name":"read","arguments":"{\"path\":"}}]}}]}
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_late","function":{"arguments":" \"a.rs\"}"}}]}}]}
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"id":"call_b","function":{"name":"read","arguments":"{\"path\":\"b.rs\"}"}}]},"finish_reason":"tool_calls"}]}
data: [DONE]
"#;
        let (message, events) = replay(transcript);
        let first: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                StreamEvent::ToolCallStart { id, .. }
                | StreamEvent::ToolCallDelta { id, .. }
                | StreamEvent::ToolCallEnd { id } => Some(id.as_str()),
                _ => None,
            })
            .filter(|id| *id != "call_b")
            .collect();
        assert_eq!(first, ["call_0", "call_0", "call_0", "call_0"]);
        assert!(events.contains(&StreamEvent::ToolCallEnd {
            id: "call_b".into()
        }));

        let calls: Vec<_> = message.tool_calls().collect();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, "call_late");
        assert_eq!(calls[0].arguments["path"], "a.rs");
        assert_eq!(calls[1].id, "call_b");
        assert_eq!(calls[1].arguments["path"], "b.rs");
    }

    #[test]
    fn parallel_calls_without_an_index_stay_apart() {
        // Gemini's OpenAI-compatible API sends each call whole and without
        // `index`, two of them in one delta or in two chunks.
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"tool_calls":[{"id":"function-call-1","type":"function","function":{"name":"read","arguments":"{\"path\":\"a.rs\"}"}},{"id":"function-call-2","type":"function","function":{"name":"read","arguments":"{\"path\":\"b.rs\"}"}}]}}]}
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"type":"function","function":{"name":"shell","arguments":"{\"command\":"}}]}}]}
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"function":{"arguments":"\"ls\"}"}}]},"finish_reason":"tool_calls"}]}
data: [DONE]
"#;
        let (message, events) = replay(transcript);
        let calls: Vec<_> = message.tool_calls().collect();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[0].id, "function-call-1");
        assert_eq!(calls[0].arguments["path"], "a.rs");
        assert_eq!(calls[1].id, "function-call-2");
        assert_eq!(calls[1].arguments["path"], "b.rs");
        assert_eq!(calls[2].id, "call_2");
        assert_eq!(calls[2].name, "shell");
        assert_eq!(calls[2].arguments["command"], "ls");
        let starts = events
            .iter()
            .filter(|e| matches!(e, StreamEvent::ToolCallStart { .. }))
            .count();
        assert_eq!(starts, 3);
    }

    #[test]
    fn payload_framing() {
        assert_eq!(Accumulator::payload(": ping"), None);
        assert_eq!(Accumulator::payload(""), None);
        assert_eq!(Accumulator::payload("event: x"), None);
        assert_eq!(Accumulator::payload("data: [DONE]"), Some(None));
        assert_eq!(
            Accumulator::payload("data:{\"a\":1}"),
            Some(Some("{\"a\":1}"))
        );
    }
}
