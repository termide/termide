//! A session driven by a scripted adapter: what it sends is read back from
//! the writer, what the adapter answers is put in its inbox.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use super::*;
use crate::dap::adapter::Console;
use crate::dap::transport::read_message;

#[derive(Clone, Default)]
struct Wire(Arc<Mutex<Vec<u8>>>);

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Harness {
    session: Session,
    wire: Wire,
    read: usize,
    tx: Sender<Incoming>,
    adapter_seq: i64,
}

impl Harness {
    fn new(breakpoints: Vec<Breakpoint>) -> Self {
        let (tx, rx) = mpsc::channel();
        let spec = LaunchSpec {
            adapter: Adapter::LldbDap,
            debugger_settings: Default::default(),
            adapter_args: Vec::new(),
            program: "target/debug/app".into(),
            args: vec!["--flag".into()],
            cwd: "/p".into(),
            build: None,
            env: Vec::new(),
            label: "app".into(),
            console: Console::Panel,
            tty: None,
        };
        let mut session = Session::new(spec, breakpoints, rx, tx.clone());
        let wire = Wire::default();
        session.connect(Box::new(wire.clone()));
        Self {
            session,
            wire,
            read: 0,
            tx,
            adapter_seq: 1000,
        }
    }

    /// The requests sent since the last call.
    fn sent(&mut self) -> Vec<Value> {
        let bytes = self.wire.0.lock().unwrap().clone();
        let mut reader = io::BufReader::new(&bytes[self.read..]);
        let mut out = Vec::new();
        while let Some(message) = read_message(&mut reader).unwrap() {
            out.push(message);
        }
        self.read = bytes.len();
        out
    }

    fn commands(&mut self) -> Vec<String> {
        self.sent()
            .iter()
            .map(|m| m["command"].as_str().unwrap().to_string())
            .collect()
    }

    fn last_seq_of(&self, command: &str) -> i64 {
        let bytes = self.wire.0.lock().unwrap().clone();
        let mut reader = io::BufReader::new(bytes.as_slice());
        let mut seq = None;
        while let Some(m) = read_message(&mut reader).unwrap() {
            if m["command"] == command && m["type"] == "request" {
                seq = m["seq"].as_i64();
            }
        }
        seq.unwrap_or_else(|| panic!("no {command} was sent"))
    }

    fn respond(&mut self, command: &str, body: Value) {
        let request_seq = self.last_seq_of(command);
        self.adapter_seq += 1;
        let message = json!({
            "seq": self.adapter_seq,
            "type": "response",
            "request_seq": request_seq,
            "command": command,
            "success": true,
            "body": body,
        });
        self.tx.send(Incoming::Message(message)).unwrap();
        self.session.poll();
    }

    fn event(&mut self, event: &str, body: Value) {
        self.adapter_seq += 1;
        let message = json!({
            "seq": self.adapter_seq,
            "type": "event",
            "event": event,
            "body": body,
        });
        self.tx.send(Incoming::Message(message)).unwrap();
        self.session.poll();
    }

    /// Run the session up to a stop at `main.rs:4` with locals fetched.
    fn stopped_at_breakpoint() -> Self {
        let mut h = Harness::new(vec![bp("/p/src/main.rs", 4)]);
        h.respond(
            "initialize",
            json!({ "supportsConfigurationDoneRequest": true }),
        );
        h.event("initialized", json!({}));
        h.respond("launch", json!({}));
        h.respond(
            "threads",
            json!({ "threads": [{ "id": 1, "name": "main" }] }),
        );
        h.event("stopped", json!({ "reason": "breakpoint", "threadId": 1 }));
        h.respond(
            "stackTrace",
            json!({ "stackFrames": [
                { "id": 10, "name": "app::main", "line": 4, "column": 5,
                  "source": { "path": "/p/src/main.rs" } },
                { "id": 11, "name": "std::rt::lang_start", "line": 1, "column": 1 }
            ]}),
        );
        h.respond(
            "scopes",
            json!({ "scopes": [
                { "name": "Locals", "variablesReference": 5, "expensive": false },
                { "name": "Registers", "variablesReference": 6, "expensive": true }
            ]}),
        );
        h.respond(
            "variables",
            json!({ "variables": [
                { "name": "a", "value": "41", "type": "i32", "variablesReference": 0 },
                { "name": "v", "value": "size=2", "type": "Vec<i32>", "variablesReference": 7 }
            ]}),
        );
        h.sent();
        h
    }
}

