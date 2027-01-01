//! OpenAI-compatible streaming chat completions over blocking HTTP.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};
use termide_agent_core::{
    AssistantContent, AssistantMessage, Attribution, CancelToken, LockExt, Message, ModelInfo,
    Provider, Request, StopReason, StreamEvent, ThinkingLevel,
};

use crate::http::{
    error_text, parse_model_list, read_sse, transport_builders, Auth, Line, StreamAccumulator,
    Transport,
};
use crate::retry::{with_retries, Failure, RetryPolicy};
use crate::sse::Accumulator;

/// The fields termide adds to a request beyond the plain chat completion, any
/// of which a server may refuse: the top-level ones and, on assistant
/// messages, the reasoning sent back. A server that names one in a 400 or
/// 422 gets the request again without it, and never again after.
const OPTIONAL_FIELDS: [&str; 7] = [
    "chat_template_kwargs",
    "reasoning_effort",
    "return_progress",
    "cache_control",
    "reasoning_content",
    "reasoning",
    "reasoning_details",
];

/// Vendor quirks, expressed as data.
#[derive(Debug, Clone, PartialEq)]
pub struct Compat {
    /// Name of the output-limit field: `max_tokens` (most servers) or
    /// `max_completion_tokens` (newer OpenAI models).
    pub max_tokens_field: String,
    /// How the server is asked for reasoning.
    pub reasoning: ReasoningParam,
    /// How the current turn's reasoning goes back to the model. It does not
    /// follow from `reasoning`, the field the level goes in. A server that
    /// demands reasoning back gets it whatever this says (see
    /// [`demands_reasoning`]).
    pub echo: ReasoningEcho,
    /// Ask for prompt-processing progress while streaming (llama.cpp's
    /// `return_progress`). Off by default: OpenAI rejects unknown fields;
    /// the app turns it on for every server but the hosted APIs.
    pub prefill_progress: bool,
    /// Ask a gateway to cache the prompt of the models that cache only on
    /// request — Anthropic's, as OpenRouter serves them — with a top-level
    /// `cache_control`, which caches the conversation up to its last message
    /// and moves along as it grows. Off by default: other servers cache by
    /// themselves or not at all; the app turns it on for OpenRouter.
    pub prompt_cache: bool,
    /// Merged into every request body last; the escape hatch for anything
    /// not modelled here (`chat_template_kwargs`, `temperature`, ...).
    pub extra_body: Map<String, Value>,
}

impl Default for Compat {
    fn default() -> Self {
        Self {
            max_tokens_field: "max_tokens".into(),
            reasoning: ReasoningParam::None,
            echo: ReasoningEcho::None,
            prefill_progress: false,
            prompt_cache: false,
            extra_body: Map::new(),
        }
    }
}

/// The request field an OpenAI-compatible server takes a reasoning level in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReasoningParam {
    /// Nothing: the model reasons as the server has it.
    #[default]
    None,
    /// `reasoning_effort` (OpenAI, OpenRouter, Gemini, gpt-oss servers).
    Effort,
    /// `chat_template_kwargs.enable_thinking`, the on/off switch of the
    /// chat templates of Qwen3, GLM and DeepSeek on vLLM or llama.cpp.
    EnableThinking,
}

/// How a model's reasoning goes back between the steps of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReasoningEcho {
    /// Not at all: the API keeps it, or never shows it (OpenAI, Gemini).
    #[default]
    None,
    /// To a server that renders a chat template: as `reasoning_content` and
    /// `reasoning`, with `chat_template_kwargs.preserve_thinking`, without
    /// which Qwen 3.6 and later drop it. The kwarg goes with the echo,
    /// whichever field the reasoning level went in.
    Template,
    /// To a gateway (OpenRouter): the `reasoning_details` it sent, unchanged,
    /// or the text as `reasoning` where there were none. Only to the model
    /// that reasoned: the details are signed or encrypted for it.
    Gateway,
}

/// What of an assistant message's reasoning goes into one request.
#[derive(Debug, Clone, Copy, Default)]
struct EchoScope<'a> {
    /// The message belongs to the current turn.
    in_turn: bool,
    /// The server demands `reasoning_content` on every assistant message.
    demanded: bool,
    /// The server refused `reasoning_details`.
    no_details: bool,
    /// The model the request goes to.
    model: &'a str,
}

pub struct OpenAiCompatProvider {
    name: String,
    /// Its base URL includes the API prefix, e.g. `http://127.0.0.1:10000/v1`.
    transport: Transport,
    pub compat: Compat,
    /// Optional fields this server refused, left out of its requests since;
    /// shared by every provider on the same base URL in the process.
    refused: Refusals,
}

impl OpenAiCompatProvider {
    #[must_use]
    pub fn new(name: impl Into<String>, base_url: impl Into<String>) -> Self {
        let base_url = base_url.into().trim_end_matches('/').to_string();
        Self {
            name: name.into(),
            refused: refusals_of(&base_url),
            // The key goes in `Authorization`, so no redirect may be followed.
            transport: Transport::new(base_url, Auth::Bearer, &[]),
            compat: Compat::default(),
        }
    }

    transport_builders!();

    #[must_use]
    pub fn with_compat(mut self, compat: Compat) -> Self {
        self.compat = compat;
        self
    }

