//! MCP server of termide: its own tools, served to an external agent, so the
//! agent's model calls them and termide runs them — under its hooks, with its
//! permission decisions and its undo checkpoints — rather than the agent's
//! own tools running out of termide's sight.
//!
//! The transport is MCP's Streamable HTTP in its simplest form, on the
//! loopback only: every JSON-RPC message is a `POST`, a request gets its
//! response as the body, a notification gets `202`. A `GET` opens the
//! standalone server stream, which carries `notifications/tools/list_changed`
//! whenever [`McpServer::set_tools`] changes the set, so the agent lists the
//! tools again: an MCP server of termide's that connects after the agent's
//! session started still reaches it. A bearer token, handed to the agent with
//! the URL, keeps other local processes out.
//!
//! A tool call is answered as a server-sent event stream when the client
//! accepts one: the headers go out at once and a comment line every few
//! seconds, so a call that runs for many minutes — a subagent, a long build,
//! a permission card the user has not got to — does not trip the client's
//! idle timeout. The same writes notice a client that went away, and the
//! call is then cancelled, taking down a question asked on its behalf.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use termide_agent_core::{
    judge_tool_call, run_judged_call, CancelToken, Hooks, Judgment, ToolCall, ToolContext,
    ToolRegistry,
};

/// The protocol revisions this server speaks, newest first. Its transport is
/// Streamable HTTP, which 2025-03-26 introduced; 2024-11-05, whose messages
/// are the same, is still answered for a client that asks for it.
const SERVER_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// The name the agent knows the server by; its tools reach the model as
/// `mcp__termide__<tool>`.
pub const SERVER_NAME: &str = "termide";

/// The largest request body read; a tool call's arguments are far smaller.
const MAX_BODY: usize = 16 * 1024 * 1024;

/// How long a connection has to deliver its whole request, body included.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The most connections served at once: tool calls and server streams of a
/// few agents fit many times over.
const MAX_CONNECTIONS: usize = 64;

/// How often a streamed tool call shows the client it is alive. Clients
/// drop a request that has been silent for minutes (five in Bun's `fetch`).
const KEEPALIVE: Duration = Duration::from_secs(10);

/// How many finished calls keep their details for [`McpServer::take_details`];
/// the agent reports a call's end right after its reply, so a few suffice.
const KEPT_DETAILS: usize = 32;

struct Shared {
    tools: RwLock<ToolRegistry>,
    /// Bumped by every change of `tools`; the server streams wait on it.
    generation: Mutex<u64>,
    changed: Condvar,
    /// One call at a time is judged by the hooks: they may block on a
    /// permission card, and the panel answers one question at a time. The
    /// tools themselves run outside, so a long call holds up no other.
    hooks: Mutex<Box<dyn Hooks + Send>>,
    /// What every call runs with: its directory and whom to ask.
    context: ToolContext,
    token: String,
    /// Each call in flight, by its JSON-RPC id: its cancel token, for
    /// `notifications/cancelled`, and what it is.
    running: Arc<Mutex<HashMap<String, Running>>>,
    /// What finished calls leave for termide's UI beside their reply, as
    /// name, arguments and what is kept, oldest first.
    details: Mutex<VecDeque<(String, Value, Finished)>>,
    stop: AtomicBool,
    /// [`KEEPALIVE`]; shorter in tests.
    keepalive: Duration,
    /// The agent's ids for a call, by its tool's name and arguments.
    call_ids: RwLock<Option<CallIds>>,
}

/// The ids the agent gave its calls of tool `name` with `arguments` that it
/// has announced: a call the server runs is known by the first of them
/// not yet taken, as the panel's block of it is.
pub type CallIds = Box<dyn Fn(&str, &Value) -> Vec<String> + Send + Sync>;

/// A call in flight.
struct Running {
    /// The call's id, as the agent knows it or as the server made it up.
    id: String,
    cancel: CancelToken,
    name: String,
    arguments: Value,
    started: Instant,
}

/// A call the server is running: its tool's name and arguments, and how long
/// it has run.
#[derive(Debug, Clone, PartialEq)]
pub struct RunningCall {
    /// As the agent knows it, when it said; else made up by the server.
    pub id: String,
    pub name: String,
    pub arguments: Value,
    pub elapsed: Duration,
}

/// What a finished call leaves for termide's UI, which the agent does not
/// pass on when it reports the call: its details, never sent to the agent,
/// and its pictures, which the agent reports as text at most.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Finished {
    pub details: Option<Value>,
    /// As `(media type, base64 data)`.
    pub images: Vec<(String, String)>,
    /// How the call came to run or not, for the session log.
    pub permission: Option<Box<termide_agent_core::PermissionNote>>,
}

/// A running server; dropping it stops it.
pub struct McpServer {
    shared: Arc<Shared>,
    addr: SocketAddr,
    thread: Option<JoinHandle<()>>,
}

impl McpServer {
    /// Serve `tools` on a free loopback port. Each call runs through `hooks`
    /// with `context`, as the built-in loop would run it.
    pub fn start(
        tools: ToolRegistry,
        hooks: Box<dyn Hooks + Send>,
        context: ToolContext,
    ) -> std::io::Result<Self> {
        Self::start_with(tools, hooks, context, KEEPALIVE)
    }