fn bp(path: &str, line: usize) -> Breakpoint {
    Breakpoint {
        path: path.into(),
        line,
    }
}

#[test]
fn a_launch_sets_the_breakpoints_and_stops_with_frames_and_locals() {
    let mut h = Harness::new(vec![bp("/p/src/main.rs", 4), bp("/p/tool.py", 1)]);
    let init = h.sent();
    assert_eq!(init[0]["command"], "initialize");
    assert_eq!(init[0]["arguments"]["linesStartAt1"], true);

    h.respond(
        "initialize",
        json!({ "supportsConfigurationDoneRequest": true }),
    );
    let launch = h.sent();
    assert_eq!(launch[0]["command"], "launch");
    assert_eq!(launch[0]["arguments"]["program"], "target/debug/app");
    assert_eq!(launch[0]["arguments"]["args"], json!(["--flag"]));

    h.event("initialized", json!({}));
    let config = h.sent();
    let commands: Vec<&str> = config
        .iter()
        .map(|m| m["command"].as_str().unwrap())
        .collect();
    // The Python file is not lldb's.
    assert_eq!(commands, ["setBreakpoints", "configurationDone", "threads"]);
    assert_eq!(config[0]["arguments"]["source"]["path"], "/p/src/main.rs");
    assert_eq!(
        config[0]["arguments"]["breakpoints"],
        json!([{ "line": 4 }])
    );

    h.respond("launch", json!({}));
    assert_eq!(h.session.status, Status::Running);

    let h = Harness::stopped_at_breakpoint();
    assert!(matches!(&h.session.status, Status::Stopped { reason, .. } if reason == "breakpoint"));
    assert_eq!(h.session.frames.len(), 2);
    assert_eq!(
        h.session.execution_point(),
        Some((PathBuf::from("/p/src/main.rs"), 4))
    );
    let locals = &h.session.scopes[0];
    assert!(locals.expanded, "the first cheap scope opens by itself");
    assert!(
        !h.session.scopes[1].expanded,
        "an expensive one stays closed"
    );
    let names: Vec<&str> = locals
        .children
        .as_ref()
        .unwrap()
        .iter()
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(names, ["a", "v"]);
}

#[test]
fn a_variable_opens_on_demand_and_closes_again() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.toggle_variable(&[0, 1]);
    let sent = h.sent();
    assert_eq!(sent[0]["command"], "variables");
    assert_eq!(sent[0]["arguments"]["variablesReference"], 7);
    h.respond(
        "variables",
        json!({ "variables": [{ "name": "[0]", "value": "1", "variablesReference": 0 }] }),
    );
    let v = &h.session.scopes[0].children.as_ref().unwrap()[1];
    assert!(v.expanded);
    assert_eq!(v.children.as_ref().unwrap()[0].name, "[0]");

    // Closing and reopening needs no new request.
    h.session.toggle_variable(&[0, 1]);
    h.session.toggle_variable(&[0, 1]);
    assert!(h.sent().is_empty());
}

#[test]
fn a_step_resumes_and_a_late_answer_is_dropped() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.step_over();
    let sent = h.sent();
    assert_eq!(sent[0]["command"], "next");
    assert_eq!(sent[0]["arguments"]["threadId"], 1);
    assert_eq!(h.session.status, Status::Running);
    assert_eq!(h.session.execution_point(), None);

    // The stack of the stop before the step arrives after it: ignored.
    h.respond(
        "stackTrace",
        json!({ "stackFrames": [{ "id": 99, "name": "stale", "line": 1 }] }),
    );
    assert!(h.session.frames.is_empty());
}