    /// The JSON body for `request`, exposed for tests and debugging.
    #[must_use]
    pub fn build_body(&self, request: &Request<'_>) -> Value {
        let mut messages = Vec::new();
        if !request.system_prompt.is_empty() {
            messages.push(json!({ "role": "system", "content": request.system_prompt }));
        }
        // A `tool` message carries text only, so the images of a run of tool
        // results follow it in one user message: the results of a turn must
        // come right after its calls, unbroken.
        let mut tool_images: Vec<Value> = Vec::new();
        // Reasoning goes back for the current turn only — the answers after
        // the user's last message, between its tool calls — where the model
        // needs its train of thought. Earlier turns' reasoning is dropped,
        // as the Qwen and DeepSeek templates drop it themselves: it would
        // cost input tokens on every request for little the model uses. A
        // server that demands all of it (DeepSeek's API) gets all of it.
        let refused = self.refused_fields();
        let demanded = demands_reasoning(&self.transport.base_url, &request.model.id);
        let turn_start = request
            .messages
            .iter()
            .rposition(|message| matches!(message, Message::User(_)))
            .map_or(0, |last_user| last_user + 1);
        for (index, message) in request.messages.iter().enumerate() {
            match message {
                Message::ToolResult(result) => tool_images.extend(result.images().map(image_part)),
                _ => flush_tool_images(&mut messages, &mut tool_images),
            }
            let scope = EchoScope {
                in_turn: index >= turn_start,
                demanded,
                no_details: refused.contains("reasoning_details"),
                model: &request.model.id,
            };
            messages.extend(self.convert(message, scope));
        }
        flush_tool_images(&mut messages, &mut tool_images);

        let mut body = Map::new();
        body.insert("model".into(), json!(request.model.id));
        body.insert("messages".into(), Value::Array(messages));
        body.insert("stream".into(), json!(true));
        body.insert("stream_options".into(), json!({ "include_usage": true }));
        if self.compat.prefill_progress {
            body.insert("return_progress".into(), json!(true));
        }
        if self.compat.prompt_cache && caches_on_request(&request.model.id) {
            body.insert("cache_control".into(), json!({ "type": "ephemeral" }));
        }
        // No limit configured: leave the reply's length to the model.
        if let Some(max_tokens) = request.model.max_tokens {
            body.insert(self.compat.max_tokens_field.clone(), json!(max_tokens));
        }
        if !request.tools.is_empty() {
            let tools: Vec<Value> = request
                .tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters,
                        }
                    })
                })
                .collect();
            body.insert("tools".into(), Value::Array(tools));
        }
        let levels = self.thinking_levels(&request.model.id);
        if !levels.is_empty() {
            let level = request.thinking.nearest(&levels);
            match self.compat.reasoning {
                ReasoningParam::None => {}
                ReasoningParam::Effort => {
                    // `Off` is offered only where the API spells it `none`.
                    let effort = match level {
                        ThinkingLevel::Off => "none",
                        level => level.label(),
                    };
                    body.insert("reasoning_effort".into(), json!(effort));
                }
                ReasoningParam::EnableThinking => {
                    body.insert(
                        "chat_template_kwargs".into(),
                        json!({ "enable_thinking": level != ThinkingLevel::Off }),
                    );
                }
            }
        }
        // Beside the level's field, not inside its branch: the template needs
        // the kwarg to keep the reasoning wherever the level went.
        if self.compat.echo == ReasoningEcho::Template {
            let kwargs = body
                .entry("chat_template_kwargs")
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(map) = kwargs {
                map.entry("preserve_thinking")
                    .or_insert_with(|| json!(true));
            }
        }
        // What the server refused stays out; `extra_body`, the user's own,
        // still goes as written.
        for field in &refused {
            body.remove(*field);
        }
        if let Some(Value::Array(messages)) = body.get_mut("messages") {
            for message in messages.iter_mut().filter_map(Value::as_object_mut) {
                for field in &refused {
                    // One model behind a gateway may demand what another
                    // refused.
                    if !(demanded && *field == "reasoning_content") {
                        message.remove(*field);
                    }
                }
            }
        }
        for (key, value) in &self.compat.extra_body {
            // An object merges into the one already there, so extra
            // `chat_template_kwargs` keep `enable_thinking`.
            match (body.get_mut(key), value) {
                (Some(Value::Object(current)), Value::Object(extra)) => {
                    current.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
                }
                _ => {
                    body.insert(key.clone(), value.clone());
                }
            }
        }
        Value::Object(body)
    }

    /// One message in the wire shape; `scope` says what of an assistant
    /// message's reasoning goes back. An assistant message with nothing to
    /// send — no text, no calls, no reasoning going back — is `None`: servers
    /// reject an assistant message with null content and no calls.
    fn convert(&self, message: &Message, scope: EchoScope<'_>) -> Option<Value> {
        Some(match message {
            // Plain text stays a string, which every compatible server takes;
            // only a message with images needs the list of parts.
            Message::User(user) if user.images().next().is_none() => {
                json!({ "role": "user", "content": user.model_text() })
            }
            Message::User(user) => {
                let mut parts = vec![json!({ "type": "text", "text": user.model_text() })];
                parts.extend(user.images().map(image_part));
                json!({ "role": "user", "content": parts })
            }
            Message::ToolResult(result) => json!({
                "role": "tool",
                "tool_call_id": result.tool_call_id,
                "content": result.plain_text(),
            }),
            Message::Assistant(assistant) => {
                let mut object = Map::new();
                object.insert("role".into(), json!("assistant"));
                let text = assistant.plain_text();
                object.insert(
                    "content".into(),
                    if text.is_empty() {
                        Value::Null
                    } else {
                        json!(text)
                    },
                );
                let calls: Vec<Value> = assistant
                    .tool_calls()
                    .map(|call| {
                        let arguments = match &call.arguments {
                            Value::String(raw) => raw.clone(),
                            other => other.to_string(),
                        };
                        let mut value = json!({
                            "id": call.id,
                            "type": "function",
                            "function": { "name": call.name, "arguments": arguments }
                        });
                        if let Some(extra) = &call.extra_content {
                            value["extra_content"] = extra.clone();
                        }
                        value
                    })
                    .collect();
                if !calls.is_empty() {
                    object.insert("tool_calls".into(), Value::Array(calls));
                }
                let silent = object.len() == 2 && text.is_empty();
                self.echo_reasoning(&mut object, assistant, scope);
                // DeepSeek takes no message of reasoning alone.
                if silent && (scope.demanded || object.len() == 2) {
                    return None;
                }
                Value::Object(object)
            }
        })
    }

    /// Put the reasoning of `assistant` that goes back into its wire `object`.
    fn echo_reasoning(
        &self,
        object: &mut Map<String, Value>,
        assistant: &AssistantMessage,
        scope: EchoScope<'_>,
    ) {
        let reasoning = assistant.thinking_text();
        if scope.in_turn {
            match self.compat.echo {
                ReasoningEcho::None => {}
                // Under both names: llama.cpp and vLLM read
                // `reasoning_content`, Ollama's OpenAI layer only `reasoning`
                // (ollama/ollama#18534) — as both are read from a stream.
                ReasoningEcho::Template if !reasoning.is_empty() => {
                    object.insert("reasoning_content".into(), json!(reasoning));
                    object.insert("reasoning".into(), json!(reasoning));
                }
                ReasoningEcho::Gateway if assistant.model == scope.model => {
                    let details = assistant.content.iter().find_map(|block| match block {
                        AssistantContent::Thinking { details, .. } => details.as_ref(),
                        _ => None,
                    });
                    match details {
                        Some(details) if !scope.no_details => {
                            object.insert("reasoning_details".into(), details.clone());
                        }
                        _ if !reasoning.is_empty() => {
                            object.insert("reasoning".into(), json!(reasoning));
                        }
                        _ => {}
                    }
                }
                ReasoningEcho::Template | ReasoningEcho::Gateway => {}
            }
        }
        // Empty where the answer has none — another model's, or one whose
        // reasoning was pruned: the server checks that the field is there.
        if scope.demanded {
            object.insert("reasoning_content".into(), json!(reasoning));
        }
    }

    fn attempt(
        &self,
        body: &str,
        model: &str,
        on_event: &mut dyn FnMut(StreamEvent),
        cancel: &CancelToken,
    ) -> Result<AssistantMessage, Failure> {
        let response = self.transport.send_json("/chat/completions", body)?;
        read_sse(
            response,
            Accumulator::default(),
            &self.name,
            model,
            on_event,
            cancel,
            |acc, line, on_event| {
                let Some(payload) = Accumulator::payload(line) else {
                    return Line::Continue;
                };
                let Some(data) = payload else {
                    acc.mark_done();
                    return Line::Done;
                };
                match serde_json::from_str::<Value>(data) {
                    Ok(chunk) => {
                        if let Some(error) = chunk.get("error") {
                            return Line::Error {
                                raw: chunk.to_string(),
                                message: error_text(&error.to_string()),
                            };
                        }
                        acc.feed(&chunk, on_event);
                    }
                    Err(error) => log::warn!("skipping malformed SSE chunk ({error}): {data}"),
                }
                Line::Continue
            },
        )
    }
}

impl Provider for OpenAiCompatProvider {
    fn name(&self) -> &str {
        &self.name
    }

    /// The host (and port) of the base URL: `127.0.0.1:10000`,
    /// `openrouter.ai`.
    fn endpoint(&self) -> Option<String> {
        self.transport.endpoint()
    }

    fn thinking_levels(&self, model: &str) -> Vec<ThinkingLevel> {
        match self.compat.reasoning {
            ReasoningParam::None => Vec::new(),
            ReasoningParam::Effort => effort_levels(model),
            ReasoningParam::EnableThinking => vec![ThinkingLevel::Off, ThinkingLevel::High],
        }
    }

