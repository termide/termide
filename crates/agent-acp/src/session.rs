//! The handshake and the session: opening or resuming it, its modes, models
//! and options.

use super::*;

impl Shared {
    /// Whether termide's tools are still to be served, or the server of them
    /// runs.
    pub(crate) fn serving(&self) -> bool {
        self.host_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
            || self
                .mcp_server
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
    }

    pub(crate) fn handshake(self: &Arc<Self>, timeout: Duration) {
        let outcome = self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": {
                    "fs": { "readTextFile": true, "writeTextFile": true },
                    "terminal": false,
                    // Its own compactions reported as such, not as a made-up
                    // "Compact conversation" tool call.
                    "session": { "compaction": {} }
                },
                "clientInfo": { "name": "termide", "version": env!("CARGO_PKG_VERSION") }
            }),
            timeout,
        );
        let steers = outcome
            .as_ref()
            .is_ok_and(|result| result["_meta"]["steering"]["supported"] == true);
        self.steering.store(steers, Ordering::Release);
        if let Ok(init) = &outcome {
            let sessions = &init["agentCapabilities"]["sessionCapabilities"];
            self.can_fork
                .store(sessions["fork"].is_object(), Ordering::Release);
            self.can_close
                .store(sessions["close"].is_object(), Ordering::Release);
            self.takes_images.store(
                init["agentCapabilities"]["promptCapabilities"]["image"] == true,
                Ordering::Release,
            );
        }
        if self.service {
            *self.conn.lock().unwrap_or_else(PoisonError::into_inner) = match outcome {
                Ok(_) => Conn::Ready {
                    session_id: String::new(),
                },
                Err(error) => Conn::Failed(error),
            };
            return;
        }
        // Claude Code's adapter takes HTTP servers, which the others say.
        let http = self.flavor == AcpFlavor::ClaudeCode
            || outcome
                .as_ref()
                .is_ok_and(|result| result["agentCapabilities"]["mcpCapabilities"]["http"] == true);
        if http && matches!(self.flavor, AcpFlavor::Codex | AcpFlavor::GeminiCli) {
            self.wait_for_mcp_servers();
        }
        let params = self.new_session_params(http);
        // Whoever waits for a fork's copy to have its session is let go
        // when this is dropped, at the end of the handshake however it went.
        let fork = self
            .fork
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let result = outcome.and_then(|init| {
            self.open_session(&init["agentCapabilities"], params, fork.as_ref(), timeout)
        });
        drop(fork);
        let conn = match result {
            Ok(value) => match value["sessionId"].as_str() {
                Some(id) => {
                    self.adopt_models(&value);
                    Conn::Ready {
                        session_id: id.to_string(),
                    }
                }
                None => Conn::Failed("session/new returned no sessionId".into()),
            },
            Err(error) => Conn::Failed(error),
        };
        let ready = matches!(conn, Conn::Ready { .. });
        *self.conn.lock().unwrap_or_else(PoisonError::into_inner) = conn;
        if ready && matches!(self.flavor, AcpFlavor::Codex | AcpFlavor::GeminiCli) {
            self.apply_mode();
        }
        self.kick();
    }

    /// The key the agent's window is remembered under: its adapter and the
    /// model in use.
    pub(crate) fn window_key(&self) -> String {
        windows::key(
            self.flavor,
            &self.name,
            self.current_model
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_deref()
                .unwrap_or("default"),
        )
    }

    /// The agent's context window as far as it is known before it reports
    /// one in this session: reported, else remembered from an earlier run,
    /// else told from the model's name; the user's limit applies.
    pub(crate) fn known_window(&self) -> Option<u64> {
        let reported = self
            .context
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .map(|(_, size)| size);
        let window = reported
            .or_else(|| {
                let path = self.windows.get()?;
                windows::remembered(path, &self.window_key())
            })
            .or_else(|| {
                let model = self
                    .current_model
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                // The model's label names its context when the id does not
                // (`default` is "Opus … 1M context" on some accounts).
                let label = model.as_ref().map(|id| {
                    let name = self
                        .models
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .iter()
                        .find(|m| &m.id == id)
                        .map(|m| m.name.clone())
                        .unwrap_or_default();
                    format!("{id} {name}")
                });
                windows::inferred(self.flavor, label.as_deref())
            })?;
        Some(match self.context_limit.load(Ordering::Acquire) {
            0 => window,
            limit => window.min(limit),
        })
    }

    /// What a new session is told of the conversation before its first
    /// request, once: the record within half the agent's window when that
    /// is known, else — or when even cut down it would not fit — the
    /// decisions within the same room or [`RECAP_LIMIT`].
    pub(crate) fn take_recap(&self) -> Option<String> {
        let history = self
            .untold
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        let budget = self
            .known_window()
            .map(|window| chars_for_tokens(window / 2));
        let told = budget.and_then(|budget| handoff(&history, budget));
        if let Some(text) = &told {
            log::info!(
                "acp {}: the conversation goes as a record of {} characters",
                self.name,
                text.chars().count()
            );
            return told;
        }
        recap(&history, budget.unwrap_or(RECAP_LIMIT))
    }

    /// Open the session the conversation goes on in: the agent's own, when
    /// the log names one of this agent's and the agent can take it up again
    /// — through `session/resume`, else `session/load`, whose replay of what
    /// the panel already shows is dropped — or else a new one, recorded in
    /// the log and told a recap of the conversation before its first request.
    /// A fork's copy with no session of its own yet branches off `fork`'s
    /// through `session/fork` when the agent offers it.
    pub(crate) fn open_session(
        &self,
        capabilities: &Value,
        params: Value,
        fork: Option<&ForkSource>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let history =
            std::mem::take(&mut *self.history.lock().unwrap_or_else(PoisonError::into_inner));
        // One opened before and never sent a request is gone with its agent.
        self.unrecorded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let resume = self
            .resume
            .as_ref()
            .filter(|resume| resume.agent == self.name);
        let method = if capabilities["sessionCapabilities"]["resume"].is_object() {
            Some("session/resume")
        } else if capabilities["loadSession"] == true {
            Some("session/load")
        } else {
            None
        };
        if let (Some(resume), Some(method)) = (resume, method) {
            let mut resume_params = params.clone();
            resume_params["sessionId"] = json!(resume.session_id);
            self.replaying
                .store(method == "session/load", Ordering::Release);
            let result = self.request(method, resume_params, timeout);
            self.replaying.store(false, Ordering::Release);
            match result {
                Ok(mut value) => {
                    if !value.is_object() {
                        value = json!({});
                    }
                    value["sessionId"] = json!(resume.session_id);
                    // Its history may hold plan instructions it was not
                    // told are off: the first turn tells it the mode.
                    if self.plan_seen {
                        self.told_plan
                            .store(ToldPlan::Stale as u8, Ordering::Release);
                    }
                    return Ok(value);
                }
                // Gone from the agent's own store, most likely: the
                // conversation goes on in a new session, told the recap.
                Err(error) => {
                    log::warn!("acp {}: cannot resume the session: {error}", self.name)
                }
            }
        }
        // A fork's copy: a session of its own branched off the source's,
        // holding the same conversation — whose start the agent's prompt
        // cache already has — so nothing needs telling. The same agent
        // only, as for a resume.
        let source = fork
            .map(|fork| &fork.session)
            .filter(|source| source.agent == self.name);
        if let Some(source) = source.filter(|_| self.can_fork.load(Ordering::Acquire)) {
            let mut fork_params = params.clone();
            fork_params["sessionId"] = json!(source.session_id);
            match self.request("session/fork", fork_params, timeout) {
                Ok(value) if value["sessionId"].is_string() => {
                    let id = value["sessionId"].as_str().unwrap_or_default();
                    let _ = self.events.send(AgentEvent::ExternalSession {
                        agent: self.name.clone(),
                        session_id: id.to_string(),
                    });
                    if self.plan_seen {
                        self.told_plan
                            .store(ToldPlan::Stale as u8, Ordering::Release);
                    }
                    return Ok(value);
                }
                Ok(_) => log::warn!("acp {}: session/fork returned no sessionId", self.name),
                // Gone from the agent's store, most likely: the copy goes on
                // in a new session, told the conversation.
                Err(error) => log::warn!("acp {}: cannot branch the session: {error}", self.name),
            }
        }
        let value = self.request("session/new", params, timeout)?;
        if let Some(id) = value["sessionId"].as_str() {
            *self
                .unrecorded
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(id.to_string());
            *self.untold.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(history).filter(|history| !history.is_empty());
        }
        Ok(value)
    }

    /// Wait, for [`MCP_SETTLE`] at most, until the panel says termide's MCP
    /// servers have all answered and their tools are handed over, so an agent
    /// that lists them once has them. Claude Code lists them again as they
    /// change and does not wait.
    pub(crate) fn wait_for_mcp_servers(&self) {
        let offered = self
            .host_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        if !offered {
            return;
        }
        let settled = self
            .mcp_settled
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let _ = self
            .mcp_settled_changed
            .wait_timeout_while(settled, MCP_SETTLE, |settled| {
                !*settled && !self.cancel.is_cancelled()
            });
    }

    /// `session/new`'s parameters. Claude Code gets termide's tools from
    /// termide's MCP server in place of its own, termide's system prompt in
    /// place of its own, none of its own settings (their rules, hooks,
    /// `CLAUDE.md`, MCP servers), and leave to run termide's tools without
    /// asking, since termide judges each call as it runs it. Without the
    /// server it keeps its own tools, so it still has some. Codex and Gemini
    /// CLI keep their own tools and prompt, and get the server too when they
    /// take one over `http`, for the tools of termide's MCP servers.
    pub(crate) fn new_session_params(&self, http: bool) -> Value {
        let mut params = json!({ "cwd": self.cwd, "mcpServers": [] });
        let serves = match self.flavor {
            AcpFlavor::ClaudeCode | AcpFlavor::Codex | AcpFlavor::GeminiCli => http,
            AcpFlavor::Generic => false,
        };
        // Held until the server runs: a change of the tools meanwhile waits
        // and then goes to the server. An agent that takes no server drops
        // the tools here, and with them the claim that it runs them.
        let mut pending = self
            .host_tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let host = pending.take().filter(|_| serves);
        if let Some(host) = &host {
            let names = tool_names(&host.tools);
            *self
                .served_tools
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = names.clone();
            if self.flavor == AcpFlavor::ClaudeCode {
                *self
                    .told_tools
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(names);
            }
        }
        let server = host.and_then(|host| {
            let context = ToolContext {
                cwd: self.cwd.clone(),
                session: Some(self.session_view()),
                ..host.context
            };
            McpServer::start(host.tools, host.hooks, context)
                .map_err(|error| {
                    log::warn!("cannot serve termide's tools to {}: {error}", self.name);
                })
                .ok()
        });
        let served = server.is_some();
        if let Some(server) = server {
            // A call is known by the id of its block in the panel, so the
            // panel's stop and a view of a delegate reach it.
            let calls = Arc::clone(&self.host_calls);
            server.set_call_ids(Box::new(move |name, arguments| {
                calls
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                    .filter(|(_, (known, args))| known == name && args == arguments)
                    .map(|(id, _)| id.clone())
                    .collect()
            }));
            params["mcpServers"] = json!([{
                "type": "http",
                "name": SERVER_NAME,
                "url": server.url(),
                "headers": [
                    { "name": "Authorization", "value": format!("Bearer {}", server.token()) }
                ],
            }]);
            *self
                .mcp_server
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(server);
        }
        drop(pending);
        if self.flavor != AcpFlavor::ClaudeCode {
            return params;
        }
        // No predicted follow-up prompt: termide shows none, and each would
        // be one more request a turn.
        let mut options = json!({
            "settingSources": [], "strictMcpConfig": true, "promptSuggestions": false
        });
        if served {
            options["tools"] = json!([]);
            options["allowedTools"] = json!([format!("mcp__{SERVER_NAME}")]);
        }
        params["_meta"] = json!({
            "systemPrompt": self.system_prompt,
            "claudeCode": { "options": options },
        });
        params
    }

    /// Put the agent in the modes that match the panel's mode: Codex's
    /// approval preset, and its plan collaboration mode for `plan`; Gemini
    /// CLI's approval mode. `ask` and `configured` have it ask, so termide's
    /// rules and the user decide.
    ///
    /// One call at a time, each reading the mode once it holds the lock:
    /// switches made in quick succession end with the agent in the last.
    pub(crate) fn apply_mode(&self) {
        let _applying = self
            .applying_mode
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mode = self.mode.get();
        let session_id = match &*self.conn.lock().unwrap_or_else(PoisonError::into_inner) {
            Conn::Ready { session_id } => session_id.clone(),
            _ => return,
        };
        if self.flavor == AcpFlavor::GeminiCli {
            self.apply_gemini_mode(&session_id, mode);
            return;
        }
        let (approval, collaboration) = codex_modes(mode);
        for (config_id, value) in [("mode", approval), ("collaboration_mode", collaboration)] {
            if let Err(error) = self.set_config_option(config_id, value, None) {
                log::warn!(
                    "acp {}: cannot set {config_id} to {value}: {error}",
                    self.name
                );
            }
        }
    }

    /// Gemini CLI's approval mode for `mode`. Its `plan` mode exists only
    /// when the user enabled it in Gemini's settings; without it the panel's
    /// plan mode falls back to `default`, where Gemini asks before editing and
    /// termide refuses the edit.
    pub(crate) fn apply_gemini_mode(&self, session_id: &str, mode: Mode) {
        let set = |value: &str| {
            self.request(
                "session/set_mode",
                json!({ "sessionId": session_id, "modeId": value }),
                Duration::from_secs(30),
            )
        };
        let value = gemini_mode(mode);
        let mut outcome = set(value);
        if outcome.is_err() && value == "plan" {
            outcome = set("default");
        }
        if let Err(error) = outcome {
            log::warn!("acp {}: cannot set mode {value}: {error}", self.name);
        }
    }

    /// Record the settings an agent states in a `session/new`/`load`/`resume`
    /// result, so the panel can list and switch them: its `configOptions`,
    /// whose `model` entry, when there is one, lists the models — the way
    /// ACP prefers — else its `models` (`availableModels`, `currentModelId`).
    /// Missing or malformed data leaves the lists empty.
    pub(crate) fn adopt_models(&self, result: &Value) {
        if let Some(options) = result["configOptions"].as_array() {
            self.adopt_options(options);
        }
        let by_option = self
            .model_option
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        if !by_option && result["models"].is_object() {
            self.adopt_model_list(&result["models"]);
        }
    }

    /// The whole set of config options, as the agent states it each time:
    /// the `select` ones are kept, the model's among them read as the list of
    /// models and the model in use.
    pub(crate) fn adopt_options(&self, options: &[Value]) {
        self.adopt_options_keeping(options, &[]);
    }

    /// [`Self::adopt_options`], but the options `keep` names hold on to the
    /// values they had: a restore's reply does not undo the user's picks
    /// made while it waited, which go to the agent after it.
    pub(crate) fn adopt_options_keeping(&self, options: &[Value], keep: &[String]) {
        let mut options: Vec<BackendOption> = options.iter().filter_map(option_of).collect();
        if !keep.is_empty() {
            let old = self.options.lock().unwrap_or_else(PoisonError::into_inner);
            for option in options.iter_mut().filter(|o| keep.contains(&o.id)) {
                if let Some(was) = old.iter().find(|was| was.id == option.id) {
                    option.current.clone_from(&was.current);
                }
            }
        }
        let model = options
            .iter()
            .find(|option| option.is("model") || option.id == "model");
        if let Some(model) = model {
            *self
                .model_option
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(model.id.clone());
            *self.models.lock().unwrap_or_else(PoisonError::into_inner) = model.values.clone();
            if !keep.contains(&model.id) {
                *self
                    .current_model
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(model.current.clone());
            }
        }
        *self.options.lock().unwrap_or_else(PoisonError::into_inner) = options;
    }

    /// The session's id, once it is open.
    pub(crate) fn session_id(&self) -> Result<String, String> {
        match &*self.conn.lock().unwrap_or_else(PoisonError::into_inner) {
            Conn::Ready { session_id } => Ok(session_id.clone()),
            Conn::Starting => Err("the agent is still starting".to_string()),
            Conn::Failed(error) => Err(error.clone()),
        }
    }

    pub(crate) fn adopt_model_list(&self, models: &Value) {
        let list: Vec<BackendModel> = models["availableModels"]
            .as_array()
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|m| {
                        let id = m["modelId"].as_str()?.to_string();
                        let name = m["name"].as_str().unwrap_or(&id).to_string();
                        Some(BackendModel { id, name })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let current = models["currentModelId"].as_str().map(str::to_string);
        *self.models.lock().unwrap_or_else(PoisonError::into_inner) = list;
        if let Some(current) = current {
            *self
                .current_model
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(current);
        }
    }
}