impl Harness {
    /// Answer the last `command` with a failure saying `message`.
    fn refuse(&mut self, command: &str, message: &str) {
        let request_seq = self.last_seq_of(command);
        self.adapter_seq += 1;
        let message = json!({
            "seq": self.adapter_seq, "type": "response", "request_seq": request_seq,
            "command": command, "success": false, "message": message,
        });
        self.tx.send(Incoming::Message(message)).unwrap();
        self.session.poll();
    }
}

/// A step the adapter refuses leaves the program where it was: the session
/// showed it running and ignored every key until it was ended.
#[test]
fn a_refused_step_brings_the_stop_back() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.step_over();
    assert_eq!(h.session.status, Status::Running);
    h.sent();
    h.refuse("next", "cannot step: the thread is not stopped");
    assert!(
        matches!(&h.session.status, Status::Stopped { reason, .. } if reason == "breakpoint"),
        "{:?}",
        h.session.status
    );
    assert_eq!(h.commands(), ["stackTrace"], "the stop is fetched again");
    h.respond(
        "stackTrace",
        json!({ "stackFrames": [{ "id": 10, "name": "app::main", "line": 4,
                                  "source": { "path": "/p/src/main.rs" } }] }),
    );
    assert_eq!(
        h.session.execution_point(),
        Some((PathBuf::from("/p/src/main.rs"), 4))
    );
    assert!(
        h.session
            .output
            .iter()
            .any(|l| l.kind == OutputKind::Error
                && l.text == "cannot step: the thread is not stopped")
    );
    // Stopped again, the keys act.
    h.sent();
    h.session.continue_();
    assert_eq!(h.commands(), ["continue"]);
}

/// A refusal that arrives after the program stopped again elsewhere does not
/// take that stop back.
#[test]
fn a_late_refusal_leaves_a_newer_stop() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.continue_();
    h.event("stopped", json!({ "reason": "step", "threadId": 1 }));
    h.refuse("continue", "late");
    assert!(matches!(&h.session.status, Status::Stopped { reason, .. } if reason == "step"));
}

#[test]
fn the_adapter_says_which_breakpoints_it_could_set() {
    let mut h = Harness::new(vec![bp("/p/src/main.rs", 4), bp("/p/src/main.rs", 9)]);
    h.respond(
        "initialize",
        json!({ "supportsConfigurationDoneRequest": true }),
    );
    h.event("initialized", json!({}));
    assert!(
        h.session.unverified_breakpoints().is_empty(),
        "nothing is known before the answer"
    );
    h.respond(
        "setBreakpoints",
        json!({ "breakpoints": [
            { "id": 1, "verified": true, "line": 5 },
            { "id": 2, "verified": false, "message": "no code here" }
        ]}),
    );
    let states = h.session.breakpoint_states(Path::new("/p/src/main.rs"));
    assert_eq!(states.len(), 2);
    assert!(states[0].verified);
    assert_eq!(states[0].actual_line, Some(5), "the adapter moved it");
    assert!(!states[1].verified);
    assert_eq!(
        h.session.unverified_breakpoints(),
        [(PathBuf::from("/p/src/main.rs"), 9)]
    );
    let text = h.session.describe(0);
    assert!(text.contains("Breakpoint not set: /p/src/main.rs:9 (no code here)"));
    assert!(text.contains("Breakpoint /p/src/main.rs:4 set on line 5"));

    // A library loads later: the adapter verifies the second one.
    h.event(
        "breakpoint",
        json!({ "reason": "changed",
                "breakpoint": { "id": 2, "verified": true, "line": 9 } }),
    );
    assert!(h.session.unverified_breakpoints().is_empty());

    // The answer to lines since replaced is dropped; the newer one counts.
    h.session.update_breakpoints(&[bp("/p/src/main.rs", 4)]);
    h.session.update_breakpoints(&[bp("/p/src/main.rs", 6)]);
    let first = h.last_seq_of("setBreakpoints") - 1;
    h.tx.send(Incoming::Message(json!({
        "seq": 7000, "type": "response", "request_seq": first,
        "command": "setBreakpoints", "success": true,
        "body": { "breakpoints": [{ "verified": false }] }
    })))
    .unwrap();
    h.session.poll();
    assert!(h.session.unverified_breakpoints().is_empty());
    h.respond(
        "setBreakpoints",
        json!({ "breakpoints": [{ "verified": false }] }),
    );
    assert_eq!(
        h.session.unverified_breakpoints(),
        [(PathBuf::from("/p/src/main.rs"), 6)]
    );
    // An ended session marks none.
    h.session.stop();
    assert!(h.session.unverified_breakpoints().is_empty());
}

