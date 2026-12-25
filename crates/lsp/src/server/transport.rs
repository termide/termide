//! JSON-RPC transport for the LSP server: the reader/stderr loops, inbound
//! message dispatch, request-id correlation, and outbound request/notification
//! framing. The typed feature API (`completion`, `hover`, …) lives in the
//! parent `server` module and drives this layer through `send_request` /
//! `send_notification`.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use lsp_types::{InitializeResult, PublishDiagnosticsParams, ServerCapabilities, WorkspaceEdit};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;

use crate::protocol::{
    encode_message, read_frame, JsonRpcMessage, JsonRpcNotification, JsonRpcRequest,
    JsonRpcResponse, RequestId,
};

use super::{CrashNotice, LspServer, PendingRequests, Published, ServerStatus};

/// What both I/O threads need to give the connection up.
pub(super) struct Connection {
    pub(super) pending: PendingRequests,
    pub(super) status: Arc<Mutex<ServerStatus>>,
    pub(super) crash_notice: CrashNotice,
}

/// Where the reader puts what the server sends.
pub(super) struct Inbound {
    pub(super) capabilities: Arc<Mutex<Option<ServerCapabilities>>>,
    pub(super) active_progress: Arc<Mutex<HashSet<String>>>,
    /// Checks begun of the kind the server runs on save.
    pub(super) save_checks: Arc<AtomicU64>,
    pub(super) published: Published,
    pub(super) diagnostics_tx: mpsc::Sender<PublishDiagnosticsParams>,
    pub(super) apply_edit_tx: mpsc::Sender<WorkspaceEdit>,
    pub(super) writer_tx: mpsc::Sender<String>,
}

const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(30);

/// `initializationOptions` a server needs at `initialize` to opt out of
/// behaviour we do not want on its default. Keyed by the server's command:
/// this document has no meaning outside the server it was written for, so
/// each entry states the option its server actually reads. Only the file
/// name is compared, so an absolute path or a Windows `.exe` still matches.
pub(super) fn initialization_options(command: &str) -> Option<Value> {
    match server_name(command)? {
        // docker-language-server reports to BugSnag with telemetry set to
        // `all` unless the `initialize` request says otherwise, and
        // `initialize` is the only place it will hear us: it reads telemetry
        // from these options and, failing that, from a
        // `workspace/configuration` round-trip we never start — answering
        // that falls back to `all` again.
        "docker-language-server" => Some(serde_json::json!({ "telemetry": "off" })),
        // rust-analyzer runs `cargo check` and builds build scripts and
        // proc macros in the project's target directory by default, holding
        // its lock: a `cargo build` for the debugger, or one typed in a
        // terminal, then waits "for file lock on build directory" until the
        // check ends, and the check waits for them. `targetDir: true` gives
        // it `target/rust-analyzer` of its own, at the cost of building those
        // artifacts twice.
        "rust-analyzer" => Some(serde_json::json!({ "cargo": { "targetDir": true } })),
        _ => None,
    }
}

/// The file name of a server's command, without a Windows `.exe`.
fn server_name(command: &str) -> Option<&str> {
    let name = std::path::Path::new(command).file_name()?.to_str()?;
    Some(name.strip_suffix(".exe").unwrap_or(name))
}

/// Whether the server of `command` checks a saved file with a slower tool
/// and says so with a progress of its own ([`is_save_check`]).
pub(super) fn checks_on_save(command: &str) -> bool {
    server_name(command) == Some("rust-analyzer")
}

/// Whether the progress `token` is that of a check run on save: the
/// `cargo check` of rust-analyzer, one token for each workspace.
fn is_save_check(token: &str) -> bool {
    token.starts_with("rust-analyzer/flycheck/")
}

impl LspServer {
    /// Writer thread main loop. It writes everything queued, `shutdown` and
    /// `exit` included, and ends when every sender is gone or a write fails;
    /// a failed write loses the connection.
    pub(super) fn writer_loop(
        mut stdin: impl Write,
        writer_rx: mpsc::Receiver<String>,
        initialize_rx: mpsc::Receiver<Option<InitializeResult>>,
        connection: Connection,
    ) {
        let status = &connection.status;
        let mut initialize_rx = Some(initialize_rx);
        while let Ok(msg) = writer_rx.recv() {
            if !Self::write_message(&mut stdin, &msg) {
                Self::connection_lost(&connection, "writing to the server failed");
                break;
            }
            // A shutdown during the wait skips `initialized`, but the loop
            // goes on to write the `shutdown` and `exit` queued behind it.
            let initialize_rx = initialize_rx.take();
            if initialize_rx
                .is_some_and(|rx| Self::await_initialize(&rx, status, INITIALIZE_TIMEOUT))
            {
                let initialized =
                    JsonRpcNotification::new("initialized", Some(serde_json::json!({})));
                if let Ok(initialized) = encode_message(&initialized) {
                    if !Self::write_message(&mut stdin, &initialized) {
                        Self::connection_lost(&connection, "writing to the server failed");
                        break;
                    }
                }
            }
        }
    }

