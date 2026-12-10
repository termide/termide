//! The HTTP side both providers share: the client and its settings, the JSON
//! request and its error handling, and the SSE read loop with cancellation
//! and partial results. What differs — the auth header, the fixed headers, how
//! a line of the event stream is read — comes in as data or a closure.

use std::io::{BufRead, BufReader};
use std::time::Duration;

use serde_json::Value;
use termide_agent_core::{
    AssistantMessage, Attribution, CancelToken, ModelInfo, StopReason, StreamEvent,
};

use crate::attribution;
use crate::retry::{Failure, RetryPolicy};
use crate::sse::UNFINISHED_STREAM;

/// How the API key goes on a request.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Auth {
    /// `Authorization: Bearer <key>`.
    Bearer,
    /// The key alone in the named header (`x-api-key`).
    Header(&'static str),
}

/// The client of one endpoint and what every request to it carries.
pub(crate) struct Transport {
    pub(crate) base_url: String,
    pub(crate) api_key: Option<String>,
    /// How to identify termide to this endpoint, when it files usage by app
    /// and the user asked for it; `None` sends no such header.
    pub(crate) attribution: Option<Attribution>,
    pub(crate) retry: RetryPolicy,
    agent: ureq::Agent,
    auth: Auth,
    /// Sent on every request after `Content-Type` and `Accept`.
    headers: &'static [(&'static str, &'static str)],
}

impl Transport {
    pub(crate) fn new(
        base_url: String,
        auth: Auth,
        headers: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self {
            base_url,
            api_key: None,
            attribution: None,
            retry: RetryPolicy::default(),
            agent: build_agent(Duration::from_secs(15), Duration::from_secs(120)),
            auth,
            headers,
        }
    }

    /// `read` is the idle limit between two SSE reads: a stalled server fails
    /// the request.
    pub(crate) fn set_timeouts(&mut self, connect: Duration, read: Duration) {
        self.agent = build_agent(connect, read);
    }

    /// The host (and port) of the base URL: `127.0.0.1:10000`,
    /// `openrouter.ai`.
    pub(crate) fn endpoint(&self) -> Option<String> {
        let rest = self
            .base_url
            .split_once("://")
            .map_or(self.base_url.as_str(), |(_, rest)| rest);
        let host = rest.split('/').next().unwrap_or("");
        (!host.is_empty()).then(|| host.to_string())
    }

    fn prepare(&self, mut http: ureq::Request) -> ureq::Request {
        for (name, value) in self.headers {
            http = http.set(name, value);
        }
        if let Some(key) = &self.api_key {
            http = match self.auth {
                Auth::Bearer => http.set("Authorization", &format!("Bearer {key}")),
                Auth::Header(name) => http.set(name, key),
            };
        }
        attribution::apply(http, self.attribution)
    }

    /// `POST` `body` to `path` (after the base URL), asking for an event
    /// stream. A redirect, an error status or a transport error is the
    /// failure the retry loop classifies.
    pub(crate) fn send_json(&self, path: &str, body: &str) -> Result<ureq::Response, Failure> {
        let url = format!("{}{path}", self.base_url);
        let http = self.prepare(
            self.agent
                .post(&url)
                .set("Content-Type", "application/json")
                .set("Accept", "text/event-stream"),
        );
        match http.send_string(body) {
            Ok(response) => match crate::retry::redirect(&response) {
                Some(message) => Err(Failure::http(response.status(), "", None, message)),
                None => Ok(response),
            },
            Err(ureq::Error::Status(code, response)) => {
                let retry_after = response.header("retry-after").map(str::to_string);
                let text = response.into_string().unwrap_or_default();
                Err(Failure::http(
                    code,
                    &text,
                    retry_after.as_deref(),
                    error_text(&text),
                ))
            }
            Err(ureq::Error::Transport(transport)) => {
                Err(Failure::transport(format!("transport error: {transport}")))
            }
        }
    }

    /// `GET` `path` (after the base URL) and return the body, or the error to
    /// show. One attempt, no retries: its caller is interactive.
    pub(crate) fn get_json(&self, path: &str) -> Result<String, String> {
        let url = format!("{}{path}", self.base_url);
        let http = self.prepare(self.agent.get(&url).set("Accept", "application/json"));
        match http.call() {
            Ok(response) => {
                if let Some(message) = crate::retry::redirect(&response) {
                    return Err(message);
                }
                response
                    .into_string()
                    .map_err(|error| format!("cannot read the model list: {error}"))
            }
            Err(ureq::Error::Status(code, response)) => {
                let text = response.into_string().unwrap_or_default();
                Err(format!("HTTP {code}: {}", error_text(&text)))
            }
            Err(ureq::Error::Transport(transport)) => Err(format!("transport error: {transport}")),
        }
    }
}