/// How long Codex and Gemini CLI wait to open their session for termide's MCP
/// servers to answer: they list the tools of an MCP server once, when the
/// session starts, so tools that come later never reach them.
pub(crate) const MCP_SETTLE: Duration = Duration::from_secs(10);

/// An ACP config option of the `select` type, its values flat or in groups;
/// `None` for another type, which a client that does not know it ignores.
pub(crate) fn option_of(option: &Value) -> Option<BackendOption> {
    if option["type"].as_str().is_some_and(|kind| kind != "select") {
        return None;
    }
    let id = option["id"].as_str()?.to_string();
    let entry = |o: &Value| {
        let id = o["value"].as_str()?.to_string();
        let name = o["name"].as_str().unwrap_or(&id).to_string();
        Some(BackendModel { id, name })
    };
    let values = option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|o| match o["options"].as_array() {
            Some(group) => group.iter().filter_map(entry).collect::<Vec<_>>(),
            None => entry(o).into_iter().collect(),
        })
        .collect();
    Some(BackendOption {
        name: option["name"].as_str().unwrap_or(&id).to_string(),
        category: option["category"].as_str().map(str::to_string),
        current: option["currentValue"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        values,
        id,
    })
}

/// Codex's approval preset and collaboration mode for the panel's `mode`.
/// `auto` has it ask like `configured`, so every request reaches termide's
/// rules and, in `auto`, termide's reviewer rather than Codex's own.
pub(crate) fn codex_modes(mode: Mode) -> (&'static str, &'static str) {
    match mode {
        Mode::Ask | Mode::Configured | Mode::Auto => ("read-only", "default"),
        Mode::Plan => ("read-only", "plan"),
        // Its `agent` preset is its own reviewer ("Auto review"), which
        // termide's stands in for: edits in the workspace pass, the rest asks.
        Mode::Edit => ("workspace-write", "default"),
        Mode::All => ("agent-full-access", "default"),
    }
}

/// Gemini CLI's approval mode for the panel's `mode`.
pub(crate) fn gemini_mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Ask | Mode::Configured | Mode::Auto => "default",
        Mode::Plan => "plan",
        Mode::Edit => "autoEdit",
        Mode::All => "yolo",
    }
}