/// An adapter that hangs up while starting and keeps printing must not
/// hold the UI thread reading it.
#[test]
fn a_chatty_adapter_that_hangs_up_does_not_hold_the_poll() {
    let mut h = Harness::new(Vec::new());
    let tx = h.tx.clone();
    std::thread::spawn(move || {
        while tx.send(Incoming::Log("still talking".into())).is_ok() {
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    h.tx.send(Incoming::Closed).unwrap();
    let started = Instant::now();
    h.session.poll();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "poll took {:?}",
        started.elapsed()
    );
    assert!(matches!(h.session.status, Status::Failed(_)));
}

#[test]
fn another_thread_continuing_keeps_the_stop() {
    let mut h = Harness::stopped_at_breakpoint();
    h.event(
        "continued",
        json!({ "threadId": 2, "allThreadsContinued": false }),
    );
    assert!(h.session.is_stopped(), "thread 1 is still stopped");
    assert_eq!(h.session.frames.len(), 2);
    // The stopped thread itself continuing resumes.
    h.event(
        "continued",
        json!({ "threadId": 1, "allThreadsContinued": false }),
    );
    assert_eq!(h.session.status, Status::Running);

    // All threads, said or left unsaid, resume whichever thread it names.
    let mut h = Harness::stopped_at_breakpoint();
    h.event("continued", json!({ "threadId": 2 }));
    assert_eq!(h.session.status, Status::Running);
}

#[test]
fn another_frame_shows_its_own_variables() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.select_frame(1);
    let sent = h.sent();
    assert_eq!(sent[0]["command"], "scopes");
    assert_eq!(sent[0]["arguments"]["frameId"], 11);
    // That frame has no source, so there is no line to show.
    assert_eq!(h.session.execution_point(), None);
}

#[test]
fn changed_breakpoints_go_to_the_adapter_file_by_file() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session
        .update_breakpoints(&[bp("/p/src/main.rs", 4), bp("/p/src/lib.rs", 9)]);
    let sent = h.sent();
    assert_eq!(sent.len(), 1, "main.rs did not change");
    assert_eq!(sent[0]["arguments"]["source"]["path"], "/p/src/lib.rs");

    h.session.update_breakpoints(&[bp("/p/src/lib.rs", 9)]);
    let sent = h.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["arguments"]["source"]["path"], "/p/src/main.rs");
    assert_eq!(sent[0]["arguments"]["breakpoints"], json!([]));
}

#[test]
fn output_is_split_into_lines_across_events() {
    let mut h = Harness::stopped_at_breakpoint();
    h.event("output", json!({ "category": "stdout", "output": "hel" }));
    h.event(
        "output",
        json!({ "category": "stdout", "output": "lo\nworld\n" }),
    );
    h.event(
        "output",
        json!({ "category": "telemetry", "output": "x\n" }),
    );
    let lines: Vec<&str> = h
        .session
        .output
        .iter()
        .filter(|l| l.kind == OutputKind::Stdout)
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(lines, ["hello", "world"]);
}

#[test]
fn an_evaluation_goes_to_the_output() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.evaluate("a + 1");
    let sent = h.sent();
    assert_eq!(sent[0]["arguments"]["frameId"], 10);
    h.respond("evaluate", json!({ "result": "42" }));
    let tail: Vec<(OutputKind, &str)> = h
        .session
        .output
        .iter()
        .rev()
        .take(2)
        .map(|l| (l.kind, l.text.as_str()))
        .collect();
    assert_eq!(
        tail,
        [(OutputKind::Result, "42"), (OutputKind::Input, "a + 1")]
    );
}

