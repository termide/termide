//! The JSON-RPC wire: requests and their answers, notifications, the read
//! loop, and why a connection closed.

use super::*;

impl Shared {
    pub(crate) fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.request_classified(method, params, timeout)
            .map_err(|failure| failure.text)
    }

    /// [`Self::request`], its failure classified.
    pub(crate) fn request_classified(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RpcFailure> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, tx);
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(error) = self.write(&message) {
            self.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&id);
            let shut_down = self
                .writer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_none();
            // An agent that exited before reading fails the write with a
            // broken pipe: the same end as a closed connection, whose last
            // stderr line says why.
            return Err(if shut_down {
                RpcFailure::new(error, FailureKind::AgentDied)
            } else {
                self.connection_closed(method)
            });
        }
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id);
                return Err(RpcFailure::new(
                    format!("{method}: no reply within {} s", timeout.as_secs()),
                    FailureKind::Transient,
                ));
            }
            match rx.recv_timeout(left.min(Duration::from_millis(100))) {
                Ok(reply) => {
                    return reply.map_err(|failure| RpcFailure {
                        text: format!("{method}: {}", failure.text),
                        ..failure
                    })
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(self.connection_closed(method)),
            }
        }
    }

    /// The failure of a request the agent hung up on, with the last line it
    /// printed to stderr.
    pub(crate) fn connection_closed(&self, method: &str) -> RpcFailure {
        let mut text = format!("{method}: the agent closed the connection");
        if let Some(line) = self.stderr.as_ref().and_then(|t| t.last(STDERR_GRACE)) {
            text = format!("{text}: {line}");
        }
        RpcFailure::new(text, FailureKind::AgentDied)
    }

    pub(crate) fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.write(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    pub(crate) fn write(&self, message: &Value) -> Result<(), String> {
        let mut line = message.to_string();
        line.push('\n');
        let mut guard = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        let writer = guard.as_mut().ok_or("the agent was shut down")?;
        writer
            .write_all(line.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|error| format!("cannot write to the agent: {error}"))
    }

    /// Answer a request of the agent's. Nothing else can be done when the
    /// write fails — the agent's input is gone — but the log says so, since
    /// the agent may wait on the answer that never came.
    pub(crate) fn reply(&self, message: &Value) {
        if let Err(error) = self.write(message) {
            log::warn!("acp {}: an answer was lost: {error}", self.name);
        }
    }

    pub(crate) fn read_loop(self: Arc<Self>, reader: impl Read) {
        for line in BufReader::new(reader).lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let message: Value = match serde_json::from_str(&line) {
                Ok(message) => message,
                Err(error) => {
                    log::debug!("acp {}: not JSON ({error})", self.name);
                    continue;
                }
            };
            // The agent's own requests may carry a string id; only the
            // answers to ours are known to be numbers.
            let has_id = message.get("id").is_some_and(|id| !id.is_null());
            match (
                has_id.then(|| message["id"].as_u64()),
                message.get("method"),
            ) {
                (Some(None), None) => {}
                (Some(Some(id)), None) => {
                    let steered = self
                        .steering_out
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&id);
                    if let Some(steered) = steered {
                        self.steering_answered(steered, &message);
                        continue;
                    }
                    let reply = match message.get("error") {
                        Some(error) => Err(RpcFailure {
                            text: format!(
                                "{} (code {})",
                                error["message"].as_str().unwrap_or("error"),
                                error["code"]
                            ),
                            class: classify_rpc_error(error),
                        }),
                        None => Ok(message["result"].clone()),
                    };
                    if let Some(tx) = self
                        .pending
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&id)
                    {
                        let _ = tx.send(reply);
                    }
                }
                (Some(_), Some(method)) => {
                    let method = method.as_str().unwrap_or("").to_string();
                    self.serve_request(message["id"].clone(), &method, &message["params"]);
                }
                (None, Some(method)) => {
                    if method == "session/update" {
                        let params = &message["params"];
                        if self.side_update(params["sessionId"].as_str(), &params["update"]) {
                            continue;
                        }
                        self.note_update(&params["update"]);
                        self.on_update(&params["update"]);
                    } else {
                        log::debug!("acp {}: notification {method}", self.name);
                    }
                }
                (None, None) => {}
            }
        }
        // Messages handed to the turn and not yet logged never got there, or
        // not for sure: they go back to the front of the queue, in the order
        // they were sent, rather than counting as handed over for good. Done
        // before the pending prompt learns of the end, so the turn's end
        // finds them where it finds the rest of the queue.
        let mut back =
            std::mem::take(&mut *self.steered.lock().unwrap_or_else(PoisonError::into_inner));
        let mut out: Vec<_> = self
            .steering_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .collect();
        out.sort_by_key(|(id, _)| *id);
        back.extend(out.into_iter().map(|(_, message)| message));
        if !back.is_empty() {
            self.queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .splice(0..0, back);
            self.report_queue();
        }
        // The agent is gone: later prompts are refused, and a pending one
        // learns it. In that order, so the turn's end finds the connection
        // failed and leaves the queue for the panel to take back, rather
        // than sending it as a turn that cannot go.
        // A handshake under way says why itself: its request fails on the
        // closed connection, with the agent's last stderr line, once the
        // stream has ended. A generic reason set here meanwhile would be read
        // first by whoever waits for the start.
        {
            let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
            if matches!(*conn, Conn::Ready { .. }) {
                *conn = Conn::Failed("the agent exited".into());
            }
        }
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

