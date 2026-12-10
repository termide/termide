//! Fakes for tests of the agent and of the crates built on it: a
//! [`ScriptedProvider`] that replays canned replies, and [`null_backend!`],
//! which writes a [`crate::Backend`]'s required methods for a fake that has
//! nothing behind them. Built for this crate's tests and, through the
//! `test-support` feature, for other crates' dev-dependencies.

#![expect(
    clippy::unwrap_used,
    reason = "a test fake: a poisoned lock means a test already panicked"
)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};

use serde_json::Value;

use crate::cancel::CancelToken;
use crate::message::{AssistantContent, AssistantMessage, Message, StopReason, ToolCall, Usage};
use crate::provider::{ModelInfo, Provider, Request, StreamEvent, ThinkingLevel};

/// Replays scripted assistant messages and records every request, so tests
/// can assert what the model would have seen. A call past the script
/// answers with an error.
#[derive(Default)]
pub struct ScriptedProvider {
    responses: Mutex<VecDeque<AssistantMessage>>,
    /// The name it goes by; `scripted` when not set.
    name: Option<String>,
    /// What [`Provider::list_models`] answers; the trait's default when not
    /// set.
    models: Option<Result<Vec<ModelInfo>, String>>,
    /// Whether a call is a bug in the test: `stream` panics.
    never_called: bool,
    /// Holds the next call until something is sent or the sender dropped.
    gate: Mutex<Option<mpsc::Receiver<()>>>,
    /// The transcript each call was sent.
    pub seen: Mutex<Vec<Vec<Message>>>,
    /// Cancel the run from inside the stream on the n-th call (0-based).
    pub cancel_on_call: Option<usize>,
    /// The model id each call asked for.
    pub models_seen: Mutex<Vec<String>>,
    /// The reasoning level each call asked for.
    pub thinking_seen: Mutex<Vec<ThinkingLevel>>,
    /// The reasoning levels it says the model accepts.
    pub levels: Vec<ThinkingLevel>,
    /// The system prompt each call went out with.
    pub prompts_seen: Mutex<Vec<String>>,
    /// Set once a call has started, so a test can act while it is held.
    pub entered: AtomicBool,
    /// Set when a held call found its run stopped on release.
    pub aborted: AtomicBool,
}

impl ScriptedProvider {
    /// Answers each call with the next of `responses`.
    pub fn new(responses: Vec<AssistantMessage>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            ..Self::default()
        }
    }

    /// One that no test expects to be called: `stream` panics.
    pub fn never_called() -> Self {
        Self {
            never_called: true,
            ..Self::default()
        }
    }

    /// Goes by `name`.
    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Lists models with these ids, and no name or window.
    #[must_use]
    pub fn listing(mut self, ids: &[&str]) -> Self {
        self.models = Some(Ok(ids
            .iter()
            .map(|id| ModelInfo {
                id: (*id).to_string(),
                name: None,
                context_window: None,
            })
            .collect()));
        self
    }

    /// Holds its first call until `gate` receives (or its sender drops). A
    /// run stopped meanwhile answers that call as aborted, as a real
    /// request does, and sets [`Self::aborted`]; the script is left as it
    /// was.
    #[must_use]
    pub fn gated(self, gate: mpsc::Receiver<()>) -> Self {
        *self.gate.lock().unwrap() = Some(gate);
        self
    }

    pub fn seen_requests(&self) -> Vec<Vec<Message>> {
        self.seen.lock().unwrap().clone()
    }

    /// The text of every tool result in every transcript it was sent, in
    /// order: a result goes once for each call that saw it.
    pub fn tool_results_seen(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .flatten()
            .filter_map(|message| match message {
                Message::ToolResult(result) => Some(result.plain_text()),
                _ => None,
            })
            .collect()
    }
}