#[test]
fn the_exit_code_ends_the_session() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.continue_();
    h.event("exited", json!({ "exitCode": 3 }));
    h.event("terminated", json!({}));
    assert_eq!(h.session.status, Status::Exited { code: Some(3) });
    assert!(!h.session.is_active());
    assert!(h.commands().contains(&"disconnect".to_string()));
}

#[test]
fn a_failed_launch_says_why() {
    let mut h = Harness::new(Vec::new());
    h.respond("initialize", json!({}));
    let request_seq = h.last_seq_of("launch");
    h.tx.send(Incoming::Message(json!({
        "seq": 5000, "type": "response", "request_seq": request_seq,
        "command": "launch", "success": false,
        "message": "error: executable doesn't exist"
    })))
    .unwrap();
    h.session.poll();
    assert_eq!(
        h.session.status,
        Status::Failed("error: executable doesn't exist".into())
    );
}

#[test]
fn an_adapter_that_hangs_up_while_starting_says_why() {
    // Delve on Android cannot read /proc/net/tcp, takes termide for another
    // user and hangs up; its reason may come through after the hang-up.
    let mut h = Harness::new(Vec::new());
    h.tx.send(Incoming::Log(
        "cannot check remote address: open /proc/net/tcp: permission denied".into(),
    ))
    .unwrap();
    h.tx.send(Incoming::Closed).unwrap();
    h.tx.send(Incoming::Log(
        "closing connection from different user (127.0.0.1:54426)".into(),
    ))
    .unwrap();
    h.session.poll();
    assert_eq!(
        h.session.status,
        Status::Failed(
            "the debug adapter closed the connection: \
             closing connection from different user (127.0.0.1:54426)"
                .into()
        )
    );
    let console: Vec<&str> = h
        .session
        .output
        .iter()
        .filter(|l| l.kind == OutputKind::Console)
        .map(|l| l.text.as_str())
        .collect();
    assert_eq!(console.len(), 2, "both lines are shown: {console:?}");
}

#[test]
fn an_adapter_that_hangs_up_after_the_launch_ends_the_session() {
    let mut h = Harness::stopped_at_breakpoint();
    h.tx.send(Incoming::Closed).unwrap();
    h.session.poll();
    assert_eq!(h.session.status, Status::Ended);
}

struct Broken;

impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A request that could not be written is never answered; left pending, it
/// kept a stopped session looking busy for good.
#[test]
fn a_request_that_cannot_be_written_is_not_left_pending() {
    let mut h = Harness::stopped_at_breakpoint();
    let before = h.session.pending.len();
    h.session.writer = Some(Box::new(Broken));
    h.session.select_frame(1);
    assert_eq!(h.session.pending.len(), before);
    assert!(!h.session.is_busy());
}

/// A hang-up leaves no request waiting.
#[test]
fn a_hang_up_drops_the_pending_requests() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.select_frame(1);
    assert!(!h.session.pending.is_empty());
    h.tx.send(Incoming::Closed).unwrap();
    h.session.poll();
    assert!(h.session.pending.is_empty());
}

#[test]
fn a_failed_build_names_its_last_line() {
    let mut h = Harness::new(Vec::new());
    h.session.status = Status::Building;
    for line in [
        "   Compiling app",
        "error[E0425]: cannot find value `x`",
        "",
    ] {
        h.tx.send(Incoming::BuildLine(line.into())).unwrap();
    }
    h.tx.send(Incoming::BuildDone(false)).unwrap();
    h.session.poll();
    assert_eq!(
        h.session.status,
        Status::Failed("the build failed: error[E0425]: cannot find value `x`".into())
    );
}

#[test]
fn a_reverse_request_is_declined() {
    let mut h = Harness::new(Vec::new());
    h.sent();
    h.tx.send(Incoming::Message(json!({
        "seq": 7, "type": "request", "command": "runInTerminal", "arguments": {}
    })))
    .unwrap();
    h.session.poll();
    let sent = h.sent();
    assert_eq!(sent[0]["type"], "response");
    assert_eq!(sent[0]["request_seq"], 7);
    assert_eq!(sent[0]["success"], false);
}