pub(crate) type Pending = Arc<Mutex<HashMap<u64, Sender<Result<Value, RpcFailure>>>>>;

/// A request that failed: the error as the panel shows it, and its kind.
#[derive(Debug, Clone)]
pub(crate) struct RpcFailure {
    pub(crate) text: String,
    pub(crate) class: Failure,
}

impl RpcFailure {
    fn new(text: String, kind: FailureKind) -> Self {
        Self {
            text,
            class: Failure::new(kind),
        }
    }
}

/// Classify a JSON-RPC error of the agent. ACP has no codes of its own for
/// limits, so the adapters' `data.errorKind` (Claude Code's: the SDK's
/// assistant-message error) is read first, then the text — which is all
/// Codex and Gemini CLI give.
pub(crate) fn classify_rpc_error(error: &Value) -> Failure {
    let message = error["message"].as_str().unwrap_or_default();
    let from_text = Failure::from_text(message);
    // `authRequired` in ACP.
    if error["code"].as_i64() == Some(-32000) {
        return Failure::new(FailureKind::Auth);
    }
    let kind = match error["data"]["errorKind"].as_str() {
        // A subscription's usage limit is reported as a rate limit too.
        Some("rate_limit") if from_text.kind == FailureKind::QuotaExhausted => {
            FailureKind::QuotaExhausted
        }
        Some("rate_limit") => FailureKind::RateLimited,
        Some("billing_error" | "account_on_hold") => FailureKind::QuotaExhausted,
        Some(
            "authentication_failed"
            | "oauth_org_not_allowed"
            | "verification_required"
            | "cloud_credential_error",
        ) => FailureKind::Auth,
        Some("overloaded" | "server_error") => FailureKind::Transient,
        Some("invalid_request" | "model_not_found") => FailureKind::BadRequest,
        Some("transport_lost" | "worker_shutdown") => FailureKind::AgentDied,
        _ => from_text.kind,
    };
    Failure::new(kind).with_reset_from(message)
}

pub(crate) type SharedWriter = Arc<Mutex<Option<Box<dyn Write + Send>>>>;

/// How long a request that saw the agent hang up waits for the rest of what
/// it printed on stderr, which says why.
pub(crate) const STDERR_GRACE: Duration = Duration::from_millis(300);

/// The last line the agent's process printed on stderr. "Closed the
/// connection" alone does not say why it went: a launcher refused to run it
/// (`Permission denied`), a missing login, a crash — the line does.
#[derive(Default)]
pub(crate) struct StderrTail {
    /// The last non-empty line, and whether the stream has ended.
    state: Mutex<(Option<String>, bool)>,
    ended: Condvar,
}

impl StderrTail {
    /// Read `stderr` to its end on a thread of its own, logging each line.
    pub(crate) fn follow(self: &Arc<Self>, agent: String, stderr: impl Read + Send + 'static) {
        let tail = Arc::clone(self);
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                log::debug!("acp {agent}: {line}");
                let line = line.trim();
                if !line.is_empty() {
                    tail.state.lock().unwrap_or_else(PoisonError::into_inner).0 =
                        Some(line.to_string());
                }
            }
            tail.state.lock().unwrap_or_else(PoisonError::into_inner).1 = true;
            tail.ended.notify_all();
        });
    }

    /// The last line, once the stream has ended or `grace` has passed.
    fn last(&self, grace: Duration) -> Option<String> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (state, _) = self
            .ended
            .wait_timeout_while(state, grace, |(_, ended)| !*ended)
            .unwrap_or_else(PoisonError::into_inner);
        state.0.clone()
    }
}

pub(crate) fn rpc_reply(id: Value, result: Result<Value, String>) -> Value {
    match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(message) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": message } })
        }
    }
}