    /// `GET /models`, which every OpenAI-compatible server answers with the
    /// ids it serves. One attempt, no retries: a picker is interactive.
    fn list_models(&self) -> Result<Vec<ModelInfo>, String> {
        let body = self.transport.get_json("/models")?;
        parse_model_list(&body)
    }

    fn stream(
        &self,
        request: &Request<'_>,
        on_event: &mut dyn FnMut(StreamEvent),
        cancel: &CancelToken,
    ) -> AssistantMessage {
        let mut body = self.build_body(request);
        let model = request.model.id.as_str();
        with_retries(
            &self.name,
            model,
            self.transport.retry,
            cancel,
            on_event,
            |on_event| loop {
                match self.attempt(&body.to_string(), model, on_event, cancel) {
                    // The server wants a field it did not get, not one gone:
                    // taken for a refusal, the reasoning it demands would be
                    // left out for good.
                    Err(failure) if misses_reasoning(&failure) => {
                        if !learn_demand(&self.transport.base_url, model) {
                            return Err(failure);
                        }
                        body = self.build_body(request);
                    }
                    Err(failure) => {
                        // Only a field not refused before is news: one that
                        // `extra_body` puts back would otherwise go round.
                        if !learn_refusals(&self.refused, &failure, &body, &OPTIONAL_FIELDS, model)
                        {
                            return Err(failure);
                        }
                        body = self.build_body(request);
                    }
                    reply => return reply,
                }
            },
        )
    }
}

impl OpenAiCompatProvider {
    fn refused_fields(&self) -> BTreeSet<&'static str> {
        self.refused.lock_ok().clone()
    }
}

/// The fields a server refused, by the providers that talk to it.
pub(crate) type Refusals = Arc<Mutex<BTreeSet<&'static str>>>;

/// The refusals of the server at `base_url`, shared across the process: each
/// session and side call builds its own provider, and a field one of them
/// learned the server refuses is not tried again by the next. They live as
/// long as the process, so an upgraded server is asked again after a restart.
pub(crate) fn refusals_of(base_url: &str) -> Refusals {
    static SHARED: Mutex<Option<HashMap<String, Refusals>>> = Mutex::new(None);
    let mut shared = SHARED.lock_ok();
    Arc::clone(
        shared
            .get_or_insert_with(HashMap::new)
            .entry(base_url.to_string())
            .or_default(),
    )
}

/// The models that demand their reasoning back, by base URL: DeepSeek's API
/// refuses a request with tools unless every earlier answer carries its
/// `reasoning_content`. By model, as a gateway serves others that do not; for
/// the life of the process, as [`refusals_of`].
static DEMANDS: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

/// Whether `model` at `base_url` is known to demand its reasoning back.
fn demands_reasoning(base_url: &str, model: &str) -> bool {
    DEMANDS
        .lock_ok()
        .contains(&(base_url.to_string(), model.to_string()))
}

/// Note that `model` at `base_url` demands its reasoning back; `false` when
/// that was known, and the failure stands.
fn learn_demand(base_url: &str, model: &str) -> bool {
    let added = DEMANDS
        .lock_ok()
        .insert((base_url.to_string(), model.to_string()));
    if added {
        log::info!("{model} demands its reasoning back; sending all of it from now on");
    }
    added
}

/// Whether `failure` says that `reasoning_content` is missing, rather than
/// unknown. The wordings are DeepSeek's ("must be passed back to the API",
/// "Missing `reasoning_content` field") and Moonshot's ("reasoning_content is
/// missing in assistant tool call message").
fn misses_reasoning(failure: &Failure) -> bool {
    is_rejection(failure)
        && [&failure.message, &failure.detail].into_iter().any(|text| {
            let text = text.to_ascii_lowercase();
            names_field(&text, "reasoning_content")
                && ["passed back", "pass back", "missing"]
                    .iter()
                    .any(|wording| text.contains(wording))
        })
}

/// Whether the server turned the request itself down: a 400 or 422.
fn is_rejection(failure: &Failure) -> bool {
    ["HTTP 400", "HTTP 422"]
        .iter()
        .any(|status| failure.message.starts_with(status))
}

/// Note in `refused` the fields among `optional` that `failure` refuses in
/// `body`, for the request to go again without them; `false` when it names
/// none not refused before, and the failure stands.
pub(crate) fn learn_refusals(
    refused: &Refusals,
    failure: &Failure,
    body: &Value,
    optional: &[&'static str],
    model: &str,
) -> bool {
    let fields = refused_in(failure, body, optional);
    let added = {
        let mut refused = refused.lock_ok();
        fields.iter().filter(|f| refused.insert(**f)).count()
    };
    if added > 0 {
        log::warn!(
            "{model} refused {}; leaving it out from now on",
            fields.join(", ")
        );
    }
    added > 0
}

/// The fields among `optional` of `body` that `failure` refuses: a 400 or
/// 422 whose error names them. Only fields the body carries count, so a
/// rejection can not loop, and a name counts only as a whole word
/// (`reasoning` is not named by `reasoning_effort`).
fn refused_in(failure: &Failure, body: &Value, optional: &[&'static str]) -> Vec<&'static str> {
    if !is_rejection(failure) {
        return Vec::new();
    }
    let carries = |field: &str| {
        body.get(field).is_some()
            || body["messages"]
                .as_array()
                .is_some_and(|messages| messages.iter().any(|m| m.get(field).is_some()))
    };
    optional
        .iter()
        .copied()
        .filter(|field| carries(field))
        .filter(|field| names_field(&failure.message, field) || names_field(&failure.detail, field))
        .collect()
}

/// Whether `text` names `field` as a word of its own.
pub(crate) fn names_field(text: &str, field: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(field).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + field.len()..].chars().next();
        !before.is_some_and(word) && !after.is_some_and(word)
    })
}

impl StreamAccumulator for Accumulator {
    fn received_content(&self) -> bool {
        self.received_content
    }

    fn ended(&self) -> bool {
        Self::ended(self)
    }

    fn finish(
        self,
        provider: &str,
        model: &str,
        stop_override: Option<StopReason>,
        on_event: &mut dyn FnMut(StreamEvent),
    ) -> AssistantMessage {
        Self::finish(self, provider, model, stop_override, on_event)
    }
}

/// An image as an OpenAI content part: a data URL.
fn image_part((media_type, data): (&str, &str)) -> Value {
    json!({
        "type": "image_url",
        "image_url": { "url": format!("data:{media_type};base64,{data}") },
    })
}

/// Close a run of tool results with a user message carrying their images,
/// when they returned any.
fn flush_tool_images(messages: &mut Vec<Value>, images: &mut Vec<Value>) {
    if images.is_empty() {
        return;
    }
    let mut parts =
        vec![json!({ "type": "text", "text": "The images the tool results above returned." })];
    parts.append(images);
    messages.push(json!({ "role": "user", "content": parts }));
}

/// Whether a gateway's `model` caches its prompt only when asked: Anthropic's
/// models (`anthropic/…`, or `~anthropic/…`, OpenRouter's latest-of-a-family
/// alias). The others a gateway serves cache by themselves (OpenAI, DeepSeek,
/// Gemini, Grok, Moonshot) or take breakpoints on message parts only.
fn caches_on_request(model: &str) -> bool {
    model
        .trim_start_matches('~')
        .to_ascii_lowercase()
        .starts_with("anthropic/")
}