/// The builder methods of a provider that keeps its [`Transport`] in a
/// `transport` field.
macro_rules! transport_builders {
    () => {
        #[must_use]
        pub fn with_api_key(mut self, key: Option<String>) -> Self {
            self.transport.api_key = key.filter(|k| !k.is_empty());
            self
        }

        /// Identify termide to the endpoint with `attribution`'s headers;
        /// `None` leaves the request unattributed, as an endpoint with no
        /// per-app notion sees it.
        #[must_use]
        pub fn with_attribution(mut self, attribution: Option<Attribution>) -> Self {
            self.transport.attribution = attribution;
            self
        }

        #[must_use]
        pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
            self.transport.retry = retry;
            self
        }

        #[must_use]
        pub fn with_timeouts(mut self, connect: Duration, read: Duration) -> Self {
            self.transport.set_timeouts(connect, read);
            self
        }
    };
}
pub(crate) use transport_builders;

/// What a line of the event stream amounts to.
pub(crate) enum Line {
    /// Read on.
    Continue,
    /// The stream said it is over (`[DONE]`).
    Done,
    /// An error event: `raw` is the event, `message` what to show.
    Error { raw: String, message: String },
}

/// A provider's stream accumulator, as the read loop drives it.
pub(crate) trait StreamAccumulator {
    /// Whether anything the user sees came: a failure after it is no longer
    /// retried, the partial answer is kept.
    fn received_content(&self) -> bool;
    /// Whether the stream said the answer was complete.
    fn ended(&self) -> bool;
    fn finish(
        self,
        provider: &str,
        model: &str,
        stop_override: Option<StopReason>,
        on_event: &mut dyn FnMut(StreamEvent),
    ) -> AssistantMessage;
}

/// Read `response` as an event stream into `acc`, line by line through
/// `on_line`, until it ends, breaks or `cancel` fires. Cancelled, it returns
/// what came as aborted; broken after content, what came as an error; broken
/// or cut short before any, a failure to retry.
pub(crate) fn read_sse<A: StreamAccumulator>(
    response: ureq::Response,
    mut acc: A,
    provider: &str,
    model: &str,
    on_event: &mut dyn FnMut(StreamEvent),
    cancel: &CancelToken,
    mut on_line: impl FnMut(&mut A, &str, &mut dyn FnMut(StreamEvent)) -> Line,
) -> Result<AssistantMessage, Failure> {
    let failed_after_content = |acc: A, message: String, on_event: &mut dyn FnMut(StreamEvent)| {
        let mut partial = acc.finish(provider, model, Some(StopReason::Error), on_event);
        partial.error_message = Some(message);
        partial
    };
    let mut reader = BufReader::new(response.into_reader());
    let mut line = String::new();
    loop {
        if cancel.is_cancelled() {
            return Ok(acc.finish(provider, model, Some(StopReason::Aborted), on_event));
        }
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            // Data that arrives after an abort is dropped, not appended.
            Ok(_) if cancel.is_cancelled() => {
                return Ok(acc.finish(provider, model, Some(StopReason::Aborted), on_event));
            }
            Ok(_) => {}
            Err(error) => {
                if acc.received_content() {
                    let message = format!("stream interrupted: {error}");
                    return Ok(failed_after_content(acc, message, on_event));
                }
                return Err(Failure::transport(format!("stream error: {error}")));
            }
        }
        match on_line(&mut acc, line.trim_end(), on_event) {
            Line::Continue => {}
            Line::Done => break,
            Line::Error { raw, message } => {
                if acc.received_content() {
                    return Ok(failed_after_content(acc, message, on_event));
                }
                return Err(Failure::in_stream(&raw, message));
            }
        }
    }
    // A stream that closed before it said the answer was complete broke off:
    // asked again while nothing came, an error after that.
    if !acc.ended() && !acc.received_content() {
        return Err(Failure::transport(UNFINISHED_STREAM.to_string()));
    }
    Ok(acc.finish(provider, model, None, on_event))
}