#[test]
fn a_child_session_is_refused_with_the_reason_shown() {
    let mut h = Harness::stopped_at_breakpoint();
    h.tx.send(Incoming::Message(json!({
        "seq": 8, "type": "request", "command": "startDebugging",
        "arguments": { "request": "launch", "configuration": { "__pendingTargetId": "t1" } }
    })))
    .unwrap();
    h.session.poll();
    let sent = h.sent();
    assert_eq!(sent[0]["type"], "response");
    assert_eq!(sent[0]["command"], "startDebugging");
    assert_eq!(sent[0]["request_seq"], 8);
    assert_eq!(sent[0]["success"], false);
    assert!(sent[0]["message"]
        .as_str()
        .unwrap()
        .contains("child debug sessions"));
    let last = h.session.output.back().unwrap();
    assert_eq!(last.kind, OutputKind::Error);
    assert!(last.text.contains("child session"), "{}", last.text);
    assert!(h.session.is_stopped(), "the session itself goes on");
}

#[test]
fn delve_says_where_it_listens() {
    assert_eq!(
        listen_address("DAP server listening at: 127.0.0.1:38697"),
        Some("127.0.0.1:38697".into())
    );
    assert_eq!(listen_address("Type 'help' for list of commands."), None);
}

#[test]
fn a_tcp_adapter_is_reached_at_the_address_it_printed() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (tx, rx) = mpsc::channel();
    let spec = LaunchSpec {
        adapter: Adapter::Delve,
        debugger_settings: Default::default(),
        adapter_args: Vec::new(),
        program: ".".into(),
        args: Vec::new(),
        cwd: "/p".into(),
        build: None,
        env: Vec::new(),
        label: "go".into(),
        console: Console::Panel,
        tty: None,
    };
    let mut session = Session::new(spec, Vec::new(), rx, tx.clone());
    tx.send(Incoming::Listening(address)).unwrap();
    session.poll();

    let (stream, _) = listener.accept().unwrap();
    let mut reader = io::BufReader::new(stream.try_clone().unwrap());
    let init = read_message(&mut reader).unwrap().unwrap();
    assert_eq!(init["command"], "initialize");
    assert_eq!(init["arguments"]["adapterID"], "go");

    // Its answer comes back over the same socket.
    let mut writer = stream;
    writer
        .write_all(&crate::dap::transport::encode(&json!({
            "seq": 1, "type": "response", "request_seq": init["seq"],
            "command": "initialize", "success": true, "body": {}
        })))
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !session
        .pending
        .values()
        .any(|p| matches!(p, Pending::Launch))
    {
        assert!(std::time::Instant::now() < deadline, "no launch was sent");
        session.poll();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let launch = read_message(&mut reader).unwrap().unwrap();
    assert_eq!(launch["command"], "launch");
    assert_eq!(launch["arguments"]["mode"], "debug");
    assert_eq!(launch["arguments"]["program"], ".");
}

#[test]
fn the_session_reads_as_text_for_an_agent() {
    let mut h = Harness::stopped_at_breakpoint();
    assert!(!h.session.is_busy(), "stack and locals are in");
    h.event(
        "output",
        json!({ "category": "stdout", "output": "hello\n" }),
    );
    let text = h.session.describe(10);
    assert!(text.contains("stopped: breakpoint"), "{text}");
    assert!(text.contains("At: /p/src/main.rs:4"), "{text}");
    assert!(text.contains("*#0 app::main  /p/src/main.rs:4"), "{text}");
    assert!(text.contains("a: i32 = 41"), "{text}");
    assert!(text.contains("Registers: (not fetched)"), "{text}");
    assert!(text.contains("  hello"), "{text}");

    h.session.step_over();
    assert!(h.session.is_busy());
    h.event("stopped", json!({ "reason": "step", "threadId": 1 }));
    assert!(h.session.is_busy(), "the stack is still to come");
}