/// The `reasoning_effort` values `model` takes, as levels: OpenAI's own
/// models by family (a gateway's `openai/` prefix aside), the three common
/// ones for anything else.
fn effort_levels(model: &str) -> Vec<ThinkingLevel> {
    use ThinkingLevel::{High, Low, Medium, Minimal, Off, XHigh};
    let id = model.to_ascii_lowercase();
    let id = id.rsplit('/').next().unwrap_or(&id);
    let codex = id.contains("codex");
    if let Some(rest) = id.strip_prefix("gpt-5") {
        // `gpt-5`, `gpt-5-mini`: the first generation; `gpt-5.N` after it.
        let minor = rest
            .strip_prefix('.')
            .map(|rest| {
                rest.split(|c: char| !c.is_ascii_digit())
                    .next()
                    .unwrap_or("")
            })
            .and_then(|digits| digits.parse::<u32>().ok());
        return match minor {
            None if codex => vec![Low, Medium, High],
            None => vec![Minimal, Low, Medium, High],
            Some(1) if codex => vec![Low, Medium, High],
            Some(1) => vec![Off, Low, Medium, High],
            Some(_) if codex => vec![Low, Medium, High, XHigh],
            Some(_) if id.contains("pro") => vec![Medium, High, XHigh],
            Some(_) => vec![Off, Low, Medium, High, XHigh],
        };
    }
    if id.starts_with("gpt-6") {
        return if id.contains("pro") {
            vec![Medium, High, XHigh]
        } else {
            vec![Off, Low, Medium, High, XHigh]
        };
    }
    vec![Low, Medium, High]
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;

    use termide_agent_core::{
        AssistantContent, ModelSpec, ToolCall, ToolResultMessage, ToolSpec, Usage, UserMessage,
    };

    use super::*;
    use crate::sse::UNFINISHED_STREAM;
    use crate::test_server::{read_request, serve, serve_raw, sse, status};
    use std::time::Duration;

    #[test]
    fn a_message_with_images_goes_as_parts() {
        let provider = OpenAiCompatProvider::new("p", "http://x/v1/");
        let plain = provider
            .convert(
                &Message::User(UserMessage::text("hi")),
                EchoScope::default(),
            )
            .unwrap();
        assert_eq!(plain, json!({ "role": "user", "content": "hi" }));
        let shot = UserMessage::text("see").with_images(vec![("image/png".into(), "QUJD".into())]);
        let wire = provider
            .convert(&Message::User(shot), EchoScope::default())
            .unwrap();
        assert_eq!(
            wire["content"],
            json!([
                { "type": "text", "text": "see" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,QUJD" } },
            ])
        );
    }

    #[test]
    fn tool_result_images_follow_the_run_of_results_in_a_user_message() {
        let provider = OpenAiCompatProvider::new("p", "http://x/v1/");
        let call = |id: &str| ToolCall {
            id: id.into(),
            name: "read".into(),
            arguments: json!({}),
            extra_content: None,
        };
        let shot = ToolResultMessage::text(&call("c1"), "Image shot.png")
            .with_images(vec![("image/png".into(), "QUJD".into())]);
        let messages = vec![
            Message::ToolResult(shot),
            Message::ToolResult(ToolResultMessage::text(&call("c2"), "text")),
            Message::User(UserMessage::text("next")),
        ];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let body = provider.build_body(&request);
        let wire = body["messages"].as_array().unwrap();
        let roles: Vec<&str> = wire.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["tool", "tool", "user", "user"]);
        assert_eq!(wire[0]["content"], "Image shot.png");
        assert_eq!(
            wire[2]["content"][1],
            json!({ "type": "image_url", "image_url": { "url": "data:image/png;base64,QUJD" } })
        );
        assert_eq!(wire[3]["content"], "next");
    }

    fn model() -> ModelSpec {
        ModelSpec {
            reasoning_budget: None,
            provider: "test".into(),
            id: "qwen".into(),
            context_window: 32_000,
            max_tokens: Some(512),
            thinking: ThinkingLevel::Off,
        }
    }

    fn provider(url: &str) -> OpenAiCompatProvider {
        OpenAiCompatProvider::new("test", url)
            .with_api_key(Some("secret".into()))
            .with_retry(RetryPolicy {
                max_attempts: 3,
                base_delay: Duration::from_millis(10),
            })
    }

    #[test]
    fn an_unlimited_turn_sends_no_output_bound() {
        let provider = OpenAiCompatProvider::new("p", "http://x/v1/");
        let model = ModelSpec {
            max_tokens: None,
            ..model()
        };
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let request = Request {
            model: &model,
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let body = provider.build_body(&request);
        assert!(body.get("max_tokens").is_none(), "{body}");
    }

    #[test]
    fn body_has_openai_shape_and_honours_compat() {
        let mut compat = Compat {
            reasoning: ReasoningParam::Effort,
            echo: ReasoningEcho::Template,
            prefill_progress: true,
            ..Compat::default()
        };
        compat.extra_body.insert("temperature".into(), json!(0.2));
        let provider = OpenAiCompatProvider::new("p", "http://x/v1/").with_compat(compat);
        let call = ToolCall {
            id: "c1".into(),
            name: "read".into(),
            arguments: json!({ "path": "a" }),
            extra_content: None,
        };
        let messages = vec![
            Message::User(UserMessage::text("hi")),
            Message::Assistant(AssistantMessage {
                content: vec![
                    AssistantContent::thinking("hmm"),
                    AssistantContent::ToolCall(call.clone()),
                ],
                stop_reason: StopReason::ToolUse,
                usage: Usage::default(),
                provider: "p".into(),
                model: "m".into(),
                error_message: None,
                failure: None,
                timestamp: 0,
            }),
            Message::ToolResult(ToolResultMessage::text(&call, "contents")),
        ];
        let tools = vec![ToolSpec {
            name: "read".into(),
            description: "Read".into(),
            parameters: json!({ "type": "object" }),
        }];
        let request = Request {
            model: &model(),
            system_prompt: "You are terse.",
            messages: &messages,
            tools: &tools,
            thinking: ThinkingLevel::High,
        };
        let body = provider.build_body(&request);

        assert_eq!(body["model"], "qwen");
        assert_eq!(body["stream"], true);
        assert_eq!(body["max_tokens"], 512);
        assert_eq!(body["reasoning_effort"], "high");
        assert_eq!(body["temperature"], 0.2);
        assert_eq!(body["return_progress"], true);
        assert_eq!(body["tools"][0]["function"]["name"], "read");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[1], json!({ "role": "user", "content": "hi" }));
        assert_eq!(messages[2]["role"], "assistant");
        assert!(messages[2]["content"].is_null());
        assert_eq!(messages[2]["reasoning_content"], "hmm");
        assert_eq!(
            messages[2]["tool_calls"][0]["function"]["arguments"],
            "{\"path\":\"a\"}"
        );
        assert_eq!(
            messages[3],
            json!({ "role": "tool", "tool_call_id": "c1", "content": "contents" })
        );

        let plain = OpenAiCompatProvider::new("p", "http://x/v1").build_body(&request);
        assert!(plain.get("return_progress").is_none());
        assert!(plain.get("reasoning_effort").is_none());
        assert!(plain["messages"][2].get("reasoning_content").is_none());
    }

    #[test]
    fn a_gateway_is_asked_to_cache_the_models_that_cache_only_on_request() {
        let gateway =
            OpenAiCompatProvider::new("p", "https://openrouter.ai/api/v1").with_compat(Compat {
                prompt_cache: true,
                ..Compat::default()
            });
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let body = |provider: &OpenAiCompatProvider, id: &str| {
            let model = ModelSpec {
                id: id.into(),
                ..model()
            };
            provider.build_body(&Request {
                model: &model,
                system_prompt: "s",
                messages: &messages,
                tools: &[],
                thinking: ThinkingLevel::Off,
            })
        };
        for id in [
            "anthropic/claude-sonnet-5",
            "~anthropic/claude-sonnet-latest",
        ] {
            assert_eq!(
                body(&gateway, id)["cache_control"],
                json!({ "type": "ephemeral" }),
                "{id}"
            );
        }
        // Models that cache by themselves, and servers not asked to.
        assert!(body(&gateway, "openai/gpt-6-luna")
            .get("cache_control")
            .is_none());
        let plain = OpenAiCompatProvider::new("p", "http://x/v1");
        assert!(body(&plain, "anthropic/claude-sonnet-5")
            .get("cache_control")
            .is_none());
    }

    #[test]
    fn openai_models_offer_their_own_effort_values() {
        use ThinkingLevel::{High, Low, Medium, Minimal, Off, XHigh};
        let provider = OpenAiCompatProvider::new("p", "http://x/v1").with_compat(Compat {
            reasoning: ReasoningParam::Effort,
            ..Compat::default()
        });
        let levels = |id: &str| provider.thinking_levels(id);
        assert_eq!(levels("gpt-5-mini"), vec![Minimal, Low, Medium, High]);
        assert_eq!(levels("gpt-5.1"), vec![Off, Low, Medium, High]);
        assert_eq!(levels("gpt-5.1-codex"), vec![Low, Medium, High]);
        assert_eq!(
            levels("openai/gpt-5.4"),
            vec![Off, Low, Medium, High, XHigh]
        );
        assert_eq!(levels("gpt-5.5-pro"), vec![Medium, High, XHigh]);
        assert_eq!(levels("gpt-5.2-codex"), vec![Low, Medium, High, XHigh]);
        assert_eq!(levels("o4-mini"), vec![Low, Medium, High]);
        assert_eq!(levels("gpt-oss-120b"), vec![Low, Medium, High]);

        let messages = vec![Message::User(UserMessage::text("hi"))];
        let body = |id: &str, thinking| {
            provider.build_body(&Request {
                model: &ModelSpec {
                    id: id.into(),
                    ..model()
                },
                system_prompt: "",
                messages: &messages,
                tools: &[],
                thinking,
            })
        };
        assert_eq!(
            body("gpt-5.4", ThinkingLevel::Off)["reasoning_effort"],
            "none"
        );
        // Where off is not a value, the least is sent; max falls to xhigh.
        assert_eq!(body("o3", ThinkingLevel::Off)["reasoning_effort"], "low");
        assert_eq!(
            body("gpt-5.4", ThinkingLevel::Max)["reasoning_effort"],
            "xhigh"
        );
    }

    #[test]
    fn a_chat_template_switch_turns_reasoning_on_or_off() {
        let provider = OpenAiCompatProvider::new("p", "http://x/v1").with_compat(Compat {
            reasoning: ReasoningParam::EnableThinking,
            ..Compat::default()
        });
        assert_eq!(
            provider.thinking_levels("qwen"),
            vec![ThinkingLevel::Off, ThinkingLevel::High]
        );
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let body = |thinking| {
            provider.build_body(&Request {
                model: &model(),
                system_prompt: "",
                messages: &messages,
                tools: &[],
                thinking,
            })
        };
        assert_eq!(
            body(ThinkingLevel::Medium)["chat_template_kwargs"],
            json!({ "enable_thinking": true })
        );
        assert_eq!(
            body(ThinkingLevel::Off)["chat_template_kwargs"],
            json!({ "enable_thinking": false })
        );
        let silent = OpenAiCompatProvider::new("p", "http://x/v1");
        assert!(silent.thinking_levels("qwen").is_empty());
    }

    #[test]
    fn a_chat_template_keeps_the_reasoning_sent_back() {
        let mut compat = Compat {
            reasoning: ReasoningParam::EnableThinking,
            echo: ReasoningEcho::Template,
            ..Compat::default()
        };
        compat.extra_body.insert(
            "chat_template_kwargs".into(),
            json!({ "clear_thinking": false }),
        );
        let provider = OpenAiCompatProvider::new("p", "http://x/v1").with_compat(compat);
        let messages = vec![
            Message::User(UserMessage::text("hi")),
            Message::Assistant(AssistantMessage {
                content: vec![
                    AssistantContent::thinking("plan"),
                    AssistantContent::Text { text: "ok".into() },
                ],
                stop_reason: StopReason::Stop,
                usage: Usage::default(),
                provider: "p".into(),
                model: "m".into(),
                error_message: None,
                failure: None,
                timestamp: 0,
            }),
            Message::User(UserMessage::text("go on")),
            Message::Assistant(AssistantMessage {
                content: vec![AssistantContent::thinking("check")],
                stop_reason: StopReason::Stop,
                usage: Usage::default(),
                provider: "p".into(),
                model: "m".into(),
                error_message: None,
                failure: None,
                timestamp: 0,
            }),
        ];
        let body = provider.build_body(&Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::High,
        });
        // The extra kwargs merge in rather than replace the switch.
        assert_eq!(
            body["chat_template_kwargs"],
            json!({ "enable_thinking": true, "preserve_thinking": true, "clear_thinking": false })
        );
        // An earlier turn's reasoning stays behind: it would only cost tokens.
        let earlier = &body["messages"][1];
        assert_eq!(earlier["content"], "ok");
        assert!(earlier.get("reasoning_content").is_none(), "{earlier}");
        assert!(earlier.get("reasoning").is_none(), "{earlier}");
        // The current turn's goes under both names, Ollama's among them.
        assert_eq!(body["messages"][3]["reasoning_content"], "check");
        assert_eq!(body["messages"][3]["reasoning"], "check");
    }

    #[test]
    fn an_assistant_message_with_nothing_to_send_is_left_out() {
        let reply = |content: Vec<AssistantContent>| {
            Message::Assistant(AssistantMessage {
                content,
                stop_reason: StopReason::Stop,
                usage: Usage::default(),
                provider: "p".into(),
                model: "m".into(),
                error_message: None,
                failure: None,
                timestamp: 0,
            })
        };
        let messages = vec![
            Message::User(UserMessage::text("hi")),
            reply(vec![]),
            Message::User(UserMessage::text("again")),
            reply(vec![AssistantContent::thinking("only thought")]),
        ];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        // Reasoning not sent back: neither reply has anything to carry.
        let quiet = OpenAiCompatProvider::new("p", "http://x/v1");
        let body = quiet.build_body(&request);
        let roles: Vec<&str> = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["user", "user"]);
        // Sent back, the current turn's reasoning-only reply goes.
        let echoing = OpenAiCompatProvider::new("p", "http://x/v1").with_compat(Compat {
            echo: ReasoningEcho::Template,
            ..Compat::default()
        });
        let body = echoing.build_body(&request);
        let wire = body["messages"].as_array().unwrap();
        assert_eq!(wire.len(), 3);
        assert_eq!(wire[2]["reasoning_content"], "only thought");
    }

    /// The echo reaches the chat template even where the reasoning level went
    /// elsewhere: llama.cpp drops the reasoning unless asked to keep it.
    #[test]
    fn preserve_thinking_rides_on_the_echo_not_on_the_level() {
        let messages = vec![
            Message::User(UserMessage::text("hi")),
            Message::Assistant(AssistantMessage {
                content: vec![AssistantContent::thinking("plan")],
                stop_reason: StopReason::Stop,
                usage: Usage::default(),
                provider: "p".into(),
                model: "m".into(),
                error_message: None,
                failure: None,
                timestamp: 0,
            }),
        ];
        let body_at = |reasoning, echo| {
            let provider = OpenAiCompatProvider::new("p", "http://x/v1").with_compat(Compat {
                reasoning,
                echo,
                ..Compat::default()
            });
            provider.build_body(&Request {
                model: &model(),
                system_prompt: "",
                messages: &messages,
                tools: &[],
                thinking: ThinkingLevel::High,
            })
        };

        // No field for the level: the echo still asks the template to keep it.
        let unserved = body_at(ReasoningParam::None, ReasoningEcho::Template);
        assert_eq!(
            unserved["chat_template_kwargs"],
            json!({ "preserve_thinking": true })
        );
        assert_eq!(unserved["messages"][1]["reasoning_content"], "plan");

        // Effort takes the level; the kwarg comes along, not instead.
        let effort = body_at(ReasoningParam::Effort, ReasoningEcho::Template);
        assert_eq!(effort["reasoning_effort"], "high");
        assert_eq!(
            effort["chat_template_kwargs"],
            json!({ "preserve_thinking": true })
        );

        // The switch stays in the template's own field untouched.
        let thinking = body_at(ReasoningParam::EnableThinking, ReasoningEcho::Template);
        assert_eq!(
            thinking["chat_template_kwargs"],
            json!({ "enable_thinking": true, "preserve_thinking": true })
        );

        // Off asks for nothing.
        for reasoning in [
            ReasoningParam::None,
            ReasoningParam::Effort,
            ReasoningParam::EnableThinking,
        ] {
            let body = body_at(reasoning, ReasoningEcho::None);
            assert!(
                body["messages"][1].get("reasoning_content").is_none(),
                "{reasoning:?} echoes reasoning"
            );
            if reasoning != ReasoningParam::EnableThinking {
                assert!(
                    body.get("chat_template_kwargs").is_none(),
                    "{reasoning:?} sends kwargs unasked"
                );
            }
        }

        // `extra_body` merges last, so the user can still take it back.
        let mut compat = Compat {
            reasoning: ReasoningParam::None,
            echo: ReasoningEcho::Template,
            ..Compat::default()
        };
        compat.extra_body.insert(
            "chat_template_kwargs".into(),
            json!({ "preserve_thinking": false }),
        );
        let refused = OpenAiCompatProvider::new("p", "http://x/v1")
            .with_compat(compat)
            .build_body(&Request {
                model: &model(),
                system_prompt: "",
                messages: &messages,
                tools: &[],
                thinking: ThinkingLevel::High,
            });
        assert_eq!(
            refused["chat_template_kwargs"],
            json!({ "preserve_thinking": false })
        );
    }

    #[test]
    fn a_calls_extra_content_goes_back_with_it() {
        // Gemini's OpenAI-compatible endpoint signs a call in `extra_content`
        // and refuses the next request unless the call carries it again.
        let transcript = r#"data: {"choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"extra_content":{"google":{"thought_signature":"sig"}},"function":{"arguments":"{\"path\":\"x\"}","name":"read"},"id":"function-call-1","type":"function"}]},"finish_reason":"tool_calls"}]}

data: [DONE]
"#;
        let (url, _) = serve(vec![sse(transcript)]);
        let provider = provider(&url);
        let mut messages = vec![Message::User(UserMessage::text("read x"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let message = provider.stream(&request, &mut |_| {}, &CancelToken::new());
        let extra = json!({ "google": { "thought_signature": "sig" } });
        let call = message.tool_calls().next().unwrap().clone();
        assert_eq!(call.extra_content.as_ref(), Some(&extra), "{message:?}");

        messages.push(Message::Assistant(message));
        messages.push(Message::ToolResult(ToolResultMessage::text(
            &call, "contents",
        )));
        let body = provider.build_body(&Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        });
        let sent = &body["messages"][1]["tool_calls"][0];
        assert_eq!(sent["extra_content"], extra);
        assert_eq!(sent["id"], "function-call-1");
    }

    #[test]
    fn streams_a_tool_call_over_http_with_auth_header() {
        let transcript = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Sure\"}}]}\n\n\
data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c9\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\\\"x\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n\
data: [DONE]\n";
        let (url, bodies) = serve(vec![sse(transcript)]);
        let provider = provider(&url);
        let messages = vec![Message::User(UserMessage::text("read x"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let mut events = Vec::new();
        let message = provider.stream(&request, &mut |e| events.push(e), &CancelToken::new());

        assert_eq!(message.stop_reason, StopReason::ToolUse, "{message:?}");
        assert_eq!(message.plain_text(), "Sure");
        assert_eq!(message.tool_calls().next().unwrap().arguments["path"], "x");
        assert_eq!(message.provider, "test");
        assert!(events.contains(&StreamEvent::TextDelta("Sure".into())));
        let body: Value = serde_json::from_str(&bodies.lock().unwrap()[0]).unwrap();
        assert_eq!(body["messages"][0]["content"], "read x");
        assert!(body.get("tools").is_none());
    }

    /// The identification headers go where the connection was switched on to
    /// send them and nowhere else; the endpoint's own headers are untouched.
    #[test]
    fn a_connection_asked_to_identify_names_termide_and_another_does_not() {
        let transcript = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n\
data: [DONE]\n";
        let ask = |attribution: Option<Attribution>| {
            let (url, seen) = serve_raw(vec![sse(transcript)]);
            let provider = provider(&url).with_attribution(attribution);
            let messages = vec![Message::User(UserMessage::text("hi"))];
            let request = Request {
                model: &model(),
                system_prompt: "",
                messages: &messages,
                tools: &[],
                thinking: ThinkingLevel::Off,
            };
            let message = provider.stream(&request, &mut |_| {}, &CancelToken::new());
            assert_eq!(message.plain_text(), "ok");
            let raw = seen.lock().unwrap()[0].clone();
            (raw.clone(), raw.to_ascii_lowercase())
        };

        let (identified, identified_ci) = ask(Some(Attribution {
            referer: "https://github.com/termide/termide",
            title: "Termide",
            categories: "cli-agent,programming-app",
        }));
        // As the service spells them, so its own parsing finds them.
        assert!(
            identified.contains("HTTP-Referer: https://github.com/termide/termide"),
            "{identified}"
        );
        assert!(
            identified.contains("X-OpenRouter-Title: Termide"),
            "{identified}"
        );
        assert!(
            identified.contains("X-OpenRouter-Categories: cli-agent,programming-app"),
            "{identified}"
        );
        assert!(
            identified_ci.contains("authorization: bearer secret"),
            "{identified_ci}"
        );

        // A service that takes no categories.
        let (titled, titled_ci) = ask(Some(Attribution {
            referer: "https://github.com/termide/termide",
            title: "Termide",
            categories: "",
        }));
        assert!(titled.contains("X-OpenRouter-Title: Termide"), "{titled}");
        assert!(
            !titled_ci.contains("x-openrouter-categories"),
            "{titled_ci}"
        );

        let (_, unattributed_ci) = ask(None);
        assert!(
            !unattributed_ci.contains("http-referer"),
            "{unattributed_ci}"
        );
        assert!(
            !unattributed_ci.contains("x-openrouter"),
            "{unattributed_ci}"
        );
        assert!(
            unattributed_ci.contains("authorization: bearer secret"),
            "{unattributed_ci}"
        );
    }

    #[test]
    fn transient_status_is_retried_then_succeeds() {
        let ok = sse("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"back\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n");
        let (url, bodies) = serve(vec![
            status(503, "{\"error\":{\"message\":\"overloaded\"}}"),
            ok,
        ]);
        let provider = provider(&url);
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let mut events = Vec::new();
        let message = provider.stream(&request, &mut |e| events.push(e), &CancelToken::new());

        assert_eq!(message.stop_reason, StopReason::Stop, "{message:?}");
        assert_eq!(message.plain_text(), "back");
        assert_eq!(bodies.lock().unwrap().len(), 2);
        assert!(events.iter().any(|e| matches!(
            e,
            StreamEvent::Retry { attempt: 1, max_attempts: 3, error, .. } if error.contains("overloaded")
        )));
    }

    /// A stream that closes before its end is asked again while it brought
    /// nothing, and ends as an error once it brought part of an answer.
    #[test]
    fn a_stream_that_closes_before_its_end_is_retried_or_fails() {
        let empty =
            sse("data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\"}}]}\n\n");
        let partial =
            sse("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Half\"}}]}\n\n");
        let (url, bodies) = serve(vec![empty, partial]);
        let provider = provider(&url);
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let mut events = Vec::new();
        let message = provider.stream(&request, &mut |e| events.push(e), &CancelToken::new());

        assert_eq!(bodies.lock().unwrap().len(), 2);
        assert!(events.iter().any(|e| matches!(
            e,
            StreamEvent::Retry { error, .. } if error == UNFINISHED_STREAM
        )));
        assert_eq!(message.stop_reason, StopReason::Error, "{message:?}");
        assert_eq!(message.error_message.as_deref(), Some(UNFINISHED_STREAM));
        assert_eq!(message.plain_text(), "Half");
    }

    /// A server that refuses a field termide adds gets the request again
    /// without it, at once, and later requests leave it out from the start;
    /// fields it took keep going.
    #[test]
    fn a_refused_field_is_dropped_and_stays_dropped() {
        let ok = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n";
        let (url, bodies) = serve(vec![
            // OpenAI's wording for an unknown argument.
            status(
                400,
                "{\"error\":{\"message\":\"Unrecognized request argument supplied: chat_template_kwargs\"}}",
            ),
            // vLLM's: the field only in the error's location.
            status(
                422,
                "{\"object\":\"error\",\"message\":\"Extra inputs are not permitted\",\"detail\":[{\"loc\":[\"body\",\"messages\",1,\"reasoning\"]}]}",
            ),
            sse(ok),
            sse(ok),
            sse(ok),
        ]);
        let compat = Compat {
            reasoning: ReasoningParam::EnableThinking,
            echo: ReasoningEcho::Template,
            ..Compat::default()
        };
        let provider = provider(&url).with_compat(compat.clone());
        let messages = vec![
            Message::User(UserMessage::text("hi")),
            Message::Assistant(AssistantMessage {
                content: vec![AssistantContent::thinking("plan")],
                stop_reason: StopReason::Stop,
                usage: Usage::default(),
                provider: "p".into(),
                model: "m".into(),
                error_message: None,
                failure: None,
                timestamp: 0,
            }),
        ];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::High,
        };
        let first = provider.stream(&request, &mut |_| {}, &CancelToken::new());
        assert_eq!(first.plain_text(), "done", "{first:?}");
        let second = provider.stream(&request, &mut |_| {}, &CancelToken::new());
        assert_eq!(second.plain_text(), "done", "{second:?}");
        // Another session's provider on the same server knows it already.
        let next_session =
            super::OpenAiCompatProvider::new("test", url.clone()).with_compat(compat);
        let third = next_session.stream(&request, &mut |_| {}, &CancelToken::new());
        assert_eq!(third.plain_text(), "done", "{third:?}");

        let bodies: Vec<Value> = bodies
            .lock()
            .unwrap()
            .iter()
            .map(|b| serde_json::from_str(b).unwrap())
            .collect();
        assert_eq!(bodies.len(), 5);
        assert!(bodies[0].get("chat_template_kwargs").is_some());
        assert!(bodies[1].get("chat_template_kwargs").is_none());
        assert_eq!(bodies[1]["messages"][1]["reasoning"], "plan");
        // The third went out without either, the rest from the start.
        for body in &bodies[2..] {
            assert!(body.get("chat_template_kwargs").is_none(), "{body}");
            assert!(body["messages"][1].get("reasoning").is_none(), "{body}");
            assert_eq!(body["messages"][1]["reasoning_content"], "plan");
        }
    }

    fn reply(model: &str, content: Vec<AssistantContent>) -> Message {
        Message::Assistant(AssistantMessage {
            content,
            stop_reason: StopReason::ToolUse,
            usage: Usage::default(),
            provider: "p".into(),
            model: model.into(),
            error_message: None,
            failure: None,
            timestamp: 0,
        })
    }

    fn read_call(id: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: "read".into(),
            arguments: json!({}),
            extra_content: None,
        }
    }

    /// DeepSeek's API wants the reasoning of every earlier answer, and says
    /// so in an error that names the field: it goes back whole from then on,
    /// to that model alone, rather than being taken for refused.
    #[test]
    fn a_server_that_demands_reasoning_back_gets_all_of_it() {
        let ok = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n";
        let demand = "{\"error\":{\"message\":\"The `reasoning_content` in the thinking mode must be passed back to the API.\"}}";
        for echo in [
            ReasoningEcho::None,
            ReasoningEcho::Template,
            ReasoningEcho::Gateway,
        ] {
            let (url, bodies) = serve(vec![status(400, demand), sse(ok), sse(ok), sse(ok)]);
            let provider = provider(&url).with_compat(Compat {
                echo,
                ..Compat::default()
            });
            let messages = vec![
                Message::User(UserMessage::text("one")),
                reply(
                    "qwen",
                    vec![
                        AssistantContent::thinking("first"),
                        AssistantContent::ToolCall(read_call("c1")),
                    ],
                ),
                Message::ToolResult(ToolResultMessage::text(&read_call("c1"), "x")),
                reply("other", vec![AssistantContent::Text { text: "ok".into() }]),
                reply("qwen", vec![AssistantContent::thinking("cut short")]),
                Message::User(UserMessage::text("two")),
                reply(
                    "qwen",
                    vec![
                        AssistantContent::thinking("second"),
                        AssistantContent::ToolCall(read_call("c2")),
                    ],
                ),
                Message::ToolResult(ToolResultMessage::text(&read_call("c2"), "y")),
            ];
            let ask = |id: &str| {
                let model = ModelSpec {
                    id: id.into(),
                    ..model()
                };
                let request = Request {
                    model: &model,
                    system_prompt: "",
                    messages: &messages,
                    tools: &[],
                    thinking: ThinkingLevel::High,
                };
                let answer = provider.stream(&request, &mut |_| {}, &CancelToken::new());
                assert_eq!(answer.plain_text(), "done", "{echo:?}: {answer:?}");
            };
            ask("qwen");
            ask("qwen");
            ask("another-model");

            let sent: Vec<Vec<Value>> = bodies
                .lock()
                .unwrap()
                .iter()
                .map(|body| {
                    let body: Value = serde_json::from_str(body).unwrap();
                    let messages = body["messages"].as_array().unwrap();
                    messages
                        .iter()
                        .filter(|m| m["role"] == "assistant")
                        .map(|m| m["reasoning_content"].clone())
                        .collect()
                })
                .collect();
            assert_eq!(sent.len(), 4, "{echo:?}");
            // An answer with no reasoning says so; one of reasoning alone,
            // which the API does not take, stays out.
            let all = vec![json!("first"), json!(""), json!("second")];
            assert_eq!(sent[1], all, "{echo:?}");
            assert_eq!(sent[2], all, "{echo:?}");
            assert!(sent[3][0].is_null(), "{echo:?}: {:?}", sent[3]);
        }
    }

    /// A demand that stands after the reasoning went back is an error to
    /// show, not a round trip to repeat.
    #[test]
    fn a_demand_for_reasoning_is_met_once() {
        let demand = "{\"error\":{\"message\":\"Missing `reasoning_content` field in the assistant message at message index 1\"}}";
        let (url, bodies) = serve(vec![status(400, demand), status(400, demand)]);
        let provider = provider(&url);
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::High,
        };
        let answer = provider.stream(&request, &mut |_| {}, &CancelToken::new());
        assert_eq!(answer.stop_reason, StopReason::Error);
        assert_eq!(bodies.lock().unwrap().len(), 2);
        assert!(provider.refused_fields().is_empty());
    }

    #[test]
    fn a_gateway_gets_the_turns_reasoning_as_it_sent_it() {
        let details = json!([{ "type": "reasoning.text", "text": "plan", "signature": "sig" }]);
        let detailed = || AssistantContent::Thinking {
            text: "plan".into(),
            signature: None,
            redacted: false,
            details: Some(details.clone()),
        };
        let call = || AssistantContent::ToolCall(read_call("c"));
        let messages = vec![
            Message::User(UserMessage::text("one")),
            reply("qwen", vec![detailed(), call()]),
            Message::User(UserMessage::text("two")),
            reply("qwen", vec![detailed(), call()]),
            reply("qwen", vec![AssistantContent::thinking("plain"), call()]),
            reply("other", vec![detailed(), call()]),
        ];
        let gateway =
            OpenAiCompatProvider::new("p", "http://gateway.test/v1").with_compat(Compat {
                reasoning: ReasoningParam::Effort,
                echo: ReasoningEcho::Gateway,
                ..Compat::default()
            });
        let build = || {
            gateway.build_body(&Request {
                model: &model(),
                system_prompt: "",
                messages: &messages,
                tools: &[],
                thinking: ThinkingLevel::High,
            })
        };
        let body = build();
        assert!(body.get("chat_template_kwargs").is_none(), "{body}");
        let sent = |body: &Value, at: usize| {
            let message = &body["messages"][at];
            (
                message["reasoning_details"].clone(),
                message["reasoning"].clone(),
            )
        };
        assert_eq!(sent(&body, 1), (Value::Null, Value::Null), "earlier turn");
        assert_eq!(sent(&body, 3), (details.clone(), Value::Null));
        assert_eq!(sent(&body, 4), (Value::Null, json!("plain")));
        assert_eq!(sent(&body, 5), (Value::Null, Value::Null), "another model");

        // A gateway that refuses the details gets the text.
        gateway.refused.lock_ok().insert("reasoning_details");
        assert_eq!(sent(&build(), 3), (Value::Null, json!("plan")));
    }

    #[test]
    fn a_field_is_named_only_as_a_word_of_its_own() {
        assert!(names_field("unknown field: reasoning", "reasoning"));
        assert!(names_field("('body', 'reasoning')", "reasoning"));
        assert!(!names_field(
            "reasoning_effort is not supported",
            "reasoning"
        ));
        assert!(!names_field("no reasoning_content here", "reasoning"));
        assert!(names_field(
            "no reasoning_content here",
            "reasoning_content"
        ));
    }

    #[test]
    fn client_errors_are_not_retried_and_surface_the_message() {
        let (url, bodies) = serve(vec![status(
            400,
            "{\"error\":{\"message\":\"Model 'x' failed to load\"}}",
        )]);
        let provider = provider(&url);
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let message = provider.stream(&request, &mut |_| {}, &CancelToken::new());

        assert_eq!(message.stop_reason, StopReason::Error);
        assert!(message
            .error_message
            .as_deref()
            .unwrap()
            .contains("HTTP 400"));
        assert!(message
            .error_message
            .as_deref()
            .unwrap()
            .contains("failed to load"));
        assert_eq!(bodies.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_limit_that_resets_later_is_not_waited_out_inline() {
        let body =
            "{\"error\":{\"message\":\"Rate limit reached\",\"code\":\"rate_limit_exceeded\"}}";
        let response = format!(
            "HTTP/1.1 429 X\r\nContent-Type: application/json\r\nRetry-After: 3600\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (url, bodies) = serve(vec![response]);
        let provider = provider(&url);
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let message = provider.stream(&request, &mut |_| {}, &CancelToken::new());

        assert_eq!(bodies.lock().unwrap().len(), 1);
        let failure = message.failure.expect("the failure is classified");
        assert_eq!(failure.kind, termide_agent_core::FailureKind::RateLimited);
        assert!(failure.resets_at.is_some());
    }

    #[test]
    fn connection_refused_exhausts_retries() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        drop(listener);
        let provider = provider(&url);
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let mut retries = 0;
        let message = provider.stream(
            &request,
            &mut |e| {
                if matches!(e, StreamEvent::Retry { .. }) {
                    retries += 1;
                }
            },
            &CancelToken::new(),
        );
        assert_eq!(message.stop_reason, StopReason::Error);
        assert_eq!(retries, 2);
        assert!(message.error_message.unwrap().contains("transport error"));
    }

    #[test]
    fn cancellation_mid_stream_returns_partial_content_as_aborted() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let cancel = CancelToken::new();
        let canceller = cancel.clone();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = read_request(&mut stream);
            let head =
                sse("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n");
            stream.write_all(head.as_bytes()).unwrap();
            stream.flush().unwrap();
            std::thread::sleep(Duration::from_millis(100));
            canceller.cancel();
            // Keep the connection open long enough for the reader to notice.
            std::thread::sleep(Duration::from_millis(500));
            stream
                .write_all(
                    b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\" more\"}}]}\n\n",
                )
                .unwrap();
        });
        let provider = provider(&url);
        let messages = vec![Message::User(UserMessage::text("hi"))];
        let request = Request {
            model: &model(),
            system_prompt: "",
            messages: &messages,
            tools: &[],
            thinking: ThinkingLevel::Off,
        };
        let message = provider.stream(&request, &mut |_| {}, &cancel);
        assert_eq!(message.stop_reason, StopReason::Aborted);
        assert_eq!(message.plain_text(), "partial");
    }
    #[test]
    fn model_list_is_fetched_from_get_models() {
        let (url, _bodies) = serve(vec![status(
            200,
            r#"{"object":"list","data":[{"id":"qwen","object":"model","max_model_len":32000},{"id":"llama"},{"id":"qwen"}]}"#,
        )]);
        let models = provider(&url).list_models().unwrap();
        assert_eq!(
            models,
            vec![
                ModelInfo {
                    id: "llama".into(),
                    name: None,
                    context_window: None
                },
                ModelInfo {
                    id: "qwen".into(),
                    name: None,
                    context_window: Some(32_000)
                },
            ]
        );

        let (url, _bodies) = serve(vec![status(
            404,
            r#"{"error":{"message":"no such route"}}"#,
        )]);
        let error = provider(&url).list_models().unwrap_err();
        assert_eq!(error, "HTTP 404: no such route");
    }

    #[test]
    fn the_endpoint_is_the_host_of_the_base_url() {
        assert_eq!(
            OpenAiCompatProvider::new("p", "http://127.0.0.1:10000/v1").endpoint(),
            Some("127.0.0.1:10000".to_string())
        );
        assert_eq!(
            OpenAiCompatProvider::new("p", "https://openrouter.ai/api/v1/").endpoint(),
            Some("openrouter.ai".to_string())
        );
    }
}