    fn start_with(
        tools: ToolRegistry,
        hooks: Box<dyn Hooks + Send>,
        context: ToolContext,
        keepalive: Duration,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared {
            tools: RwLock::new(tools),
            generation: Mutex::new(0),
            changed: Condvar::new(),
            hooks: Mutex::new(hooks),
            context,
            token: new_token(),
            running: Arc::new(Mutex::new(HashMap::new())),
            details: Mutex::new(VecDeque::new()),
            stop: AtomicBool::new(false),
            keepalive,
            call_ids: RwLock::new(None),
        });
        let serving = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("termide-mcp-server".into())
            .spawn(move || {
                let open = Arc::new(AtomicUsize::new(0));
                for stream in listener.incoming() {
                    if serving.stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(stream) = stream else { continue };
                    // Any local process can connect before the token is
                    // checked: past the cap a connection is closed unread.
                    let Some(slot) = ConnectionSlot::take(&open) else {
                        log::debug!("mcp server: {MAX_CONNECTIONS} connections open, refusing one");
                        continue;
                    };
                    let shared = Arc::clone(&serving);
                    // A tool call can take minutes; others must not wait on it.
                    std::thread::spawn(move || {
                        let _slot = slot;
                        if let Err(error) = serve(&shared, stream) {
                            log::debug!("mcp server: {error}");
                        }
                    });
                }
            })?;
        Ok(Self {
            shared,
            addr,
            thread: Some(thread),
        })
    }

    /// Where the agent reaches the server.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.addr)
    }

    /// The bearer token the agent sends in `Authorization`.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.shared.token
    }

    /// Serve `tools` from now on, and tell the agent the list changed. A call
    /// already running keeps the tool it started with.
    pub fn set_tools(&self, tools: ToolRegistry) {
        *self
            .shared
            .tools
            .write()
            .unwrap_or_else(PoisonError::into_inner) = tools;
        *self
            .shared
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        self.shared.changed.notify_all();
    }

    /// What a finished call of `name` with `arguments` left for the UI: the
    /// agent reports the call to termide with the reply's text only. Taken
    /// once; with no exact match, the one call of `name` kept, if just one is.
    pub fn take_finished(&self, name: &str, arguments: &Value) -> Option<Finished> {
        let mut kept = self
            .shared
            .details
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let index = kept
            .iter()
            .position(|(n, args, _)| n == name && args == arguments)
            .or_else(|| {
                let mut same = kept.iter().enumerate().filter(|(_, (n, ..))| n == name);
                let first = same.next()?.0;
                same.next().is_none().then_some(first)
            })?;
        kept.remove(index).map(|(.., finished)| finished)
    }

    /// Whether a call is running. The agent may have stopped waiting on it:
    /// Claude Code moves a long call to the background to take a message
    /// typed meanwhile, and the call goes on here.
    #[must_use]
    pub fn is_running(&self) -> bool {
        !self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    /// The calls running now, the longest-running first.
    #[must_use]
    pub fn running_calls(&self) -> Vec<RunningCall> {
        let mut calls: Vec<RunningCall> = self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .map(|call| RunningCall {
                id: call.id.clone(),
                name: call.name.clone(),
                arguments: call.arguments.clone(),
                elapsed: call.started.elapsed(),
            })
            .collect();
        calls.sort_by_key(|call| std::cmp::Reverse(call.elapsed));
        calls
    }

    /// Know each call by the id the agent gave it, from `ids`.
    pub fn set_call_ids(&self, ids: CallIds) {
        *self
            .shared
            .call_ids
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(ids);
    }

    /// Cancel the call in flight known as `id`, as the user's stop does;
    /// whether one was.
    pub fn cancel_call(&self, id: &str) -> bool {
        let running = self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let call = running.values().find(|call| call.id == id);
        if let Some(call) = call {
            call.cancel.cancel();
        }
        call.is_some()
    }

    /// Cancel every call in flight, as the user's stop does.
    pub fn cancel_running(&self) {
        for call in self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            call.cancel.cancel();
        }
    }
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        // Wake the server streams so they see the flag and close.
        drop(
            self.shared
                .generation
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        self.shared.changed.notify_all();
        for call in self
            .shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            call.cancel.cancel();
        }
        // Wake the accept loop so it sees the flag.
        let _ = TcpStream::connect(self.addr);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A token no other local process can guess: the process's random hashing
/// keys, mixed with the time.
fn new_token() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    (0..2)
        .map(|round| {
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u128(nanos);
            hasher.write_u32(round);
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

/// One HTTP request.
struct Request {
    method: String,
    path: String,
    authorization: Option<String>,
    /// Whether the client takes the answer as an event stream.
    accepts_stream: bool,
    body: Vec<u8>,
}

fn read_request(reader: &mut impl BufRead) -> std::io::Result<Option<Request>> {
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let mut length = 0usize;
    let mut authorization = None;
    let mut accepts_stream = false;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            return Ok(None);
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else {
            continue;
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().unwrap_or(0),
            "authorization" => authorization = Some(value.trim().to_string()),
            "accept" => accepts_stream |= value.contains("text/event-stream"),
            _ => {}
        }
    }
    if length > MAX_BODY {
        return Err(std::io::Error::other("request body too large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(Request {
        method,
        path,
        authorization,
        accepts_stream,
        body,
    }))
}

fn respond(stream: &mut TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    let content_type = if body.is_empty() {
        String::new()
    } else {
        "Content-Type: application/json\r\n".to_string()
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\n{content_type}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

/// One of the [`MAX_CONNECTIONS`] connections served at once, given back
/// when dropped.
struct ConnectionSlot(Arc<AtomicUsize>);

impl ConnectionSlot {
    #[expect(
        deprecated,
        reason = "fetch_update's new name, try_update, is younger than the workspace's MSRV"
    )]
    fn take(open: &Arc<AtomicUsize>) -> Option<Self> {
        open.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < MAX_CONNECTIONS).then_some(n + 1)
        })
        .ok()
        .map(|_| Self(Arc::clone(open)))
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The connection read with every read held to one deadline, so a client
/// that sends its request a byte at a time still runs out of time.
struct DeadlineReader {
    stream: TcpStream,
    deadline: Instant,
}

impl Read for DeadlineReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let late = || {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the request did not arrive in time",
            )
        };
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(late());
        }
        self.stream.set_read_timeout(Some(left))?;
        // A read that times out says `WouldBlock` on some systems.
        self.stream.read(buf).map_err(|error| match error.kind() {
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => late(),
            _ => error,
        })
    }
}