#[test]
fn an_evaluation_is_counted_with_its_result() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.evaluate("a");
    h.respond("evaluate", json!({ "result": "41" }));
    assert_eq!(h.session.evaluations, 1);
    assert_eq!(h.session.last_evaluation, Some(Ok("41".into())));
    assert!(h.session.results.is_empty(), "a plain value has no members");
}

#[test]
fn an_evaluated_value_with_members_opens_like_a_variable() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.evaluate("v");
    h.sent();
    h.respond(
        "evaluate",
        json!({ "result": "size=2", "type": "Vec<i32>", "variablesReference": 30 }),
    );
    assert_eq!(h.session.results.len(), 1);
    let result = &h.session.results[0];
    assert_eq!(
        (result.name.as_str(), result.value.as_str()),
        ("v", "size=2")
    );
    assert_eq!(result.type_name.as_deref(), Some("Vec<i32>"));

    // The results come after the two scopes.
    h.session.toggle_variable(&[2]);
    let sent = h.sent();
    assert_eq!(sent[0]["command"], "variables");
    assert_eq!(sent[0]["arguments"]["variablesReference"], 30);
    // Another frame's scopes arrive meanwhile; the members still land on the
    // result.
    h.session.select_frame(1);
    h.respond(
        "scopes",
        json!({ "scopes": [{ "name": "Locals", "variablesReference": 8, "expensive": true }] }),
    );
    let request_seq = sent[0]["seq"].as_i64().unwrap();
    h.tx.send(Incoming::Message(json!({
        "seq": 5000, "type": "response", "request_seq": request_seq,
        "command": "variables", "success": true,
        "body": { "variables": [{ "name": "[0]", "value": "1", "variablesReference": 0 }] }
    })))
    .unwrap();
    h.session.poll();
    let result = &h.session.results[0];
    assert!(result.expanded);
    assert_eq!(result.children.as_ref().unwrap()[0].name, "[0]");
    assert!(
        h.session
            .describe(0)
            .contains("Evaluated:\n  v: Vec<i32> = size=2\n    [0] = 1"),
        "{}",
        h.session.describe(0)
    );

    // Its reference lasts only as long as the stop.
    h.session.step_over();
    assert!(h.session.results.is_empty());
}

#[test]
fn a_value_evaluated_before_a_resume_does_not_open() {
    let mut h = Harness::stopped_at_breakpoint();
    h.session.evaluate("v");
    h.session.continue_();
    h.event("stopped", json!({ "reason": "breakpoint", "threadId": 1 }));
    h.respond(
        "evaluate",
        json!({ "result": "size=2", "variablesReference": 30 }),
    );
    assert!(h.session.results.is_empty());
    assert_eq!(h.session.last_evaluation, Some(Ok("size=2".into())));
}

#[test]
fn a_program_asked_for_in_a_terminal_is_started_by_the_app() {
    let (tx, rx) = mpsc::channel();
    let spec = LaunchSpec {
        adapter: Adapter::Debugpy,
        debugger_settings: Default::default(),
        adapter_args: Vec::new(),
        program: "t.py".into(),
        args: Vec::new(),
        cwd: "/p".into(),
        build: None,
        env: Vec::new(),
        label: "t.py".into(),
        console: Console::Terminal,
        tty: None,
    };
    let mut session = Session::new(spec, Vec::new(), rx, tx.clone());
    let wire = Wire::default();
    session.connect(Box::new(wire.clone()));
    let mut h = Harness {
        session,
        wire,
        read: 0,
        tx,
        adapter_seq: 1000,
    };
    let init = h.sent();
    assert_eq!(init[0]["arguments"]["supportsRunInTerminalRequest"], true);
    h.respond("initialize", json!({}));
    assert_eq!(h.sent()[0]["arguments"]["console"], "integratedTerminal");

    h.tx.send(Incoming::Message(json!({
        "seq": 9, "type": "request", "command": "runInTerminal",
        "arguments": {
            "kind": "integrated", "title": "Python Debug Console", "cwd": "/p",
            "args": ["python", "launcher", "--", "t.py"], "env": { "A": "1", "B": null }
        }
    })))
    .unwrap();
    h.session.poll();
    let request = h
        .session
        .take_terminal_request()
        .expect("asked for a terminal");
    assert_eq!(request.args, ["python", "launcher", "--", "t.py"]);
    assert_eq!(request.env, [("A".to_string(), "1".to_string())]);
    assert_eq!(request.cwd, Some(PathBuf::from("/p")));
    assert!(h.session.take_terminal_request().is_none(), "taken once");

    h.session.answer_terminal(&request, Ok(4242));
    let sent = h.sent();
    assert_eq!(sent[0]["request_seq"], 9);
    assert_eq!(sent[0]["success"], true);
    assert_eq!(sent[0]["body"]["processId"], 4242);
}