    /// Wait for the `initialize` response before letting `initialized` go out.
    /// `true` means "send `initialized`": the response arrived, the channel
    /// died, or the wait ran out — the last being the old degraded behaviour,
    /// preferred to a writer held forever. `false` means shut down instead.
    ///
    /// `timeout` is a parameter rather than the constant so the timeout path
    /// can be tested without costing 30 seconds.
    fn await_initialize(
        initialize_rx: &mpsc::Receiver<Option<InitializeResult>>,
        status: &Arc<Mutex<ServerStatus>>,
        timeout: Duration,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            match initialize_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => return true,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if Self::is_shutting_down(status) {
                        return false;
                    }
                    if Instant::now() >= deadline {
                        log::warn!("LSP: no response to initialize, sending initialized anyway");
                        return true;
                    }
                }
            }
        }
    }

    fn is_shutting_down(status: &Arc<Mutex<ServerStatus>>) -> bool {
        *status.lock().unwrap_or_else(|e| e.into_inner()) == ServerStatus::ShuttingDown
    }

    fn write_message(stdin: &mut impl Write, msg: &str) -> bool {
        if let Err(e) = stdin.write_all(msg.as_bytes()) {
            log::error!("Failed to write to LSP server: {}", e);
            return false;
        }
        if let Err(e) = stdin.flush() {
            log::error!("Failed to flush LSP server stdin: {}", e);
            return false;
        }
        true
    }

    /// Reader thread main loop: dispatch messages until the server's output
    /// ends or stops making sense, then mark the connection lost.
    pub(super) fn reader_loop(
        stdout: std::process::ChildStdout,
        connection: Connection,
        inbound: Inbound,
    ) {
        let mut reader = BufReader::new(stdout);

        // Runs through shutdown too: the reply to `shutdown` arrives here.
        // The loop ends when the process is gone and its output closes.
        let reason = loop {
            let content = match read_frame(&mut reader) {
                Ok(Some(content)) => content,
                Ok(None) => break "the server closed its output".to_string(),
                Err(e) => break format!("broken message stream: {e}"),
            };

            match serde_json::from_slice::<JsonRpcMessage>(&content) {
                Ok(JsonRpcMessage::Response(response)) => {
                    Self::handle_response(&connection.pending, &inbound.capabilities, response);
                }
                Ok(JsonRpcMessage::Notification(notification)) => {
                    Self::handle_notification(&connection.status, &inbound, notification);
                }
                Ok(JsonRpcMessage::Request(request)) => {
                    // Server-initiated requests (e.g. workspace/applyEdit)
                    Self::handle_server_request(
                        &inbound.writer_tx,
                        &inbound.apply_edit_tx,
                        request,
                    );
                }
                Err(e) => {
                    log::error!("Failed to parse LSP message: {}", e);
                }
            }
        };

        inbound
            .active_progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        Self::connection_lost(&connection, &reason);
    }

    /// The server can no longer be talked to. Every request still waiting is
    /// released — its sender dropped, so the caller's receiver disconnects
    /// instead of waiting forever — and later requests fail at once. Unless
    /// the server is being shut down on purpose, it is marked crashed and
    /// the crash is reported, once, to whoever restarts it.
    fn connection_lost(connection: &Connection, reason: &str) {
        {
            let mut pending = connection.pending.lock().unwrap_or_else(|e| e.into_inner());
            pending.closed = true;
            pending.waiting.clear();
        }
        let mut status = connection.status.lock().unwrap_or_else(|e| e.into_inner());
        match *status {
            ServerStatus::ShuttingDown
            | ServerStatus::Stopped
            | ServerStatus::Crashed
            | ServerStatus::Restarting => {}
            _ => {
                log::error!("LSP server crashed: {reason}");
                *status = ServerStatus::Crashed;
                drop(status);
                connection.crash_notice.send();
            }
        }
    }

    /// Stderr reader loop - captures server error output to journal
    pub(super) fn stderr_loop(stderr: std::process::ChildStderr, lang: &str) {
        let reader = BufReader::new(stderr);
        for line in reader.lines() {
            match line {
                Ok(line) if !line.is_empty() => {
                    // Log to journal as warning (not error, since LSP servers often
                    // write informational messages to stderr)
                    log::warn!("LSP [{}]: {}", lang, line);
                }
                Err(_) => break,
                _ => {}
            }
        }
    }

    /// Handle a response from the server: hand it to the request waiting for
    /// it, and take the server's capabilities from the reply to `initialize`.
    fn handle_response(
        pending: &PendingRequests,
        capabilities: &Arc<Mutex<Option<ServerCapabilities>>>,
        response: JsonRpcResponse,
    ) {
        let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
        let is_initialize = pending.initialize_id.as_ref() == Some(&response.id);
        if is_initialize {
            pending.initialize_id = None;
        }
        let waiting = pending.waiting.remove(&response.id);
        drop(pending);
        if let Some(result) = response.result {
            if is_initialize {
                // Read in place: only this one reply is parsed this way.
                match InitializeResult::deserialize(&result) {
                    Ok(init_result) => {
                        *capabilities.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some(init_result.capabilities)
                    }
                    Err(e) => log::warn!("LSP: unreadable initialize reply: {e}"),
                }
            }
            if let Some(tx) = waiting {
                let _ = tx.send(result);
            }
        } else if let Some(error) = response.error {
            log::warn!("LSP error {}: {}", error.code, error.message);
        }
    }

    /// Handle a notification from the server
    fn handle_notification(
        status: &Arc<Mutex<ServerStatus>>,
        inbound: &Inbound,
        notification: JsonRpcNotification,
    ) {
        match notification.method.as_str() {
            "textDocument/publishDiagnostics" => {
                if let Some(params) = notification.params {
                    if let Ok(diagnostics) = serde_json::from_value(params) {
                        Self::forward_diagnostics(status, inbound, diagnostics);
                    }
                }
            }
            "$/progress" => {
                if let Some(params) = notification.params {
                    Self::handle_progress(
                        status,
                        &inbound.active_progress,
                        &inbound.save_checks,
                        params,
                    );
                }
            }
            "window/logMessage" | "window/showMessage" => {
                // Log server messages
            }
            _ => {}
        }
    }

    /// Pass diagnostics on to the app and remember which documents carry
    /// some. Done under the status lock and never once the server is
    /// stopped, so diagnostics cleared after a shutdown stay cleared.
    fn forward_diagnostics(
        status: &Arc<Mutex<ServerStatus>>,
        inbound: &Inbound,
        diagnostics: PublishDiagnosticsParams,
    ) {
        let status = status.lock().unwrap_or_else(|e| e.into_inner());
        if *status == ServerStatus::Stopped {
            return;
        }
        {
            let mut published = inbound.published.lock().unwrap_or_else(|e| e.into_inner());
            if diagnostics.diagnostics.is_empty() {
                published.remove(&diagnostics.uri);
            } else {
                published.insert(diagnostics.uri.clone());
            }
        }
        let _ = inbound.diagnostics_tx.send(diagnostics);
        drop(status);
    }

    /// Handle $/progress notification
    fn handle_progress(
        status: &Arc<Mutex<ServerStatus>>,
        active_progress: &Arc<Mutex<HashSet<String>>>,
        save_checks: &AtomicU64,
        params: Value,
    ) {
        use lsp_types::{NumberOrString, ProgressParams, ProgressParamsValue, WorkDoneProgress};

        if let Ok(progress) = serde_json::from_value::<ProgressParams>(params) {
            let token = match &progress.token {
                NumberOrString::String(s) => s.clone(),
                NumberOrString::Number(n) => n.to_string(),
            };

            match progress.value {
                ProgressParamsValue::WorkDone(WorkDoneProgress::Begin(_begin)) => {
                    let save_check = is_save_check(&token);
                    active_progress
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(token);
                    // Counted once in progress: whoever sees the count go up
                    // sees the check under way too, until it ends.
                    if save_check {
                        save_checks.fetch_add(1, Ordering::Release);
                    }
                    // Progress moves a live server between indexing and
                    // running only: a server shutting down, stopped or
                    // crashed stays so, or its end would read as a crash.
                    let mut status = status.lock().unwrap_or_else(|e| e.into_inner());
                    if matches!(
                        *status,
                        ServerStatus::Starting | ServerStatus::Indexing | ServerStatus::Running
                    ) {
                        *status = ServerStatus::Indexing;
                    }
                }
                ProgressParamsValue::WorkDone(WorkDoneProgress::Report(_report)) => {
                    // Optional: could show percentage if available
                }
                ProgressParamsValue::WorkDone(WorkDoneProgress::End(_)) => {
                    let mut progress = active_progress.lock().unwrap_or_else(|e| e.into_inner());
                    progress.remove(&token);
                    if progress.is_empty() {
                        drop(progress); // Release before acquiring status lock
                        let mut status = status.lock().unwrap_or_else(|e| e.into_inner());
                        if *status == ServerStatus::Indexing {
                            *status = ServerStatus::Running;
                        }
                    }
                }
            }
        }
    }

    /// Handle a server-initiated request.
    ///
    /// `workspace/applyEdit` is forwarded to the app layer (which owns the
    /// buffers) and acknowledged as applied — this is the path command-based
    /// quick-fixes use, e.g. phpactor's "Import class", which performs the edit
    /// via `workspace/executeCommand` and pushes the resulting edit back here.
    /// Every other server request gets a null result.
    fn handle_server_request(
        writer_tx: &mpsc::Sender<String>,
        apply_edit_tx: &mpsc::Sender<WorkspaceEdit>,
        request: JsonRpcRequest,
    ) {
        let result = if request.method == "workspace/applyEdit" {
            let edit = request
                .params
                .and_then(|p| serde_json::from_value::<lsp_types::ApplyWorkspaceEditParams>(p).ok())
                .map(|params| params.edit);

            let applied = match edit {
                Some(edit) => apply_edit_tx.send(edit).is_ok(),
                None => false,
            };

            serde_json::to_value(lsp_types::ApplyWorkspaceEditResponse {
                applied,
                failure_reason: None,
                failed_change: None,
            })
            .unwrap_or(serde_json::Value::Null)
        } else {
            serde_json::Value::Null
        };

        let response = JsonRpcResponse {
            jsonrpc: "2.0".to_string(),
            id: request.id,
            result: Some(result),
            error: None,
        };

        if let Ok(msg) = encode_message(&response) {
            let _ = writer_tx.send(msg);
        }
    }

    /// Generate next request ID
    fn next_request_id(&self) -> RequestId {
        RequestId::Number(self.next_id.fetch_add(1, Ordering::SeqCst))
    }

    /// Send a request and return a receiver for the response
    pub(super) fn send_request<T: DeserializeOwned + Send + 'static>(
        &self,
        method: &str,
        params: impl serde::Serialize,
    ) -> Result<mpsc::Receiver<Option<T>>> {
        let id = self.next_request_id();
        let request = JsonRpcRequest::new(id.clone(), method, Some(serde_json::to_value(params)?));
        let msg = encode_message(&request)?;

        let (tx, rx) = mpsc::channel();
        {
            // Checked and inserted under one lock with `connection_lost`, so
            // no sender can slip in after the drain and wait forever.
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending.closed {
                anyhow::bail!("LSP server is not running");
            }
            pending.waiting.insert(id.clone(), tx);
            if method == "initialize" {
                pending.initialize_id = Some(id.clone());
            }
        }

        if self.writer_tx.send(msg).is_err() {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .waiting
                .remove(&id);
            anyhow::bail!("LSP server is not accepting requests");
        }

        // Convert the reply to T; ends when the reply arrives or the pending
        // entry is dropped (error reply, lost connection).
        let (result_tx, result_rx) = mpsc::channel();
        thread::spawn(move || {
            if let Ok(value) = rx.recv() {
                let result = serde_json::from_value::<T>(value).ok();
                let _ = result_tx.send(result);
            }
        });

        Ok(result_rx)
    }

    /// Send a notification (no response expected)
    pub(super) fn send_notification(&self, method: &str, params: impl serde::Serialize) {
        let notification = JsonRpcNotification::new(method, serde_json::to_value(params).ok());
        if let Ok(msg) = encode_message(&notification) {
            let _ = self.writer_tx.send(msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_server_is_told_to_send_no_telemetry() {
        // docker-language-server defaults to `all`; without this it posts
        // crash stacks and path hashes to BugSnag on the user's dime.
        let options = initialization_options("docker-language-server").expect("options");
        assert_eq!(options["telemetry"], "off");
    }

    #[test]
    fn docker_server_given_by_path_is_told_to_send_no_telemetry() {
        // A user entry may name the binary by path; the opt-out must follow.
        for command in [
            "/usr/local/bin/docker-language-server",
            "bin/docker-language-server",
            "docker-language-server.exe",
        ] {
            let options = initialization_options(command).expect("options");
            assert_eq!(options["telemetry"], "off", "{command}");
        }
        assert_eq!(initialization_options("/usr/bin/gopls"), None);
        assert_eq!(initialization_options(""), None);
    }

    #[test]
    fn rust_analyzer_builds_in_a_target_directory_of_its_own() {
        // Sharing target/ with cargo makes a debug build wait for its check.
        for command in ["rust-analyzer", "/home/u/.cargo/bin/rust-analyzer"] {
            let options = initialization_options(command).expect("options");
            assert_eq!(options["cargo"]["targetDir"], true, "{command}");
        }
    }

    #[test]
    fn other_servers_get_no_initialization_options() {
        // None of these read a `telemetry` option; sending them a document
        // written for another server is at best noise we did not justify.
        for command in [
            "pylsp",
            "typescript-language-server",
            "gopls",
            "terraform-ls",
            "phpantom_lsp",
        ] {
            assert_eq!(
                initialization_options(command),
                None,
                "{command} must initialize with no options"
            );
        }
    }

    /// A server that answers `initialize` releases the writer at once, so the
    /// queued `initialized` and everything behind it flow.
    #[test]
    fn await_initialize_returns_as_soon_as_the_response_arrives() {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(ServerStatus::Indexing));
        tx.send(None).unwrap();

        let start = Instant::now();
        assert!(LspServer::await_initialize(
            &rx,
            &status,
            INITIALIZE_TIMEOUT
        ));
        assert!(
            start.elapsed() < INITIALIZE_TIMEOUT / 2,
            "should not have waited for the deadline"
        );
    }

    /// Dropping the sender means the response was consumed or lost; the writer
    /// must not hang on it.
    #[test]
    fn await_initialize_passes_on_a_disconnected_channel() {
        let (tx, rx) = mpsc::channel::<Option<InitializeResult>>();
        let status = Arc::new(Mutex::new(ServerStatus::Indexing));
        drop(tx);

        assert!(LspServer::await_initialize(
            &rx,
            &status,
            INITIALIZE_TIMEOUT
        ));
    }

    /// Shutdown during the wait stops it: closing a panel must not have to sit
    /// through the timeout.
    #[test]
    fn await_initialize_stops_on_shutdown() {
        let (_tx, rx) = mpsc::channel::<Option<InitializeResult>>();
        let status = Arc::new(Mutex::new(ServerStatus::Indexing));
        *status.lock().unwrap() = ServerStatus::ShuttingDown;

        let start = Instant::now();
        assert!(
            !LspServer::await_initialize(&rx, &status, INITIALIZE_TIMEOUT),
            "a server going away mid-initialize is not a pass"
        );
        assert!(
            start.elapsed() < INITIALIZE_TIMEOUT / 2,
            "shutdown was noticed, not the deadline"
        );
    }

    /// A server that never answers gives up and sends `initialized` anyway —
    /// the old degraded behaviour, preferred to a writer held forever. Costs
    /// the poll interval, not the 30s the writer waits for.
    #[test]
    fn await_initialize_passes_when_no_response_arrives() {
        let (_tx, rx) = mpsc::channel::<Option<InitializeResult>>();
        let status = Arc::new(Mutex::new(ServerStatus::Indexing));

        assert!(LspServer::await_initialize(
            &rx,
            &status,
            Duration::from_millis(150)
        ));
    }

    #[test]
    fn apply_edit_request_forwards_edit_and_acks_applied() {
        let (writer_tx, writer_rx) = mpsc::channel();
        let (apply_tx, apply_rx) = mpsc::channel();
        let params = lsp_types::ApplyWorkspaceEditParams {
            label: Some("Import class".into()),
            edit: WorkspaceEdit::default(),
        };
        let request = JsonRpcRequest::new(
            7u64,
            "workspace/applyEdit",
            Some(serde_json::to_value(params).unwrap()),
        );

        LspServer::handle_server_request(&writer_tx, &apply_tx, request);

        // The edit is forwarded to the app layer for application...
        assert!(apply_rx.try_recv().is_ok());
        // ...and the server is told it was applied.
        let msg = writer_rx.try_recv().unwrap();
        assert!(msg.contains("\"applied\":true"));
        assert!(msg.contains("\"id\":7"));
    }

    #[test]
    fn other_server_request_gets_null_result_and_no_edit() {
        let (writer_tx, writer_rx) = mpsc::channel();
        let (apply_tx, apply_rx) = mpsc::channel();
        let request =
            JsonRpcRequest::new(3u64, "window/workDoneProgress/create", Some(Value::Null));

        LspServer::handle_server_request(&writer_tx, &apply_tx, request);

        // Nothing is forwarded for application, and a null result is returned.
        assert!(apply_rx.try_recv().is_err());
        let msg = writer_rx.try_recv().unwrap();
        assert!(msg.contains("\"result\":null"));
    }

    fn progress(kind: &str) -> Value {
        serde_json::json!({ "token": "t", "value": { "kind": kind, "title": "Indexing" } })
    }

    /// Progress a server reports while it shuts down leaves it shutting
    /// down: set back to running, its clean exit was logged as a crash.
    #[test]
    fn progress_does_not_take_a_server_out_of_shutdown() {
        let active = Arc::new(Mutex::new(HashSet::new()));
        for end in [
            ServerStatus::ShuttingDown,
            ServerStatus::Stopped,
            ServerStatus::Crashed,
        ] {
            let status = Arc::new(Mutex::new(end));
            LspServer::handle_progress(&status, &active, &AtomicU64::new(0), progress("begin"));
            assert_eq!(*status.lock().unwrap(), end);
            LspServer::handle_progress(&status, &active, &AtomicU64::new(0), progress("end"));
            assert_eq!(*status.lock().unwrap(), end);
        }

        let status = Arc::new(Mutex::new(ServerStatus::Running));
        LspServer::handle_progress(&status, &active, &AtomicU64::new(0), progress("begin"));
        assert_eq!(*status.lock().unwrap(), ServerStatus::Indexing);
        LspServer::handle_progress(&status, &active, &AtomicU64::new(0), progress("end"));
        assert_eq!(*status.lock().unwrap(), ServerStatus::Running);
    }

    /// The start of a check on save is counted, no other work is, and only
    /// rust-analyzer is known to run one.
    #[test]
    fn the_checks_run_on_save_are_counted() {
        let active = Arc::new(Mutex::new(HashSet::new()));
        let status = Arc::new(Mutex::new(ServerStatus::Running));
        let checks = AtomicU64::new(0);
        let send = |token: &str, kind: &str| {
            let params = serde_json::json!({
                "token": token, "value": { "kind": kind, "title": "" }
            });
            LspServer::handle_progress(&status, &active, &checks, params);
            checks.load(Ordering::Acquire)
        };
        assert_eq!(send("rustAnalyzer/cachePriming", "begin"), 0);
        assert_eq!(send("rust-analyzer/flycheck/0", "begin"), 1);
        assert_eq!(send("rust-analyzer/flycheck/0", "end"), 1);
        assert_eq!(send("rust-analyzer/flycheck/0", "begin"), 2);

        assert!(checks_on_save("/opt/bin/rust-analyzer"));
        assert!(checks_on_save("rust-analyzer.exe"));
        assert!(!checks_on_save("gopls"));
    }

    /// Only the reply to `initialize` sets the capabilities; another reply
    /// that happens to parse as one (`{"capabilities": …}`) does not.
    #[test]
    fn only_the_initialize_reply_carries_capabilities() {
        let pending: PendingRequests = Default::default();
        let capabilities = Arc::new(Mutex::new(None));
        let (tx, rx) = mpsc::channel();
        {
            let mut p = pending.lock().unwrap();
            p.waiting.insert(RequestId::Number(2), tx);
            p.initialize_id = Some(RequestId::Number(1));
        }
        let reply = |id, result: Value| JsonRpcResponse {
            jsonrpc: "2.0".into(),
            id: RequestId::Number(id),
            result: Some(result),
            error: None,
        };
        let looks_like = serde_json::json!({ "capabilities": { "hoverProvider": true } });
        LspServer::handle_response(&pending, &capabilities, reply(2, looks_like.clone()));
        assert!(capabilities.lock().unwrap().is_none());
        assert_eq!(
            rx.try_recv().unwrap(),
            looks_like,
            "still handed to its request"
        );

        LspServer::handle_response(
            &pending,
            &capabilities,
            reply(
                1,
                serde_json::json!({ "capabilities": { "hoverProvider": true } }),
            ),
        );
        assert!(capabilities.lock().unwrap().is_some());
        assert!(pending.lock().unwrap().initialize_id.is_none());
    }
}