/// Answer one connection: one request, then close.
fn serve(shared: &Shared, mut stream: TcpStream) -> std::io::Result<()> {
    if shared.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let mut reader = BufReader::new(DeadlineReader {
        stream: stream.try_clone()?,
        deadline: Instant::now() + REQUEST_TIMEOUT,
    });
    let Some(request) = read_request(&mut reader)? else {
        return Ok(());
    };
    // What follows — a tool call's stream, the server stream — reads only
    // to see whether the client is gone.
    stream.set_read_timeout(None)?;
    if request.path.split('?').next() != Some("/mcp") {
        return respond(&mut stream, "404 Not Found", "");
    }
    let expected = format!("Bearer {}", shared.token);
    if request.authorization.as_deref() != Some(expected.as_str()) {
        return respond(&mut stream, "401 Unauthorized", "");
    }
    if request.method == "GET" && request.accepts_stream {
        return server_stream(shared, stream);
    }
    if request.method != "POST" {
        return respond(&mut stream, "405 Method Not Allowed", "");
    }
    let Ok(message) = serde_json::from_slice::<Value>(&request.body) else {
        let error = rpc_error(Value::Null, -32700, "parse error");
        return respond(&mut stream, "400 Bad Request", &error.to_string());
    };
    if request.accepts_stream && message["method"] == "tools/call" && message.get("id").is_some() {
        return stream_tool_call(shared, stream, &message);
    }
    let reply = match message {
        Value::Array(batch) => {
            let replies: Vec<Value> = batch.iter().filter_map(|m| handle(shared, m)).collect();
            (!replies.is_empty()).then_some(Value::Array(replies))
        }
        message => handle(shared, &message),
    };
    match reply {
        Some(reply) => respond(&mut stream, "200 OK", &reply.to_string()),
        None => respond(&mut stream, "202 Accepted", ""),
    }
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The protocol revision to answer `initialize` with: the client's when this
/// server speaks it, else the newest it does, which the client may then take
/// or disconnect over, as the specification has it.
fn agreed_version(requested: Option<&str>) -> &'static str {
    requested
        .and_then(|requested| SERVER_VERSIONS.iter().find(|&&known| known == requested))
        .copied()
        .unwrap_or(SERVER_VERSIONS[0])
}

/// The answer to one JSON-RPC message; `None` for a notification.
fn handle(shared: &Shared, message: &Value) -> Option<Value> {
    let method = message["method"].as_str().unwrap_or("");
    let Some(id) = message.get("id").cloned() else {
        if method == "notifications/cancelled" {
            let request = message["params"]["requestId"].to_string();
            if let Some(call) = shared
                .running
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&request)
            {
                call.cancel.cancel();
            }
        }
        return None;
    };
    let params = &message["params"];
    let result = match method {
        "initialize" => json!({
            "protocolVersion": agreed_version(params["protocolVersion"].as_str()),
            "capabilities": { "tools": { "listChanged": true } },
            "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
        }),
        "ping" => json!({}),
        "tools/list" => {
            let tools: Vec<Value> = shared
                .tools
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .specs()
                .into_iter()
                .map(|spec| {
                    json!({
                        "name": spec.name,
                        "description": spec.description,
                        "inputSchema": spec.parameters,
                    })
                })
                .collect();
            json!({ "tools": tools })
        }
        "tools/call" => call_tool(shared, &id, params, CancelToken::new()),
        _ => return Some(rpc_error(id, -32601, "method not found")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
}

/// Answer a `tools/call` as an event stream: the headers at once, a progress
/// notification (or, with no progress token, a comment) every [`KEEPALIVE`]
/// while the call runs, then the response as one event.
/// A write that fails, or a read that finds the connection closed, means the
/// client gave up: the call is cancelled, and whatever it waits on with it.
fn stream_tool_call(
    shared: &Shared,
    mut stream: TcpStream,
    message: &Value,
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
    )?;
    stream.flush()?;
    let id = message["id"].clone();
    let cancel = CancelToken::new();
    let (done, result) = mpsc::channel();
    std::thread::scope(|scope| {
        let call_cancel = cancel.clone();
        let id = &id;
        scope.spawn(move || {
            let result = call_tool(shared, id, &message["params"], call_cancel);
            let _ = done.send(result);
        });
        // A comment keeps the connection open, but Claude Code also aborts a
        // call that sends "no response or progress" for five minutes, and only
        // a progress notification counts as progress there. The client asks
        // for them by naming a token; one that names none gets the comment.
        let progress_token = message["params"]["_meta"]
            .get("progressToken")
            .filter(|token| token.is_string() || token.is_number())
            .cloned();
        let mut ticks = 0u64;
        let mut alive = true;
        let result = loop {
            match result.recv_timeout(shared.keepalive) {
                Ok(result) => break Some(result),
                Err(RecvTimeoutError::Disconnected) => break None,
                Err(RecvTimeoutError::Timeout) if alive => {
                    ticks += 1;
                    let beat = match &progress_token {
                        // `progress` must grow with each notification.
                        Some(token) => {
                            let note = json!({
                                "jsonrpc": "2.0",
                                "method": "notifications/progress",
                                "params": { "progressToken": token, "progress": ticks },
                            });
                            format!("event: message\ndata: {note}\n\n")
                        }
                        None => ": keepalive\n\n".to_string(),
                    };
                    alive = !client_gone(&stream)
                        && stream
                            .write_all(beat.as_bytes())
                            .and_then(|()| stream.flush())
                            .is_ok();
                    if !alive {
                        cancel.cancel();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        let Some(result) = result.filter(|_| alive) else {
            return Ok(());
        };
        let reply = json!({ "jsonrpc": "2.0", "id": id, "result": result });
        write!(stream, "event: message\ndata: {reply}\n\n")?;
        stream.flush()
    })
}

/// The standalone server stream a `GET` opens: a
/// `notifications/tools/list_changed` for every change of the tools since it
/// started, a comment every [`KEEPALIVE`] otherwise, until the client goes or
/// the server stops.
fn server_stream(shared: &Shared, mut stream: TcpStream) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
    )?;
    stream.flush()?;
    let lock = || {
        shared
            .generation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    };
    // A change between the agent's first `tools/list` and this stream would
    // be lost, so a stream opened after any change starts with the
    // notification: one listing too many costs nothing.
    let mut seen = 0;
    loop {
        let (generation, _) = shared
            .changed
            .wait_timeout_while(lock(), shared.keepalive, |generation| {
                *generation == seen && !shared.stop.load(Ordering::Acquire)
            })
            .unwrap_or_else(PoisonError::into_inner);
        let now = *generation;
        drop(generation);
        if shared.stop.load(Ordering::Acquire) || client_gone(&stream) {
            return Ok(());
        }
        let event = if now == seen {
            ": keepalive\n\n".to_string()
        } else {
            seen = now;
            let note = json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" });
            format!("event: message\ndata: {note}\n\n")
        };
        stream.write_all(event.as_bytes())?;
        stream.flush()?;
    }
}

/// Whether the client closed its end: a read that would otherwise wait
/// returns end of stream at once. The client sends nothing more on a
/// request's connection, so there is nothing to read past.
fn client_gone(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let gone = matches!(stream.peek(&mut [0u8; 1]), Ok(0));
    let _ = stream.set_nonblocking(false);
    gone
}

/// The server's other calls, seen from the call `own`.
struct CallsBeside {
    running: Arc<Mutex<HashMap<String, Running>>>,
    /// The asking call's key in `running`.
    own: String,
}

impl termide_agent_core::CallsBeside for CallsBeside {
    fn list(&self) -> Vec<termide_agent_core::RunningCall> {
        let mut calls: Vec<termide_agent_core::RunningCall> = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(key, _)| **key != self.own)
            .map(|(_, call)| termide_agent_core::RunningCall {
                id: call.id.clone(),
                name: call.name.clone(),
                arguments: call.arguments.clone(),
                elapsed: call.started.elapsed(),
            })
            .collect();
        calls.sort_by_key(|call| std::cmp::Reverse(call.elapsed));
        calls
    }

    fn stop(&self, id: &str) -> bool {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let call = running
            .iter()
            .find(|(key, call)| **key != self.own && call.id == id);
        if let Some((_, call)) = call {
            call.cancel.cancel();
        }
        call.is_some()
    }
}

/// Takes the call under `key` out of `running` when dropped.
struct Forget<'a> {
    running: &'a Mutex<HashMap<String, Running>>,
    key: &'a str,
}

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(self.key);
    }
}

