//! Side requests: one-off queries on the agent's subscription outside the
//! session's turns.

use super::*;

impl Shared {
    /// The session as the reviewer sees it: the log of what the user asked
    /// and the agent did, and the agent's own subscription as "the session's
    /// model" (its current model), or none when it was not started from a
    /// command — a reviewer on the session's model then cannot answer, and
    /// the user is asked.
    pub(crate) fn session_view(&self) -> SessionView {
        let provider = self
            .session_provider
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::new(NoModel) as Arc<dyn Provider>);
        SessionView {
            id: self.session_log.clone(),
            intent: self.intent.clone(),
            provider,
            model: ModelSpec {
                reasoning_budget: None,
                provider: ACP_PROVIDER.into(),
                id: String::new(),
                context_window: 0,
                max_tokens: None,
                thinking: ThinkingLevel::Off,
            },
        }
    }

    /// Whether a side request can go now: the session is open and no turn
    /// or side request runs in it.
    pub(crate) fn side_ready(&self) -> Result<(), PromptError> {
        if self.busy.load(Ordering::Acquire)
            || !self
                .side
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
        {
            return Err(PromptError::Busy);
        }
        // An agent still starting (a reopen, a restart) is busy, not gone:
        // the caller asks again once its session is up.
        match &*self.conn.lock().unwrap_or_else(PoisonError::into_inner) {
            Conn::Ready { .. } => Ok(()),
            Conn::Starting => Err(PromptError::Busy),
            Conn::Failed(_) => Err(PromptError::Stopped),
        }
    }

    /// Ask the agent `text` aside from the conversation and return its
    /// answer's text: in a fork of the session when the agent forks one,
    /// closed afterwards when it closes one; else in the session itself, as
    /// a turn kept from the panel and the log (the agent's own session still
    /// holds it). Its tools are not asked for: a permission request from it
    /// is refused. What the request spent comes with the answer, or with
    /// the failure of a request that went out.
    pub(crate) fn side_query(self: &Arc<Self>, text: &str) -> (Result<String, String>, Usage) {
        let main = match self.session_id() {
            Ok(main) => main,
            Err(error) => return (Err(error), Usage::default()),
        };
        let forked = if self.can_fork.load(Ordering::Acquire) {
            let reply = self.request(
                "session/fork",
                json!({ "sessionId": main, "cwd": self.cwd, "mcpServers": [] }),
                Duration::from_secs(60),
            );
            match reply {
                Ok(reply) => reply["sessionId"].as_str().map(str::to_string),
                Err(error) => {
                    log::warn!("acp {}: cannot fork the session: {error}", self.name);
                    None
                }
            }
        } else {
            None
        };
        // In the session itself, no turn may start meanwhile.
        if forked.is_none()
            && self
                .busy
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return (Err("the agent is busy".to_string()), Usage::default());
        }
        let session_id = forked.clone().unwrap_or(main);
        let answer = self.side_prompt(&session_id, text, Duration::from_secs(60 * 60));
        match &forked {
            Some(fork) if self.can_close.load(Ordering::Acquire) => {
                if let Err(error) = self.request(
                    "session/close",
                    json!({ "sessionId": fork }),
                    Duration::from_secs(10),
                ) {
                    log::debug!("acp {}: cannot close the fork: {error}", self.name);
                }
            }
            Some(_) => {}
            None => {
                self.busy.store(false, Ordering::Release);
                // A request typed meanwhile waited for this.
                self.run_queued();
            }
        }
        answer
    }

    /// Send `text` as a side request in session `session_id` and return the
    /// answer's text, which reaches neither the panel nor the log, and what
    /// the request spent — a stopped one too, as far as the agent tells;
    /// several may run at once, each in its own session.
    pub(crate) fn side_prompt(
        &self,
        session_id: &str,
        text: &str,
        timeout: Duration,
    ) -> (Result<String, String>, Usage) {
        self.side
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(session_id.to_string(), String::new());
        let result = self.request(
            "session/prompt",
            json!({ "sessionId": session_id, "prompt": [{ "type": "text", "text": text }] }),
            timeout,
        );
        let answer = self
            .side
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(session_id)
            .unwrap_or_default();
        let reply = match result {
            Ok(reply) => reply,
            Err(error) => return (Err(error), Usage::default()),
        };
        let usage = usage_of(&reply, self.flavor);
        match reply["stopReason"].as_str() {
            Some(stop @ ("cancelled" | "refusal")) => {
                (Err(format!("the agent stopped: {stop}")), usage)
            }
            _ => (Ok(answer), usage),
        }
    }

    /// Take `update` of `session` for a side request in flight, when it is
    /// one's: its text is kept, the rest dropped.
    pub(crate) fn side_update(&self, session: Option<&str>, update: &Value) -> bool {
        let mut side = self.side.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(text) = session.and_then(|session| side.get_mut(session)) else {
            return false;
        };
        if update["sessionUpdate"] == "agent_message_chunk" {
            text.push_str(update["content"]["text"].as_str().unwrap_or_default());
        }
        true
    }

    /// Whether `params` come from a side request's session.
    pub(crate) fn is_side_request(&self, params: &Value) -> bool {
        params["sessionId"].as_str().is_some_and(|session| {
            self.side
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(session)
        })
    }
}

/// The agent's subscription for a side call on "the session's model": a
/// request that names no model runs on the model the agent is on now.
pub(crate) struct CurrentModel {
    pub(crate) inner: AcpProvider,
    pub(crate) shared: std::sync::Weak<Shared>,
}

impl Provider for CurrentModel {
    fn name(&self) -> &str {
        ACP_PROVIDER
    }

    fn stream(
        &self,
        request: &termide_agent_core::Request<'_>,
        on_event: &mut dyn FnMut(StreamEvent),
        cancel: &CancelToken,
    ) -> AssistantMessage {
        let current = self
            .shared
            .upgrade()
            .and_then(|shared| {
                shared
                    .current_model
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone()
            })
            .filter(|_| request.model.id.is_empty());
        match current {
            Some(id) => {
                let model = ModelSpec {
                    id,
                    ..request.model.clone()
                };
                let request = termide_agent_core::Request {
                    model: &model,
                    ..*request
                };
                self.inner.stream(&request, on_event, cancel)
            }
            None => self.inner.stream(request, on_event, cancel),
        }
    }
}

/// "The session's model" of an agent that has no subscription to ask.
pub(crate) struct NoModel;

impl Provider for NoModel {
    fn name(&self) -> &str {
        ACP_PROVIDER
    }

    fn stream(
        &self,
        request: &termide_agent_core::Request<'_>,
        _on_event: &mut dyn FnMut(StreamEvent),
        _cancel: &CancelToken,
    ) -> AssistantMessage {
        AssistantMessage::failed(
            ACP_PROVIDER,
            &request.model.id,
            StopReason::Error,
            "the agent has no model to review with",
        )
    }
}