/// The client of an API. It follows no redirect: one would carry the key to
/// wherever the `Location` points.
pub(crate) fn build_agent(connect: Duration, read: Duration) -> ureq::Agent {
    termide_http::agent_builder()
        .redirects(0)
        .timeout_connect(connect)
        .timeout_read(read)
        .user_agent(concat!("termide-agent/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// Models from a `GET /models` body, for either API: `{"data": [{"id": …}]}`
/// (OpenAI, Anthropic), or a bare array of objects or strings as some servers
/// return. Sorted by id, duplicates dropped. The name shown for a model is
/// its `name` (OpenRouter's "Anthropic: Claude …") or `display_name`
/// (Anthropic's "Claude Opus 5"), when it says more than the id; the context
/// window is `max_model_len` (vLLM, omlx) or `context_length` (OpenRouter and
/// other gateways), when present. Only the id is ever stored or sent: the
/// name is for showing.
pub(crate) fn parse_model_list(body: &str) -> Result<Vec<ModelInfo>, String> {
    let value: Value =
        serde_json::from_str(body).map_err(|error| format!("model list is not JSON: {error}"))?;
    let items = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
        .ok_or_else(|| "model list has no `data` array".to_string())?;
    let mut models: Vec<ModelInfo> = items
        .iter()
        .filter_map(|item| {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| item.as_str())?;
            Some(ModelInfo {
                id: id.to_string(),
                name: ["name", "display_name"]
                    .iter()
                    .filter_map(|field| item.get(*field).and_then(Value::as_str))
                    .map(str::trim)
                    .find(|name| !name.is_empty() && *name != id)
                    .map(str::to_string),
                context_window: ["max_model_len", "context_length"]
                    .iter()
                    .find_map(|field| item.get(*field).and_then(Value::as_u64))
                    .filter(|len| *len > 0),
            })
        })
        .collect();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    Ok(models)
}

/// Pull the human-readable message out of an error body when it is the usual
/// `{"error": {"message": ...}}` envelope; otherwise return the body trimmed.
pub(crate) fn error_text(body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let message = parsed
        .as_ref()
        .and_then(|v| v.get("error").unwrap_or(v).get("message"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let text = message.unwrap_or_else(|| body.trim().to_string());
    if text.is_empty() {
        "no error body".to_string()
    } else {
        text.chars().take(500).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, name: Option<&str>, context_window: Option<u64>) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            name: name.map(str::to_string),
            context_window,
        }
    }

    #[test]
    fn model_list_accepts_bare_arrays_and_rejects_other_shapes() {
        let ids: Vec<String> = parse_model_list(r#"[{"id":"b"},"a"]"#)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, vec!["a".to_string(), "b".to_string()]);
        assert!(parse_model_list(r#"{"models": []}"#)
            .unwrap_err()
            .contains("no `data` array"));
        assert!(parse_model_list("<html>").unwrap_err().contains("not JSON"));
    }

    #[test]
    fn model_list_takes_a_gateways_names_and_windows() {
        // OpenRouter's shape: `name` and `context_length` beside the id.
        let models = parse_model_list(
            r#"{"data":[
                {"id":"anthropic/claude-sonnet-5","name":"Anthropic: Claude Sonnet 5","context_length":1000000},
                {"id":"qwen","name":"qwen","context_length":0}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            models,
            vec![
                model(
                    "anthropic/claude-sonnet-5",
                    Some("Anthropic: Claude Sonnet 5"),
                    Some(1_000_000)
                ),
                model("qwen", None, None),
            ]
        );
    }

    /// Anthropic's `/v1/models` page: `display_name` is the name shown,
    /// newest first on the wire, sorted by id here. Its `max_input_tokens`
    /// is not taken for the context window.
    #[test]
    fn model_list_takes_anthropics_display_names() {
        let models = parse_model_list(
            r#"{
              "data": [
                {"type":"model","id":"claude-opus-5-5","display_name":"Claude Opus 5.5",
                 "created_at":"2026-09-21T00:00:00Z","lifecycle":"active","line":"opus",
                 "max_input_tokens":1000000,"max_tokens":128000,"capabilities":null},
                {"type":"model","id":"claude-haiku-4-5-20251001","display_name":"Claude Haiku 4.5",
                 "created_at":"2025-10-01T00:00:00Z","lifecycle":"active","line":"haiku"},
                {"type":"model","id":"claude-legacy","display_name":"  "}
              ],
              "has_more": false,
              "first_id": "claude-opus-5-5",
              "last_id": "claude-legacy"
            }"#,
        )
        .unwrap();
        assert_eq!(
            models,
            vec![
                model("claude-haiku-4-5-20251001", Some("Claude Haiku 4.5"), None),
                model("claude-legacy", None, None),
                model("claude-opus-5-5", Some("Claude Opus 5.5"), None),
            ]
        );
    }

    /// OpenAI's own list has no name at all: the id is what shows.
    #[test]
    fn model_list_of_openai_shows_ids() {
        let models = parse_model_list(
            r#"{"object":"list","data":[
                {"id":"gpt-5.2","object":"model","created":1765000000,"owned_by":"system"},
                {"id":"gpt-5.2-mini","object":"model","created":1765000000,"owned_by":"system"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            models,
            vec![
                model("gpt-5.2", None, None),
                model("gpt-5.2-mini", None, None)
            ]
        );
    }

    /// A `name` that only repeats the id gives way to a `display_name`.
    #[test]
    fn model_list_prefers_a_name_that_says_more_than_the_id() {
        let models = parse_model_list(
            r#"{"data":[
                {"id":"m","name":"m","display_name":"Model M"},
                {"id":"n","name":"Model N","display_name":"Other N"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            models,
            vec![
                model("m", Some("Model M"), None),
                model("n", Some("Model N"), None)
            ]
        );
    }
}