fn waiting_spec(build: &str, env: &[(&str, &str)]) -> LaunchSpec {
    LaunchSpec {
        adapter: Adapter::LldbDap,
        debugger_settings: Default::default(),
        adapter_args: Vec::new(),
        program: "target/debug/app".into(),
        args: Vec::new(),
        cwd: std::env::temp_dir(),
        build: Some(build.into()),
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        label: "app".into(),
        console: Console::Panel,
        tty: None,
    }
}

// The directory's environment (direnv's) goes under the launch's own: what
// `commands.toml` and the parameters say wins.
#[cfg(unix)]
#[test]
fn a_waiting_session_begins_with_the_environment_under_its_own() {
    let mut session = Session::waiting(
        waiting_spec(
            "echo \"$TERMIDE_T_A-$TERMIDE_T_B\"; exit 1",
            &[("TERMIDE_T_B", "own")],
        ),
        Vec::new(),
    );
    assert!(session.is_waiting());
    assert!(session.is_busy(), "an agent waits for it as for a build");
    session.begin(vec![
        ("TERMIDE_T_A".into(), "dir".into()),
        ("TERMIDE_T_B".into(), "dir".into()),
    ]);
    assert!(!session.is_waiting());
    for _ in 0..500 {
        session.poll();
        if !session.is_active() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let lines: Vec<&str> = session.output.iter().map(|l| l.text.as_str()).collect();
    assert!(lines.contains(&"dir-own"), "{lines:?}");
    assert!(matches!(session.status, Status::Failed(_)));
}

#[test]
fn a_waiting_session_stopped_never_begins() {
    let mut session = Session::waiting(waiting_spec("exit 0", &[]), Vec::new());
    session.stop();
    assert_eq!(session.status, Status::Ended);
    assert!(!session.is_waiting());
    session.begin(Vec::new());
    assert_eq!(
        session.status,
        Status::Ended,
        "begin after stop does nothing"
    );
    assert!(session.output.iter().all(|l| l.kind != OutputKind::Build));
}

/// Whether a process with `pid` still exists (a zombie counts).
#[cfg(unix)]
fn alive(pid: libc::pid_t) -> bool {
    // SAFETY: signal 0 only checks the pid.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// An adapter left running after the grace is killed with everything it
/// started — the program it debugs runs in its process group.
#[cfg(unix)]
#[test]
fn an_adapter_past_its_grace_is_killed_with_its_group() {
    use std::io::BufRead;
    let mut command = Command::new("sh");
    crate::detach(&mut command)
        .args(["-c", "sleep 30 & echo $!; wait"])
        .stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let program: libc::pid_t = line.trim().parse().unwrap();
    assert!(alive(program));

    let started = Instant::now();
    reap(child, Duration::from_millis(100))
        .expect("a reaper thread")
        .join()
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));

    // The orphaned program is reaped by init; give it a moment.
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(program) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        !alive(program),
        "the debuggee in the adapter's group is gone"
    );
}

/// An adapter that ends on its own within the grace is not waited out.
#[cfg(unix)]
#[test]
fn an_adapter_that_ends_on_its_own_is_reaped_at_once() {
    let mut command = Command::new("sh");
    crate::detach(&mut command).args(["-c", "exit 0"]);
    let child = command.spawn().unwrap();
    let started = Instant::now();
    reap(child, Duration::from_secs(10))
        .expect("a reaper thread")
        .join()
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
}
