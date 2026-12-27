//! Tests of the ACP runtime. Most run it against a [`FakeAgent`]: an agent
//! on the other end of two pipes, scripted per method.

use super::*;
use std::io::{pipe, Lines, PipeReader, PipeWriter};
use termide_agent_core::{
    permission_channel, ChecklistItem, ChecklistStatus, ForkSource, PermissionAnswer,
    PermissionEnvelope, PermissionRules, THOUGHT_LEVEL_OPTION,
};

mod background;
mod choices;
mod compaction;
mod files;
mod flavors;
mod pause;
mod permissions;
mod process;
mod sessions;
mod side;
mod steering;
mod tool_calls;
mod turns;
mod usage;

/// Every message a [`FakeAgent`] got, in order.
type Seen = Arc<Mutex<Vec<Value>>>;

/// What a [`FakeAgent`] handler does about the message it was given.
enum Reply {
    /// Answer it with this result (a notification is not answered).
    Result(Value),
    /// Answer it with this error.
    Error(Value),
    /// Answer nothing now: the handler, or a later one, answers it if
    /// anyone does.
    Later,
    /// Hang up: the agent stops reading and writing.
    Hangup,
}

type Handler = Box<dyn FnMut(&mut Peer, &Value) -> Reply + Send>;

/// Where a [`FakeAgent`] writes, shared with threads of its own.
#[derive(Clone)]
struct Outbox(Arc<Mutex<PipeWriter>>);

impl Outbox {
    fn send(&self, value: Value) {
        writeln!(self.0.lock().unwrap(), "{value}").unwrap();
    }

    /// Answer request `id` with `result`.
    fn reply(&self, id: &Value, result: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    /// Send `update` of `session`.
    fn update(&self, session: impl Into<Value>, update: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": "session/update",
            "params": { "sessionId": session.into(), "update": update } }));
    }

    /// Stream `text` as the agent's message in `session`.
    fn chunk(&self, session: impl Into<Value>, text: &str) {
        self.update(
            session,
            json!({ "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": text } }),
        );
    }
}

/// The agent's end of the pipes, as its handlers see it.
struct Peer {
    out: Outbox,
    lines: Lines<BufReader<PipeReader>>,
    seen: Seen,
    next_id: u64,
}

impl Peer {
    /// The next message from termide, recorded; `None` once it hung up.
    fn next(&mut self) -> Option<Value> {
        let Some(Ok(line)) = self.lines.next() else {
            return None;
        };
        let message: Value = serde_json::from_str(&line).unwrap();
        self.seen.lock().unwrap().push(message.clone());
        Some(message)
    }

    /// Read on until a message `wanted` comes, leaving the others
    /// unanswered.
    fn wait_for(&mut self, wanted: impl Fn(&Value) -> bool) -> Option<Value> {
        loop {
            let message = self.next()?;
            if wanted(&message) {
                return Some(message);
            }
        }
    }

    /// Ask termide `method` and wait for its reply.
    fn request(&mut self, method: &str, params: Value) -> Option<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.out
            .send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        self.wait_for(|m| m["id"] == id && m.get("method").is_none())
    }
}

/// A scripted agent and the runtime that speaks to it. Unless a handler
/// set with [`FakeAgent::on`] says otherwise, it answers `initialize` with
/// its capabilities, opens session `s1`, ends a turn at once — with
/// `<reason>` when the prompt's last block is `stop:<reason>` — and answers
/// any other request with an empty result.
struct FakeAgent {
    capabilities: Value,
    handlers: HashMap<&'static str, Handler>,
    setup: BackendSetup,
    permissions: Receiver<PermissionEnvelope>,
    timeout_secs: u64,
    flavor: AcpFlavor,
}

/// A started [`FakeAgent`].
struct Running {
    runtime: AcpRuntime,
    /// Every message the agent got.
    seen: Seen,
    /// The permission requests termide puts to the user.
    permissions: Receiver<PermissionEnvelope>,
}

impl FakeAgent {
    /// A [`Mode::default`] agent of no flavor in `cwd`, with no capabilities.
    fn new(cwd: impl Into<PathBuf>) -> Self {
        let (setup, permissions) = default_setup(cwd.into());
        Self {
            capabilities: json!({}),
            handlers: HashMap::new(),
            setup,
            permissions,
            timeout_secs: 5,
            flavor: AcpFlavor::Generic,
        }
    }

    /// Answer `method` with `handler` instead.
    fn on(
        mut self,
        method: &'static str,
        handler: impl FnMut(&mut Peer, &Value) -> Reply + Send + 'static,
    ) -> Self {
        self.handlers.insert(method, Box::new(handler));
        self
    }

    /// The `agentCapabilities` its `initialize` answers.
    fn capabilities(mut self, capabilities: Value) -> Self {
        self.capabilities = capabilities;
        self
    }