/// Run a `tools/call` the way the built-in loop runs a call; `cancel` stops
/// it, and is cancelled too by a `notifications/cancelled` for its id.
fn call_tool(shared: &Shared, id: &Value, params: &Value, cancel: CancelToken) -> Value {
    let mut call = ToolCall {
        id: format!("mcp-{}", id.to_string().trim_matches('"')),
        name: params["name"].as_str().unwrap_or("").to_string(),
        arguments: match &params["arguments"] {
            Value::Object(_) => params["arguments"].clone(),
            _ => json!({}),
        },
        extra_content: None,
    };
    let key = id.to_string();
    let known = shared
        .call_ids
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|ids| ids(&call.name, &call.arguments))
        .unwrap_or_default();
    {
        let mut running = shared
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Known by the agent's id, so what follows it — a panel following a
        // delegate, a stop — finds it by its block's.
        if let Some(agents) = known
            .into_iter()
            .find(|known| !running.values().any(|call| call.id == *known))
        {
            call.id = agents;
        }
        running.insert(
            key.clone(),
            Running {
                id: call.id.clone(),
                cancel: cancel.clone(),
                name: call.name.clone(),
                arguments: call.arguments.clone(),
                started: Instant::now(),
            },
        );
    }
    // Leaves `running` however the call ends, a panic in a hook included:
    // a call left in it would be listed, and stoppable, for ever.
    let forget = Forget {
        running: &shared.running,
        key: &key,
    };
    let ctx = ToolContext {
        withdrawn: Some(cancel.clone()),
        // The agent may have moved its other calls to the background and
        // gone on: this one sees them, to list and stop.
        running: Some(termide_agent_core::RunningCalls(Arc::new(CallsBeside {
            running: Arc::clone(&shared.running),
            own: key.clone(),
        }))),
        ..shared.context.clone()
    };
    let hooks = || shared.hooks.lock().unwrap_or_else(PoisonError::into_inner);
    // The set as it stands now: a change while the call runs leaves it be.
    let tools = shared
        .tools
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let judged = judge_tool_call(&tools, &call, hooks().as_mut(), &ctx, &cancel);
    // The after-hook sees the call as it ran, with the arguments the hooks
    // settled on.
    let (ran, result) = match judged {
        Judgment::Run(judged) => {
            let ran = judged.call.clone();
            (
                ran,
                run_judged_call(&tools, judged, &ctx, &cancel, &mut |_| {}),
            )
        }
        Judgment::Done(result) => (call.clone(), result),
    };
    let result = hooks().after_tool_call(&ran, result);
    drop(forget);
    let finished = Finished {
        details: result.details.clone(),
        images: result
            .images()
            .map(|(media_type, data)| (media_type.to_string(), data.to_string()))
            .collect(),
        permission: result.permission.clone(),
    };
    if finished != Finished::default() {
        let mut kept = shared
            .details
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if kept.len() == KEPT_DETAILS {
            kept.pop_front();
        }
        kept.push_back((call.name.clone(), call.arguments.clone(), finished));
    }
    let mut content = vec![json!({ "type": "text", "text": result.plain_text() })];
    content.extend(result.images().map(
        |(media_type, data)| json!({ "type": "image", "mimeType": media_type, "data": data }),
    ));
    json!({
        "content": content,
        "isError": result.is_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use termide_agent_core::{Tool, ToolDecision, ToolResultMessage, ToolUpdate};

    struct Echo;

    impl Tool for Echo {
        fn name(&self) -> &str {
            "echo"
        }
        fn description(&self) -> &str {
            "Say it back"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object", "properties": { "text": { "type": "string" } } })
        }
        fn execute(
            &self,
            call: &ToolCall,
            _ctx: &ToolContext,
            _on_update: &mut dyn FnMut(ToolUpdate),
            _cancel: &CancelToken,
        ) -> ToolResultMessage {
            let text = call.arguments["text"].as_str().unwrap_or("");
            ToolResultMessage::text(call, text).with_details(json!({ "said": text }))
        }
    }

    /// Refuses a call that says "secret".
    struct Guard;

    impl Hooks for Guard {
        fn before_tool_call(&mut self, call: &ToolCall, _ctx: &ToolContext) -> ToolDecision {
            if call.arguments["text"] == "secret" {
                ToolDecision::Block {
                    reason: "not that".into(),
                }
            } else {
                ToolDecision::Allow
            }
        }
    }

    fn post(server: &McpServer, token: &str, body: &Value) -> (String, String) {
        let url = server.url();
        let addr = url
            .trim_start_matches("http://")
            .trim_end_matches("/mcp")
            .to_string();
        let mut stream = TcpStream::connect(addr).unwrap();
        let body = body.to_string();
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        (head.lines().next().unwrap().to_string(), body.to_string())
    }

    /// Runs until its call is cancelled, and says so.
    struct UntilCancelled(Arc<AtomicBool>);

    impl Tool for UntilCancelled {
        fn name(&self) -> &str {
            "wait"
        }
        fn description(&self) -> &str {
            "Wait to be cancelled"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }
        fn execute(
            &self,
            call: &ToolCall,
            _ctx: &ToolContext,
            _on_update: &mut dyn FnMut(ToolUpdate),
            cancel: &CancelToken,
        ) -> ToolResultMessage {
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.0.store(true, Ordering::Release);
            ToolResultMessage::text(call, "cancelled")
        }
    }

    /// Send a streamed `tools/call` and return the open connection.
    fn post_streamed(server: &McpServer, body: &Value) -> TcpStream {
        let addr = server
            .url()
            .trim_start_matches("http://")
            .trim_end_matches("/mcp")
            .to_string();
        let mut stream = TcpStream::connect(addr).unwrap();
        let body = body.to_string();
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            server.token(),
            body.len()
        )
        .unwrap();
        stream
    }

    fn server() -> McpServer {
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(Echo));
        McpServer::start(tools, Box::new(Guard), ToolContext::new("/tmp")).unwrap()
    }

    /// A client that sends its request a byte at a time runs out of time
    /// all the same.
    #[test]
    fn a_request_has_one_deadline_for_all_its_reads() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        std::thread::spawn(move || {
            for _ in 0..50 {
                if client.write_all(b"G").is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let started = Instant::now();
        let mut reader = BufReader::new(DeadlineReader {
            stream,
            deadline: Instant::now() + Duration::from_millis(300),
        });
        let error = read_request(&mut reader).err().expect("a timeout");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// Past the cap a connection is closed unread, and a slot comes back
    /// when its connection ends.
    #[test]
    fn connections_past_the_cap_are_refused() {
        let server = server();
        let addr = server
            .url()
            .trim_start_matches("http://")
            .trim_end_matches("/mcp")
            .to_string();
        let idle: Vec<TcpStream> = (0..MAX_CONNECTIONS)
            .map(|_| TcpStream::connect(&addr).unwrap())
            .collect();
        let mut refused = TcpStream::connect(&addr).unwrap();
        refused
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        // Closed at once: an end of stream, or a reset, not a wait.
        match refused.read(&mut [0u8; 16]) {
            Ok(0) => {}
            Err(e)
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            other => panic!("the connection past the cap was served: {other:?}"),
        }
        // Their threads see the end of their requests and give the slots back.
        drop(idle);
        std::thread::sleep(Duration::from_millis(300));
        let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
        let token = server.token().to_string();
        assert_eq!(post(&server, &token, &ping).0, "HTTP/1.1 200 OK");
    }

    #[test]
    fn a_call_keeps_its_details_out_of_the_reply_for_termide_to_take() {
        let server = server();
        let token = server.token().to_string();
        let call = |id: u64, text: &str| {
            json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                    "params": { "name": "echo", "arguments": { "text": text } } })
        };
        let (_, body) = post(&server, &token, &call(1, "one"));
        assert!(!body.contains("said"), "details stay out of the reply");
        post(&server, &token, &call(2, "two"));
        let args = |text: &str| json!({ "text": text });
        let details = |text: &str| {
            server
                .take_finished("echo", &args(text))
                .map(|finished| finished.details)
        };
        assert_eq!(details("two"), Some(Some(json!({ "said": "two" }))));
        // No exact match, but the one call of the name kept.
        assert_eq!(details("other"), Some(Some(json!({ "said": "one" }))));
        assert_eq!(details("one"), None, "taken once");
    }

    /// Shows a picture, as `read` does an image file.
    struct Picture;

    impl Tool for Picture {
        fn name(&self) -> &str {
            "picture"
        }
        fn description(&self) -> &str {
            "Show a picture"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }
        fn execute(
            &self,
            call: &ToolCall,
            _ctx: &ToolContext,
            _on_update: &mut dyn FnMut(ToolUpdate),
            _cancel: &CancelToken,
        ) -> ToolResultMessage {
            ToolResultMessage::text(call, "Image a.png")
                .with_images(vec![("image/png".into(), "AAAA".into())])
        }
    }

    /// The agent reports a call's picture as text at most: the server keeps
    /// it for termide to draw, as it keeps the details.
    #[test]
    fn a_call_keeps_its_pictures_for_termide_to_take() {
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(Picture));
        let server = McpServer::start(tools, Box::new(Guard), ToolContext::new("/tmp")).unwrap();
        let token = server.token().to_string();
        let (_, body) = post(
            &server,
            &token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": "picture", "arguments": {} } }),
        );
        assert!(body.contains("\"image\""), "the agent gets the picture");
        assert_eq!(
            server.take_finished("picture", &json!({})),
            Some(Finished {
                details: None,
                images: vec![("image/png".into(), "AAAA".into())],
                permission: None,
            })
        );
    }

    /// Lets every call through and says the rules did.
    struct ByRules;

    impl Hooks for ByRules {
        fn take_permission(&mut self) -> Option<termide_agent_core::PermissionNote> {
            Some(termide_agent_core::PermissionNote::new(
                termide_agent_core::DecidedBy::Rules,
                true,
            ))
        }
    }

    /// Who let a call run is kept with it for termide's log, as its
    /// details are.
    #[test]
    fn a_call_keeps_who_decided_it_for_termide_to_take() {
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(Picture));
        let server = McpServer::start(tools, Box::new(ByRules), ToolContext::new("/tmp")).unwrap();
        let token = server.token().to_string();
        post(
            &server,
            &token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": "picture", "arguments": {} } }),
        );
        let finished = server.take_finished("picture", &json!({})).unwrap();
        let note = finished.permission.expect("the decision is kept");
        assert_eq!(
            (note.by, note.allowed),
            (termide_agent_core::DecidedBy::Rules, true)
        );
    }

    /// Panics when run.
    struct Panics;

    impl Tool for Panics {
        fn name(&self) -> &str {
            "panics"
        }
        fn description(&self) -> &str {
            "Panic"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }
        fn execute(
            &self,
            _call: &ToolCall,
            _ctx: &ToolContext,
            _on_update: &mut dyn FnMut(ToolUpdate),
            _cancel: &CancelToken,
        ) -> ToolResultMessage {
            panic!("tool broke");
        }
    }

    /// Panics after an `echo` call.
    struct PanicsAfter;

    impl Hooks for PanicsAfter {
        fn after_tool_call(
            &mut self,
            call: &ToolCall,
            result: ToolResultMessage,
        ) -> ToolResultMessage {
            assert_ne!(call.name, "echo", "hook broke");
            result
        }
    }

    /// A panicking tool fails its call with an error result; a panicking
    /// hook leaves no call behind as running.
    #[test]
    fn a_panic_fails_its_call_and_leaves_nothing_running() {
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(Panics));
        tools.insert(Arc::new(Echo));
        let server =
            McpServer::start(tools, Box::new(PanicsAfter), ToolContext::new("/tmp")).unwrap();
        let token = server.token().to_string();
        let (_, body) = post(
            &server,
            &token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": "panics", "arguments": {} } }),
        );
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(reply["result"]["isError"], true, "{body}");
        assert!(body.contains("tool broke"), "{body}");
        assert!(!server.is_running());

        // The hook's panic takes the connection down with no reply.
        let addr = server
            .url()
            .trim_start_matches("http://")
            .trim_end_matches("/mcp")
            .to_string();
        let mut stream = TcpStream::connect(addr).unwrap();
        let body = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                           "params": { "name": "echo", "arguments": { "text": "hi" } } })
        .to_string();
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let _ = stream.read_to_string(&mut String::new());
        assert!(!server.is_running(), "{:?}", server.running_calls());
    }

    /// A call the agent stopped waiting on still shows as running, and the
    /// user's stop takes it down.
    #[test]
    fn a_running_call_shows_until_it_is_cancelled() {
        let done = Arc::new(AtomicBool::new(false));
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(UntilCancelled(Arc::clone(&done))));
        let server = McpServer::start(tools, Box::new(Guard), ToolContext::new("/tmp")).unwrap();
        assert!(!server.is_running());
        let _stream = post_streamed(
            &server,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": "wait", "arguments": {} } }),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !server.is_running() {
            assert!(std::time::Instant::now() < deadline, "the call never ran");
            std::thread::sleep(Duration::from_millis(5));
        }
        let calls = server.running_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0].name.as_str(), &calls[0].arguments),
            ("wait", &json!({}))
        );
        server.cancel_running();
        while server.is_running() {
            assert!(std::time::Instant::now() < deadline, "the call went on");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done.load(Ordering::Acquire));
    }

    /// Calls the agent announced are known by its ids, each id by one call;
    /// one of them is stopped alone, by its id.
    #[test]
    fn a_call_is_known_by_the_agents_id_and_stopped_by_it() {
        let done = Arc::new(AtomicBool::new(false));
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(UntilCancelled(Arc::clone(&done))));
        let server = McpServer::start(tools, Box::new(Guard), ToolContext::new("/tmp")).unwrap();
        server.set_call_ids(Box::new(|name, _| {
            if name == "wait" {
                vec!["toolu_a".to_string(), "toolu_b".to_string()]
            } else {
                Vec::new()
            }
        }));
        let call = |id: u64| {
            json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                     "params": { "name": "wait", "arguments": {} } })
        };
        let _first = post_streamed(&server, &call(1));
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while server.running_calls().is_empty() {
            assert!(std::time::Instant::now() < deadline, "the call never ran");
            std::thread::sleep(Duration::from_millis(5));
        }
        let _second = post_streamed(&server, &call(2));
        while server.running_calls().len() < 2 {
            assert!(std::time::Instant::now() < deadline, "the call never ran");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut ids: Vec<String> = server.running_calls().into_iter().map(|c| c.id).collect();
        ids.sort();
        assert_eq!(ids, ["toolu_a", "toolu_b"]);

        assert!(server.cancel_call("toolu_a"));
        assert!(!server.cancel_call("toolu_x"));
        while server.running_calls().len() > 1 {
            assert!(std::time::Instant::now() < deadline, "the call went on");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(server.running_calls()[0].id, "toolu_b");
        server.cancel_running();
    }

    /// Lists the calls running beside it and stops the one its `stop` names.
    struct Beside;

    impl Tool for Beside {
        fn name(&self) -> &str {
            "beside"
        }
        fn description(&self) -> &str {
            "lists and stops the others"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }
        fn execute(
            &self,
            call: &ToolCall,
            ctx: &ToolContext,
            _on_update: &mut dyn FnMut(ToolUpdate),
            _cancel: &CancelToken,
        ) -> ToolResultMessage {
            let running = ctx.running.as_ref().expect("the server says what runs");
            let listed: Vec<String> = running.0.list().into_iter().map(|c| c.id).collect();
            let stopped = call.arguments["stop"]
                .as_str()
                .is_some_and(|id| running.0.stop(id));
            ToolResultMessage::text(call, format!("{} {stopped}", listed.join(",")))
        }
    }

    /// A call sees the agent's other calls running beside it, not itself,
    /// and stops one of them by the agent's id.
    #[test]
    fn a_call_sees_and_stops_the_calls_beside_it() {
        let done = Arc::new(AtomicBool::new(false));
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(UntilCancelled(Arc::clone(&done))));
        tools.insert(Arc::new(Beside));
        let server = McpServer::start(tools, Box::new(Guard), ToolContext::new("/tmp")).unwrap();
        server.set_call_ids(Box::new(|name, _| match name {
            "wait" => vec!["toolu_wait".to_string()],
            "beside" => vec!["toolu_me".to_string(), "toolu_me2".to_string()],
            _ => Vec::new(),
        }));
        let _waiting = post_streamed(
            &server,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": "wait", "arguments": {} } }),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while server.running_calls().is_empty() {
            assert!(std::time::Instant::now() < deadline, "the call never ran");
            std::thread::sleep(Duration::from_millis(5));
        }
        let token = server.token().to_string();
        let beside = |id: u64, args: Value| {
            json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call",
                    "params": { "name": "beside", "arguments": args } })
        };
        let (_, body) = post(&server, &token, &beside(2, json!({})));
        assert!(body.contains("toolu_wait false"), "{body}");
        assert!(!body.contains("toolu_me"), "not itself: {body}");
        let (_, body) = post(&server, &token, &beside(3, json!({ "stop": "toolu_wait" })));
        assert!(body.contains("toolu_wait true"), "{body}");
        while server.is_running() {
            assert!(std::time::Instant::now() < deadline, "the call went on");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done.load(Ordering::Acquire));
    }

    /// Says which of the context's people a call was given.
    struct WhoIsThere;

    impl Tool for WhoIsThere {
        fn name(&self) -> &str {
            "who"
        }
        fn description(&self) -> &str {
            "Report the call's context"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }
        fn execute(
            &self,
            call: &ToolCall,
            ctx: &ToolContext,
            _on_update: &mut dyn FnMut(ToolUpdate),
            _cancel: &CancelToken,
        ) -> ToolResultMessage {
            let text = format!(
                "{} asker={} suggester={} withdrawn={}",
                ctx.cwd.display(),
                ctx.asker.is_some(),
                ctx.suggester.is_some(),
                ctx.withdrawn.is_some(),
            );
            ToolResultMessage::text(call, text)
        }
    }

    struct Snapshot;

    impl Tool for Snapshot {
        fn name(&self) -> &str {
            "snap"
        }
        fn description(&self) -> &str {
            "Return a picture"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }
        fn execute(
            &self,
            call: &ToolCall,
            _ctx: &ToolContext,
            _on_update: &mut dyn FnMut(ToolUpdate),
            _cancel: &CancelToken,
        ) -> ToolResultMessage {
            ToolResultMessage::text(call, "Image shot.png")
                .with_images(vec![("image/png".into(), "QUJD".into())])
        }
    }

    /// A picture a tool returns reaches an external agent as an MCP image
    /// block after the text.
    #[test]
    fn an_image_goes_back_as_an_image_block() {
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(Snapshot));
        let server = McpServer::start(tools, Box::new(Guard), ToolContext::new("/work")).unwrap();
        let token = server.token().to_string();
        let (_, body) = post(
            &server,
            &token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": "snap", "arguments": {} } }),
        );
        let result = &serde_json::from_str::<Value>(&body).unwrap()["result"];
        assert_eq!(
            result["content"],
            json!([
                { "type": "text", "text": "Image shot.png" },
                { "type": "image", "mimeType": "image/png", "data": "QUJD" },
            ])
        );
    }

    /// `question` and `suggest_command` served to an external agent reach
    /// the user only through the context the server was started with.
    #[test]
    fn a_call_runs_with_the_servers_context() {
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(WhoIsThere));
        let cancel = CancelToken::new();
        let (asker, _questions) = termide_agent_core::question_channel(cancel.clone());
        let (suggester, _suggestions) = termide_agent_core::suggestion_channel(cancel);
        let context = ToolContext {
            asker: Some(asker),
            suggester: Some(suggester),
            ..ToolContext::new("/work")
        };
        let server = McpServer::start(tools, Box::new(Guard), context).unwrap();
        let token = server.token().to_string();
        let (_, body) = post(
            &server,
            &token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": "who", "arguments": {} } }),
        );
        let result = &serde_json::from_str::<Value>(&body).unwrap()["result"];
        assert_eq!(
            result["content"][0]["text"],
            "/work asker=true suggester=true withdrawn=true"
        );
    }

    #[test]
    fn initialize_agrees_only_to_a_version_the_server_speaks() {
        assert_eq!(agreed_version(Some("2025-06-18")), "2025-06-18");
        assert_eq!(agreed_version(Some("2024-11-05")), "2024-11-05");
        assert_eq!(agreed_version(Some("1999-01-01")), SERVER_VERSIONS[0]);
        assert_eq!(agreed_version(Some("anything")), SERVER_VERSIONS[0]);
        assert_eq!(agreed_version(None), SERVER_VERSIONS[0]);
    }

    #[test]
    fn tools_are_listed_and_called_through_the_hooks() {
        let server = server();
        let token = server.token().to_string();
        let (status, body) = post(
            &server,
            &token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize",
                     "params": { "protocolVersion": "2025-06-18" } }),
        );
        assert_eq!(status, "HTTP/1.1 200 OK");
        let init: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "termide");
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");

        let (status, _) = post(
            &server,
            &token,
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        );
        assert_eq!(status, "HTTP/1.1 202 Accepted");

        let (_, body) = post(
            &server,
            &token,
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        );
        let list: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(list["result"]["tools"][0]["name"], "echo");
        assert_eq!(list["result"]["tools"][0]["inputSchema"]["type"], "object");

        let call = |text: &str| {
            let (_, body) = post(
                &server,
                &token,
                &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                         "params": { "name": "echo", "arguments": { "text": text } } }),
            );
            serde_json::from_str::<Value>(&body).unwrap()["result"].clone()
        };
        let said = call("hello");
        assert_eq!(said["content"][0]["text"], "hello");
        assert_eq!(said["isError"], false);
        // The hooks judge the call, as they would in the built-in loop.
        let refused = call("secret");
        assert_eq!(refused["isError"], true);
        assert!(refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("not that"));
    }

    /// A client that takes event streams gets the call's answer as one,
    /// after keepalive comments while it runs.
    #[test]
    fn a_tool_call_is_answered_as_an_event_stream() {
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(Echo));
        let server = McpServer::start_with(
            tools,
            Box::new(Guard),
            ToolContext::new("/tmp"),
            Duration::from_millis(20),
        )
        .unwrap();
        let mut stream = post_streamed(
            &server,
            &json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                     "params": { "name": "echo", "arguments": { "text": "hi" } } }),
        );
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
        assert!(head.contains("Content-Type: text/event-stream"), "{head}");
        let data = body
            .lines()
            .find_map(|line| line.strip_prefix("data: "))
            .expect("an event with the response");
        let reply: Value = serde_json::from_str(data).unwrap();
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["result"]["content"][0]["text"], "hi");
    }

    /// A call whose client went away is cancelled, so it does not hold the
    /// hooks — and every call after it — for good.
    #[test]
    fn a_call_whose_client_went_away_is_cancelled() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(UntilCancelled(Arc::clone(&cancelled))));
        let server = McpServer::start_with(
            tools,
            Box::new(Guard),
            ToolContext::new("/tmp"),
            Duration::from_millis(20),
        )
        .unwrap();
        let mut stream = post_streamed(
            &server,
            &json!({ "jsonrpc": "2.0", "id": 8, "method": "tools/call",
                     "params": { "name": "wait", "arguments": {} } }),
        );
        let mut head = [0u8; 15];
        stream.read_exact(&mut head).unwrap();
        assert_eq!(&head, b"HTTP/1.1 200 OK");
        drop(stream);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !cancelled.load(Ordering::Acquire) {
            assert!(std::time::Instant::now() < deadline, "the call ran on");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A call that names a progress token hears growing progress while it
    /// runs: Claude Code aborts one silent for five minutes, and a keepalive
    /// comment is not progress to it.
    #[test]
    fn a_long_call_reports_progress_to_its_token() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(UntilCancelled(Arc::clone(&cancelled))));
        let server = McpServer::start_with(
            tools,
            Box::new(Guard),
            ToolContext::new("/tmp"),
            Duration::from_millis(20),
        )
        .unwrap();
        let stream = post_streamed(
            &server,
            &json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call",
                     "params": { "name": "wait", "arguments": {},
                                 "_meta": { "progressToken": 9 } } }),
        );
        let mut progress = Vec::new();
        for line in BufReader::new(&stream).lines() {
            let line = line.unwrap();
            assert_ne!(line, ": keepalive", "a comment instead of progress");
            if let Some(data) = line.strip_prefix("data: ") {
                let note: Value = serde_json::from_str(data).unwrap();
                assert_eq!(note["method"], "notifications/progress");
                assert_eq!(note["params"]["progressToken"], 9);
                progress.push(note["params"]["progress"].as_u64().unwrap());
                if progress.len() == 2 {
                    break;
                }
            }
        }
        assert!(progress[0] < progress[1], "{progress:?}");
        assert!(!cancelled.load(Ordering::Acquire), "the call still runs");
        drop(stream);
    }

    /// A long call holds up no other: the hooks judge one call at a time,
    /// but the tools run side by side.
    #[test]
    fn a_long_call_holds_up_no_other() {
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut tools = ToolRegistry::new();
        tools.insert(Arc::new(Echo));
        tools.insert(Arc::new(UntilCancelled(Arc::clone(&cancelled))));
        let server = McpServer::start_with(
            tools,
            Box::new(Guard),
            ToolContext::new("/tmp"),
            Duration::from_millis(20),
        )
        .unwrap();
        let mut long = post_streamed(
            &server,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                     "params": { "name": "wait", "arguments": {} } }),
        );
        let mut head = [0u8; 15];
        long.read_exact(&mut head).unwrap();
        let (_, body) = post(
            &server,
            server.token(),
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                     "params": { "name": "echo", "arguments": { "text": "meanwhile" } } }),
        );
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(reply["result"]["content"][0]["text"], "meanwhile");
        assert!(
            !cancelled.load(Ordering::Acquire),
            "the long call still runs"
        );
        drop(long);
    }

    #[test]
    fn only_the_holder_of_the_token_is_served() {
        let server = server();
        let (status, _) = post(
            &server,
            "wrong",
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        );
        assert_eq!(status, "HTTP/1.1 401 Unauthorized");
        assert!(server.url().starts_with("http://127.0.0.1:"));
        assert_eq!(server.token().len(), 32);
    }
}