impl Provider for ScriptedProvider {
    fn name(&self) -> &str {
        self.name.as_deref().unwrap_or("scripted")
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, String> {
        self.models
            .clone()
            .unwrap_or_else(|| Err("this provider cannot list its models".to_string()))
    }

    fn thinking_levels(&self, _model: &str) -> Vec<ThinkingLevel> {
        self.levels.clone()
    }

    fn stream(
        &self,
        request: &Request<'_>,
        on_event: &mut dyn FnMut(StreamEvent),
        cancel: &CancelToken,
    ) -> AssistantMessage {
        assert!(!self.never_called, "no model is called");
        let call_index = {
            let mut seen = self.seen.lock().unwrap();
            seen.push(request.messages.to_vec());
            seen.len() - 1
        };
        self.models_seen
            .lock()
            .unwrap()
            .push(request.model.id.clone());
        self.thinking_seen.lock().unwrap().push(request.thinking);
        self.prompts_seen
            .lock()
            .unwrap()
            .push(request.system_prompt.to_string());
        self.entered.store(true, Ordering::Release);
        if self.cancel_on_call == Some(call_index) {
            cancel.cancel();
        }
        let gate = self.gate.lock().unwrap().take();
        if let Some(gate) = gate {
            let _ = gate.recv();
            if cancel.is_cancelled() {
                self.aborted.store(true, Ordering::Release);
                return AssistantMessage::failed(
                    self.name(),
                    &request.model.id,
                    StopReason::Aborted,
                    "aborted",
                );
            }
        }
        let scripted = self.responses.lock().unwrap().pop_front();
        let Some(message) = scripted else {
            return AssistantMessage::failed(
                self.name(),
                &request.model.id,
                StopReason::Error,
                "script exhausted",
            );
        };
        for block in &message.content {
            match block {
                AssistantContent::Text { text } => on_event(StreamEvent::TextDelta(text.clone())),
                AssistantContent::Thinking { text, .. } => {
                    on_event(StreamEvent::ThinkingDelta(text.clone()))
                }
                AssistantContent::ToolCall(call) => {
                    on_event(StreamEvent::ToolCallStart {
                        id: call.id.clone(),
                        name: call.name.clone(),
                    });
                    on_event(StreamEvent::ToolCallEnd {
                        id: call.id.clone(),
                    });
                }
            }
        }
        message
    }
}

/// A finished reply saying `text`.
pub fn text_reply(text: &str) -> AssistantMessage {
    AssistantMessage {
        content: vec![AssistantContent::Text { text: text.into() }],
        stop_reason: StopReason::Stop,
        usage: Usage::default(),
        provider: "scripted".into(),
        model: "test".into(),
        error_message: None,
        failure: None,
        timestamp: 0,
    }
}

/// A reply making `calls`, each `(id, name, arguments)`.
pub fn tool_reply(calls: Vec<(&str, &str, Value)>, stop_reason: StopReason) -> AssistantMessage {
    AssistantMessage {
        content: calls
            .into_iter()
            .map(|(id, name, arguments)| {
                AssistantContent::ToolCall(ToolCall {
                    id: id.into(),
                    name: name.into(),
                    arguments,
                    extra_content: None,
                })
            })
            .collect(),
        stop_reason,
        usage: Usage::default(),
        provider: "scripted".into(),
        model: "test".into(),
        error_message: None,
        failure: None,
        timestamp: 0,
    }
}

/// The required methods of [`crate::Backend`] for a fake with nothing
/// behind them, written inside its `impl Backend` block: a prompt is
/// refused as [`crate::PromptError::Stopped`], `update` and `compact` as
/// unsupported, it is never busy, has no queue and no events, and hands
/// back no agent. `null_backend!(except prompt, is_busy);` leaves out the
/// methods the fake writes itself.
#[macro_export]
macro_rules! null_backend {
    () => {
        $crate::null_backend!(except);
    };
    (except $($own:ident),* $(,)?) => {
        $crate::null_backend!(@unless prompt [$($own)*]);
        $crate::null_backend!(@unless steer [$($own)*]);
        $crate::null_backend!(@unless queue_lens [$($own)*]);
        $crate::null_backend!(@unless abort [$($own)*]);
        $crate::null_backend!(@unless is_busy [$($own)*]);
        $crate::null_backend!(@unless drain [$($own)*]);
        $crate::null_backend!(@unless update [$($own)*]);
        $crate::null_backend!(@unless compact [$($own)*]);
        $crate::null_backend!(@unless into_agent [$($own)*]);
    };
    // A method the fake writes itself is left out.
    (@unless prompt [prompt $($rest:ident)*]) => {};
    (@unless steer [steer $($rest:ident)*]) => {};
    (@unless queue_lens [queue_lens $($rest:ident)*]) => {};
    (@unless abort [abort $($rest:ident)*]) => {};
    (@unless is_busy [is_busy $($rest:ident)*]) => {};
    (@unless drain [drain $($rest:ident)*]) => {};
    (@unless update [update $($rest:ident)*]) => {};
    (@unless compact [compact $($rest:ident)*]) => {};
    (@unless into_agent [into_agent $($rest:ident)*]) => {};
    (@unless $method:ident [$other:ident $($rest:ident)*]) => {
        $crate::null_backend!(@unless $method [$($rest)*]);
    };
    (@unless $method:ident []) => {
        $crate::null_backend!(@null $method);
    };
    (@null prompt) => {
        fn prompt(&self, _message: $crate::UserMessage) -> Result<(), $crate::PromptError> {
            Err($crate::PromptError::Stopped)
        }
    };
    (@null steer) => {
        fn steer(&self, _message: $crate::UserMessage) {}
    };
    (@null queue_lens) => {
        fn queue_lens(&self) -> (usize, usize) {
            (0, 0)
        }
    };
    (@null abort) => {
        fn abort(&self) {}
    };
    (@null is_busy) => {
        fn is_busy(&self) -> bool {
            false
        }
    };
    (@null drain) => {
        fn drain(&self) -> Vec<$crate::AgentEvent> {
            Vec::new()
        }
    };
    (@null update) => {
        fn update(
            &self,
            _update: Box<dyn FnOnce(&mut $crate::Agent) + Send>,
        ) -> Result<(), $crate::PromptError> {
            Err($crate::PromptError::Unsupported)
        }
    };
    (@null compact) => {
        fn compact(&self, _focus: Option<String>) -> Result<(), $crate::PromptError> {
            Err($crate::PromptError::Unsupported)
        }
    };
    (@null into_agent) => {
        fn into_agent(self: Box<Self>) -> Option<$crate::Agent> {
            None
        }
    };
}