    fn flavor(mut self, flavor: AcpFlavor) -> Self {
        self.flavor = flavor;
        self
    }

    fn timeout_secs(mut self, secs: u64) -> Self {
        self.timeout_secs = secs;
        self
    }

    fn mode(self, mode: Mode) -> Self {
        self.mode_handle(ModeHandle::new(mode))
    }

    fn mode_handle(mut self, mode: ModeHandle) -> Self {
        self.setup.mode = mode;
        self
    }

    fn host_tools(mut self, host: HostTools) -> Self {
        self.setup.host_tools = Some(host);
        self
    }

    /// The session of its own to take up again.
    fn resume(mut self, session: Option<ExternalSessionRef>) -> Self {
        self.setup.resume = session;
        self
    }

    /// The conversation so far, as the panel's log holds it.
    fn history(mut self, history: Vec<Message>) -> Self {
        self.setup.history = history;
        self
    }

    /// Change the rest of what termide starts it with.
    fn setup(mut self, change: impl FnOnce(&mut BackendSetup)) -> Self {
        change(&mut self.setup);
        self
    }

    fn start(self) -> Running {
        let (to_agent_rx, to_agent_tx) = pipe().unwrap();
        let (from_agent_rx, from_agent_tx) = pipe().unwrap();
        let seen = Seen::default();
        let mut peer = Peer {
            out: Outbox(Arc::new(Mutex::new(from_agent_tx))),
            lines: BufReader::new(to_agent_rx).lines(),
            seen: Arc::clone(&seen),
            next_id: 500,
        };
        let (capabilities, mut handlers) = (self.capabilities, self.handlers);
        std::thread::spawn(move || {
            while let Some(message) = peer.next() {
                let Some(method) = message["method"].as_str() else {
                    continue;
                };
                let reply = match handlers.get_mut(method) {
                    Some(handler) => handler(&mut peer, &message),
                    None => default_reply(method, &message, &capabilities),
                };
                let id = &message["id"];
                match reply {
                    Reply::Result(result) if !id.is_null() => peer.out.reply(id, result),
                    Reply::Error(error) if !id.is_null() => peer
                        .out
                        .send(json!({ "jsonrpc": "2.0", "id": id, "error": error })),
                    Reply::Hangup => return,
                    _ => {}
                }
            }
        });
        let runtime = AcpRuntime::from_streams(
            "fake",
            from_agent_rx,
            to_agent_tx,
            self.setup,
            self.timeout_secs,
            self.flavor,
        );
        Running {
            runtime,
            seen,
            permissions: self.permissions,
        }
    }
}

/// What a [`FakeAgent`] answers `method` with when no handler says.
fn default_reply(method: &str, message: &Value, capabilities: &Value) -> Reply {
    Reply::Result(match method {
        "initialize" => json!({ "protocolVersion": 1, "agentCapabilities": capabilities }),
        "session/new" => json!({ "sessionId": "s1" }),
        "session/prompt" => {
            let reason = message["params"]["prompt"]
                .as_array()
                .and_then(|blocks| blocks.last())
                .and_then(|block| block["text"].as_str())
                .and_then(|text| text.strip_prefix("stop:"))
                .unwrap_or("end_turn");
            json!({ "stopReason": reason })
        }
        _ => json!({}),
    })
}

/// What termide starts an agent in `cwd` with when nothing is configured,
/// and the receiver of the permission requests it puts to the user.
fn default_setup(cwd: PathBuf) -> (BackendSetup, Receiver<PermissionEnvelope>) {
    let cancel = CancelToken::new();
    let (prompter, permissions) = permission_channel(cancel.clone());
    let setup = BackendSetup {
        cwd,
        prompter,
        cancel,
        rules: PermissionRules::default(),
        persist: None,
        mode: ModeHandle::new(Mode::default()),
        system_prompt: String::new(),
        plan: PlanPrompt::default(),
        plan_seen: false,
        goal: GoalPrompt::default(),
        handoff: HandoffPrompt::default(),
        reviewer: ReviewerSetup::default(),
        host_tools: None,
        resume: None,
        fork: None,
        history: Vec::new(),
    };
    (setup, permissions)
}

/// A [`FakeAgent`] of `flavor` given termide's prompt, which takes MCP
/// servers over HTTP.
fn recording_agent(dir: &Path, flavor: AcpFlavor) -> FakeAgent {
    FakeAgent::new(dir)
        .flavor(flavor)
        .capabilities(json!({ "mcpCapabilities": { "http": true } }))
        .setup(|setup| setup.system_prompt = "termide's prompt".into())
}

