//! The agent's process: its terminal, its end, a handshake that fails.

use super::*;

/// Only meaningful when the test itself runs with a controlling
/// terminal; without one both answers are `NO_TTY`.
#[cfg(unix)]
#[test]
fn an_agent_cannot_open_termides_terminal() {
    let config = AcpConfig {
        command: "sh".into(),
        args: vec![
            "-c".into(),
            "if (exec 3</dev/tty) 2>/dev/null; then echo TTY; else echo NO_TTY; fi".into(),
        ],
        env: Default::default(),
        timeout_secs: 5,
        flavor: AcpFlavor::default(),
        context_limit: None,
    };
    let out = agent_command(&config, Path::new("/"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "NO_TTY");
}

/// Closing the runtime ends the agent's whole group without waiting for
/// it: what the agent started goes too.
#[cfg(unix)]
#[test]
fn closing_an_agent_ends_what_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("survived");
    let config = AcpConfig {
        command: "sh".into(),
        args: vec![
            "-c".into(),
            format!(
                "(sleep 3; touch '{}') </dev/null >/dev/null 2>&1 & trap '' TERM; sleep 30",
                marker.display()
            ),
        ],
        env: Default::default(),
        timeout_secs: 5,
        flavor: AcpFlavor::default(),
        context_limit: None,
    };
    let (setup, _permissions) = default_setup(dir.path().to_path_buf());
    let runtime = AcpRuntime::start("bg", &config, setup).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    let started = std::time::Instant::now();
    drop(runtime);
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "drop waited"
    );
    std::thread::sleep(Duration::from_secs(4));
    assert!(!marker.exists(), "the agent's background job outlived it");
}

#[test]
fn a_failed_handshake_is_reported_on_the_first_prompt() {
    let (_keep, to_agent_tx) = pipe().unwrap();
    let (from_agent_rx, from_agent_tx) = pipe().unwrap();
    drop(from_agent_tx);
    let (setup, _permissions) = default_setup(PathBuf::from("/tmp"));
    let runtime = AcpRuntime::from_streams(
        "dead",
        from_agent_rx,
        to_agent_tx,
        setup,
        1,
        AcpFlavor::Generic,
    );
    // The handshake fails as soon as the agent's closed stdout is read.
    // Racing that, the first prompt is either accepted (and the failure
    // arrives as an error event) or already refused because the runtime
    // has stopped; both report the dead handshake on the first prompt.
    if runtime.prompt(UserMessage::text("hello")).is_ok() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut events = Vec::new();
        while !events.iter().any(|e| matches!(e, AgentEvent::AgentEnd)) {
            events.extend(runtime.drain());
            assert!(Instant::now() < deadline, "{events:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(events.iter().any(|e| matches!(e, AgentEvent::MessageEnd(Message::Assistant(a)) if a.stop_reason == StopReason::Error && a.error_message.is_some())));
    }
    assert_eq!(
        runtime.prompt(UserMessage::text("again")),
        Err(PromptError::Stopped)
    );
}
