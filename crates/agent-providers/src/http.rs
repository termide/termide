//! The HTTP side both providers share: the client and its settings, the JSON
//! request and its error handling, and the SSE read loop with cancellation
//! and partial results. What differs — the auth header, the fixed headers, how
//! a line of the event stream is read — comes in as data or a closure.

use std::io::{BufRead, BufReader};
use std::time::Duration;

use serde_json::Value;
use termide_agent_core::{AssistantMessage, Attribution, CancelToken, StopReason, StreamEvent};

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