/// Wait until the agent has seen a message matching `wanted`.
fn seen_where(seen: &Seen, wanted: impl Fn(&Value) -> bool) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let found: Vec<Value> = seen
            .lock()
            .unwrap()
            .iter()
            .filter(|m| wanted(m))
            .cloned()
            .collect();
        if !found.is_empty() {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "never seen: {:?}",
            seen.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The events until one `wanted` arrives.
fn events_until(runtime: &AcpRuntime, wanted: impl Fn(&AgentEvent) -> bool) -> Vec<AgentEvent> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut events = Vec::new();
    while !events.iter().any(&wanted) {
        assert!(Instant::now() < deadline, "never came: {events:?}");
        std::thread::sleep(Duration::from_millis(5));
        events.extend(runtime.drain());
    }
    events
}

/// Wait for `done` to hold of `runtime`.
fn wait_until(runtime: &AcpRuntime, what: &str, done: impl Fn(&AcpRuntime) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(runtime) {
        assert!(Instant::now() < deadline, "{what} never happened");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Drain events until the run ends, answering each permission request
/// — an edit of `notes.md` — with `answer`.
fn drain_until_end(
    runtime: &AcpRuntime,
    permissions: &Receiver<PermissionEnvelope>,
    answer: PermissionAnswer,
) -> Vec<AgentEvent> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut events = Vec::new();
    loop {
        events.extend(runtime.drain());
        if let Ok(envelope) = permissions.try_recv() {
            assert_eq!(envelope.request.tool, "edit");
            // The subject is derived from the call, as for the built-in
            // agent: the project-relative path, not the ACP title.
            assert_eq!(envelope.request.subject, "notes.md");
            envelope.reply.send(answer.clone().into()).unwrap();
        }
        if events.iter().any(|e| matches!(e, AgentEvent::AgentEnd)) {
            return events;
        }
        assert!(Instant::now() < deadline, "no AgentEnd: {events:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The messages logged, in order: `user:` or `assistant:` and the text.
fn logged(events: &[AgentEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::MessageEnd(Message::User(u)) => Some(format!("user:{}", u.plain_text())),
            AgentEvent::MessageEnd(Message::Assistant(a)) => {
                Some(format!("assistant:{}", a.plain_text()))
            }
            _ => None,
        })
        .collect()
}

struct Echo;

impl termide_agent_core::Tool for Echo {
    fn name(&self) -> &str {
        "echo"
    }
    fn description(&self) -> &str {
        "Say it back"
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object" })
    }
    fn execute(
        &self,
        call: &ToolCall,
        _ctx: &ToolContext,
        _on_update: &mut dyn FnMut(termide_agent_core::ToolUpdate),
        _cancel: &CancelToken,
    ) -> ToolResultMessage {
        let result = ToolResultMessage::text(call, "echoed")
            .with_details(json!({ "said": "echoed", "call": call.id }));
        // As `read` returns an image file.
        if call.arguments["text"] == "picture" {
            result.with_images(vec![("image/png".into(), "AAAA".into())])
        } else {
            result
        }
    }
}

/// A tool of termide's under `0`'s name, which does nothing.
struct Named(&'static str);

impl termide_agent_core::Tool for Named {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "Do it"
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object" })
    }
    fn execute(
        &self,
        call: &ToolCall,
        _ctx: &ToolContext,
        _on_update: &mut dyn FnMut(termide_agent_core::ToolUpdate),
        _cancel: &CancelToken,
    ) -> ToolResultMessage {
        ToolResultMessage::text(call, "done")
    }
}

/// termide's tools, as the panel offers them to every agent.
fn echo_host() -> HostTools {
    let mut tools = termide_agent_core::ToolRegistry::new();
    tools.insert(Arc::new(Echo));
    tools.insert(Arc::new(Named("recall")));
    tools.insert(Arc::new(Named("skill")));
    HostTools {
        tools,
        hooks: Box::new(termide_agent_core::NoHooks),
        context: ToolContext::new(PathBuf::new()),
        skills: vec![termide_agent_core::SkillInfo {
            name: "review".into(),
            description: "Review a change".into(),
            argument_hint: "<path>".into(),
            model_invocable: true,
            path: PathBuf::new(),
        }],
        session_id: None,
    }
}

/// The names of the tools termide's MCP server at `url` lists.
fn served_tools(url: &str, auth: &str) -> Vec<String> {
    let reply = post_mcp(
        url,
        auth,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    );
    reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_string())
        .collect()
}

/// Send `body` to termide's MCP server at `url` and return its reply.
fn post_mcp(url: &str, auth: &str, body: &Value) -> Value {
    let addr = url.trim_start_matches("http://").trim_end_matches("/mcp");
    let mut stream = std::net::TcpStream::connect(addr).unwrap();
    let body = body.to_string();
    write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (_, body) = response.split_once("\r\n\r\n").unwrap();
    serde_json::from_str(body).unwrap()
}
