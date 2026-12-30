//! Connections, the toolset guard, the queue, and permission grants.

use super::*;
use termide_agent_core::Reconnect;

/// A connection edited in the settings reaches the panel already open on it,
/// without a reopen — and asks for nothing while a run is going on, which
/// keeps the endpoint it started on and takes the settings when it is over.
#[test]
fn an_edited_connection_reaches_the_panels_already_open_on_it() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Moving::new());
    let mut panel = catalog.panel(dir.path());

    // Nothing moved: the panel keeps its endpoint and asks for no redraw. It
    // does read the connection to know that, which builds one it then drops;
    // that happens only on a settings change, which is what this follows.
    assert!(!panel
        .handle_command(PanelCommand::RefreshAiConnection)
        .needs_redraw());
    assert_eq!(panel.provider.name(), "ep0");

    // The run going on keeps its endpoint; the ask waits for it.
    catalog.move_to("https://openrouter.ai/api/v1");
    panel.busy = true;
    assert!(!panel
        .handle_command(PanelCommand::RefreshAiConnection)
        .needs_redraw());
    assert_eq!(panel.provider.name(), "ep0");
    assert!(panel.switch.is_refresh_due(), "kept for the run's end");

    // The run is over: the panel takes an endpoint other than the one it
    // started on, and the settings the connection now names.
    panel.apply(AgentEvent::AgentEnd);
    assert_ne!(panel.provider.name(), "ep0", "a new endpoint");
    assert_eq!(panel.connection, "local");
    assert_eq!(
        panel.connection_settings.base_url,
        "https://openrouter.ai/api/v1"
    );
    assert!(!panel.switch.is_refresh_due());

    // Asked again with nothing changed, it keeps the endpoint it took.
    let taken = panel.provider.name().to_string();
    assert!(!panel
        .handle_command(PanelCommand::RefreshAiConnection)
        .needs_redraw());
    assert_eq!(panel.provider.name(), taken);
}

#[test]
fn a_new_session_records_the_connection_it_starts_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    let first = Session::open(panel.session_path().unwrap()).unwrap();
    assert_eq!(first.current_connection(), Some("local".to_string()));
    // A new session in the panel too.
    panel.switch_session(None);
    let second = Session::open(panel.session_path().unwrap()).unwrap();
    assert_eq!(second.current_connection(), Some("local".to_string()));
}

#[test]
fn the_connection_picker_switches_the_endpoint_and_its_model() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    let events = panel.handle_status_action(CONNECTION_ACTION);
    let Some(PanelEvent::ShowSelect { options, .. }) = events.first() else {
        panic!("a picker, got {events:?}");
    };
    assert!(options[0].starts_with("● local"), "{options:?}");
    assert!(options[1].contains("cloud") && options[1].contains("claude-x"));
    panel.handle_command(PanelCommand::SelectionMade {
        action: CONNECTION_ACTION.to_string(),
        index: 1,
    });
    // The connection's endpoint and model replace the ones in use.
    assert_eq!(panel.connection, "cloud");
    assert_eq!(panel.provider_kind, "anthropic_compatible");
    assert_eq!(panel.model.id, "claude-x");
    assert_eq!(panel.model.context_window, 200_000);
    assert!(!panel.external);
    // The banner names the connection beside its protocol, the chip by name.
    assert_eq!(panel.connection_display(), "cloud · Anthropic Compatible");
    assert_eq!(panel.connection_chip(), "cloud");
    // The log keeps it, so a reopened session reconnects there.
    let session = Session::open(panel.session_path().unwrap()).unwrap();
    assert_eq!(session.current_connection(), Some("cloud".to_string()));
    assert_eq!(
        session.current_model().map(|m| m.id),
        Some("claude-x".to_string())
    );
}

/// A switch the rebuild refuses (a background task still answers into the
/// session) leaves the panel whole on the connection it has: the endpoint,
/// the model and the log, not the new connection's name and model over the
/// old agent, which then reports its own model back into the chip.
#[test]
fn a_refused_connection_switch_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    assert!(panel.switch_connection("cli"));
    let (kind, model) = (panel.provider_kind.clone(), panel.model.id.clone());
    let background = crate::live::register(crate::live::LiveTask {
        panel: Some(panel.panel_id()),
        call: "call-bg",
        from: "default",
        agent: "search",
        task: "find the loader",
        session: None,
        background: true,
        in_panel: false,
    });
    assert!(!panel.switch_connection("local"));
    assert_eq!(panel.connection, "cli");
    assert_eq!(panel.provider_kind, kind);
    assert_eq!(panel.model.id, model);
    assert!(panel.external);
    let session = Session::open(panel.session_path().unwrap()).unwrap();
    assert_eq!(session.current_connection(), Some("cli".to_string()));
    drop(background);
    assert!(panel.switch_connection("local"));
    assert_eq!(panel.connection, "local");
    assert!(!panel.external);
}

#[test]
fn a_connection_switch_keeps_the_typed_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    type_text(&mut panel, "fix the bug");
    assert!(panel.switch_connection("cloud"));
    assert_eq!(panel.input.field_value(0), "fix the bug");
    // As does a switch onto a CLI agent.
    assert!(panel.switch_connection("cli"));
    assert_eq!(panel.input.field_value(0), "fix the bug");
}

#[test]
fn an_unsent_session_saves_its_setup_and_a_used_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    assert!(panel.switch_connection("cloud"));
    assert!(panel.switch_model("claude-y", None));
    let state = |panel: &AgentPanel| match panel.to_state(Path::new("/unused")) {
        Some(termide_core::PanelState::Agent { setup, .. }) => setup,
        other => panic!("agent state expected, got {other:?}"),
    };
    let saved = state(&panel);
    assert_eq!(saved.connection.as_deref(), Some("cloud"));
    assert_eq!(saved.model.as_deref(), Some("claude-y"));
    // The connection's own model is not pinned.
    assert!(panel.switch_model("claude-x", None));
    assert_eq!(state(&panel).model, None);
    // Its log goes as the panel closes, so the layout does not name it.
    assert!(panel.session_path().is_some());
    assert!(matches!(
        panel.to_state(Path::new("/unused")),
        Some(termide_core::PanelState::Agent { session: None, .. })
    ));

    // Once the log holds a conversation, it is what a restore reads.
    let mut used = AgentPanel::new(AgentPanelSetup {
        session_dir: Some(dir.path().to_path_buf()),
        ..setup(vec![reply("done")])
    });
    type_text(&mut used, "task");
    used.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
    settle(&mut used);
    assert!(state(&used).is_empty());
}

#[test]
fn a_cli_agent_connection_is_taken_on_mid_conversation_and_left_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    let meter = panel.reviewer.spent.clone();
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    // The CLI agent takes the conversation over (told a recap of it).
    assert!(panel.switch_connection("cli"));
    assert!(panel.external);
    assert_eq!(panel.provider_kind, "codex");
    // And the built-in loop takes it back.
    assert!(panel.switch_connection("local"));
    assert!(!panel.external);
    // The connection's reviewer came along each time.
    assert_eq!(
        panel.reviewer.model.session_model.as_deref(),
        Some("local-reviewer")
    );
    // What its reviews spend still reaches the panel's totals.
    meter.add(&termide_agent_core::Usage {
        input: 9,
        ..Default::default()
    });
    assert_eq!(panel.reviewer.spent.take().input, 9);
}

/// A paused run is not given up by a switch onto or off a CLI agent, which
/// restarts the session: the pause stands, ticking on, and `/continue`
/// carries the run on with whoever now answers.
#[test]
fn a_paused_run_keeps_its_pause_across_a_cli_agent_switch() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    panel.apply(AgentEvent::AgentStart);
    let start = panel.run_start;
    panel.apply(AgentEvent::Paused);
    panel.apply(AgentEvent::AgentEnd);
    let since = panel.pause_start.expect("the pause ticks");
    let paused_line = |panel: &AgentPanel| {
        // The switch's notice follows the pause, which stands above it.
        matches!(
            panel
                .transcript
                .items()
                .iter()
                .rfind(|item| !matches!(item, Item::Notice { .. })),
            Some(Item::RunEnd {
                paused: true,
                live: true,
                ..
            })
        )
    };

    // Onto the CLI agent: told to carry on at `/continue`.
    assert!(panel.switch_connection("cli"));
    assert!(panel.external);
    assert!(panel.paused);
    assert_eq!(panel.restored, Some(unfinished::Restored::Prompt));
    assert_eq!(panel.pause_start, Some(since));
    assert_eq!(panel.run_start, start);
    assert!(paused_line(&panel));
    assert_eq!(
        panel.run_buttons(),
        vec![RunButton::Continue, RunButton::Stop]
    );

    // Back on the built-in loop: the run resumes there.
    assert!(panel.switch_connection("local"));
    assert!(!panel.external);
    assert!(panel.paused);
    assert_eq!(panel.restored, Some(unfinished::Restored::Resume));
    assert_eq!(panel.pause_start, Some(since));
    assert!(paused_line(&panel));
}

#[test]
fn the_toolset_guard_refuses_what_is_switched_off_in_context() {
    let blocked: Blocked = Arc::new(RwLock::new(
        ["shell".to_string(), "skill:review".to_string()].into(),
    ));
    let mut guard = ToolsetGuard { blocked };
    let ctx = ToolContext::new(PathBuf::from("/tmp"));
    let call = |name: &str, args: serde_json::Value| ToolCall {
        id: "c".into(),
        name: name.into(),
        arguments: args,
        extra_content: None,
    };
    let refused = |d: ToolDecision| matches!(d, ToolDecision::Block { .. });
    assert!(refused(
        guard.before_tool_call(&call("shell", serde_json::json!({})), &ctx)
    ));
    assert!(refused(guard.before_tool_call(
        &call("skill", serde_json::json!({ "name": "review" })),
        &ctx
    )));
    assert!(!refused(guard.before_tool_call(
        &call("skill", serde_json::json!({ "name": "deploy" })),
        &ctx
    )));
    assert!(!refused(
        guard.before_tool_call(&call("read", serde_json::json!({})), &ctx)
    ));
}

#[test]
fn switching_off_before_the_first_request_keeps_it_out_of_the_context() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = AgentPanel::new(AgentPanelSetup {
        session_dir: Some(dir.path().to_path_buf()),
        ..setup(vec![])
    });
    panel.toolset.offer_tools(&["read", "shell"]);
    panel.toolset.offer_skills(&["review"]);
    assert!(panel.is_fresh());
    panel.apply_toolset(&["read".to_string()]);
    let off: BTreeSet<String> = ["shell".to_string(), "skill:review".to_string()].into();
    assert_eq!(*panel.toolset.off(), off);
    // Rebuilt at once without them: out of the context, nothing to refuse.
    assert_eq!(*panel.toolset.built_without(), off);
    assert!(panel.toolset.refused().is_empty());
    // The log keeps the set for a reopened session.
    let path = panel.session_path().unwrap().to_path_buf();
    let session = Session::open(&path).unwrap();
    assert_eq!(
        session.current_toolset(),
        Some(vec!["shell".to_string(), "skill:review".to_string()])
    );
    // Reopened, the session comes back with it, built without it: a new
    // worker has no cache to keep.
    drop(panel);
    let reopened = AgentPanel::new(AgentPanelSetup {
        session: Some(session),
        ..setup(vec![])
    });
    assert_eq!(*reopened.toolset.off(), off);
    assert_eq!(*reopened.toolset.built_without(), off);
    assert!(reopened.toolset.refused().is_empty());
}

#[test]
fn a_new_session_keeps_what_the_last_switched_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = AgentPanel::new(AgentPanelSetup {
        session_dir: Some(dir.path().to_path_buf()),
        ..setup(vec![])
    });
    panel.toolset.offer_tools(&["read", "shell"]);
    panel.apply_toolset(&["read".to_string()]);
    let off: BTreeSet<String> = ["shell".to_string()].into();
    let first = panel.session_path().unwrap().to_path_buf();
    assert!(panel.switch_session(None));
    assert_ne!(panel.session_path().unwrap(), first.as_path());
    assert_eq!(*panel.toolset.off(), off);
    assert_eq!(*panel.toolset.built_without(), off);
    // The new log records it, so a reopen comes back with it.
    let session = Session::open(panel.session_path().unwrap()).unwrap();
    assert_eq!(session.current_toolset(), Some(vec!["shell".to_string()]));
}

/// A delegate carried on before the panel ran anything — a session reopened
/// after a restart — is held to the session as one its call starts: the user's
/// earlier words, what is switched off, the snapshots `/undo` restores.
#[test]
fn a_reopened_session_hands_its_limits_down_before_its_first_run() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("work");
    let mut panel = asked(&dir, &["never touch the config"], &[]);
    panel.toolset.offer_tools(&["read", "shell"]);
    panel.apply_toolset(&["read".to_string()]);
    let path = panel.session_path().unwrap().to_path_buf();
    drop(panel);

    let mut panel = AgentPanel::new(AgentPanelSetup {
        cwd: dir.clone(),
        session_dir: Some(dir.join("sessions")),
        session: Some(Session::open(&path).unwrap()),
        ..setup(vec![])
    });
    panel.toolset.offer_tools(&["read", "shell"]);
    let handed = panel.handed_down();
    let view = handed.session.expect("the session as it stands");
    assert!(
        format!("{:?}", view.intent).contains("never touch the config"),
        "{view:?}"
    );
    assert!(handed.asker.is_some(), "the user can be asked");

    let file = dir.join("kept.txt");
    std::fs::write(&file, "before").unwrap();
    let mut hooks = (handed.inherited.expect("the session's guards").0)();
    assert_eq!(hooks.len(), 2, "the switched-off tools and the snapshots");
    // A tool switched off after the hand-over is refused just the same.
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    panel.apply_toolset(&[]);
    let call = ToolCall {
        id: "t1".into(),
        name: "read".into(),
        arguments: serde_json::json!({ "path": "kept.txt" }),
        extra_content: None,
    };
    let ctx = ToolContext::new(dir);
    assert!(hooks.iter_mut().any(|hook| matches!(
        hook.before_tool_call(&call, &ctx),
        termide_agent_core::ToolDecision::Block { .. }
    )));
}

#[test]
fn switching_off_mid_session_refuses_until_a_compaction_takes_it_out() {
    let mut panel = panel(vec![]);
    panel.toolset.offer_tools(&["read", "shell"]);
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    assert!(!panel.is_fresh());
    panel.apply_toolset(&["read".to_string()]);
    // Still in the context (the prompt cache stays): refused, not gone.
    assert!(panel.toolset.built_without().is_empty());
    assert!(panel.toolset.refused().contains("shell"));
    let items = panel.toolset_items();
    let bash = items.iter().find(|i| i.key == "shell").unwrap();
    assert!(
        bash.enabled && !bash.checked && !bash.note.is_empty(),
        "{bash:?}"
    );
    // A compaction lets the next moment between runs rebuild without it.
    panel.apply(AgentEvent::Compacted {
        summary: "earlier".into(),
        kept: 1,
        tokens_before: 1000,
        tokens_after: 200,
        call: summary_call(),
    });
    assert!(panel.toolset.is_stale());
    panel.tick();
    assert!(panel.toolset.built_without().contains("shell"));
    assert!(panel.toolset.refused().is_empty());
    // Out of the context now, it can be switched back on: it returns where
    // the prompt cache is lost anyway, not at once.
    let items = panel.toolset_items();
    let bash = items.iter().find(|i| i.key == "shell").unwrap();
    assert!(
        bash.enabled && !bash.checked && bash.note.is_empty(),
        "{bash:?}"
    );
    let staged = panel.toolset.staged_refits();
    panel.apply_toolset(&["read".to_string(), "shell".to_string()]);
    assert!(panel.toolset.off().is_empty());
    assert!(
        panel.toolset.built_without().contains("shell"),
        "the cache is kept"
    );
    assert!(panel.toolset.refused().is_empty());
    assert!(
        panel.toolset.staged_refits() > staged,
        "set aside for the agent"
    );
    let items = panel.toolset_items();
    let bash = items.iter().find(|i| i.key == "shell").unwrap();
    assert!(bash.enabled && bash.checked, "{bash:?}");
    assert_eq!(
        bash.note,
        termide_i18n::t().agent_toolset_note_returning(),
        "{bash:?}"
    );
    // The next compaction brings it back.
    panel.apply(AgentEvent::Compacted {
        summary: "later".into(),
        kept: 1,
        tokens_before: 1000,
        tokens_after: 200,
        call: summary_call(),
    });
    panel.tick();
    assert!(panel.toolset.built_without().is_empty());
}

#[test]
fn an_external_agent_keeps_what_left_its_context_out() {
    let mut panel = panel(vec![]);
    panel.external = true;
    panel.toolset.offer_tools(&["read", "shell"]);
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    panel.toolset.switch_off(&["shell"]);
    panel.toolset.context_built();
    let items = panel.toolset_items();
    let bash = items.iter().find(|i| i.key == "shell").unwrap();
    assert!(!bash.enabled, "{bash:?}");
    assert_eq!(
        bash.note,
        termide_i18n::t().agent_toolset_note_new_session()
    );
    panel.apply_toolset(&["read".to_string(), "shell".to_string()]);
    assert!(
        panel.toolset.off().contains("shell"),
        "a locked item keeps its state"
    );
}

#[test]
fn what_is_switched_off_leaves_the_context_with_the_compaction_of_a_run() {
    let mut panel = panel(vec![]);
    panel.toolset.offer_tools(&["read", "shell"]);
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    // Switched off: refused at once, and set aside for where the cache is
    // lost anyway, which may come in the middle of a run.
    panel.apply_toolset(&["read".to_string()]);
    assert!(panel.toolset.built_without().is_empty());
    assert_eq!(panel.toolset.staged_refits(), 1);
    let first = panel.toolset.last_refit();
    // Switched off further before the agent took it: it is set aside anew.
    panel.toolset.offer_skills(&["review"]);
    panel.apply_toolset(&["read".to_string()]);
    let second = panel.toolset.last_refit();
    assert!(second > first);
    // An id the panel never handed over changes nothing.
    panel.apply(AgentEvent::Refitted { id: second + 1 });
    assert!(panel.toolset.built_without().is_empty());
    // The agent took the first one as it compacted, before the second
    // replaced it: what that one left out is out of the context, the rest
    // is still refused and waits for the next one.
    panel.apply(AgentEvent::Compacted {
        summary: "earlier".into(),
        kept: 1,
        tokens_before: 1000,
        tokens_after: 200,
        call: summary_call(),
    });
    panel.apply(AgentEvent::Refitted { id: first });
    assert_eq!(*panel.toolset.built_without(), ["shell".to_string()].into());
    assert!(panel.toolset.is_stale(), "the rest waits for the run's end");
    assert!(panel.toolset.refused().contains("skill:review"));
    // Then the second: everything switched off is out, nothing waits.
    panel.apply(AgentEvent::Refitted { id: second });
    assert_eq!(panel.toolset.built_without(), panel.toolset.off());
    assert!(!panel.toolset.is_stale());
    assert!(panel.toolset.refused().is_empty());
    assert!(panel.toolset.staged_refits() == 0);
}

#[test]
fn up_takes_the_queue_back_into_the_input() {
    let mut panel = panel(vec![]);
    panel.apply(AgentEvent::AgentStart);
    for text in ["fix the test", "and the docs"] {
        type_text(&mut panel, text);
        panel.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
    }
    assert_eq!(panel.runtime.queue_lens(), (2, 0));
    type_text(&mut panel, "also");
    // Up at the top of the input takes both back, ahead of what is typed.
    for _ in 0..2 {
        panel.handle_key(chord(KeyCode::Up, KeyModifiers::NONE));
    }
    assert_eq!(panel.input_text(), "fix the test\n\nand the docs\n\nalso");
    assert_eq!(panel.runtime.queue_lens(), (0, 0));
    assert!(panel.queued_texts.is_empty());
    assert!(
        panel.state_lines(60).is_empty(),
        "the strip no longer lists them"
    );
}

#[test]
fn a_pasted_picture_path_attaches_the_picture_and_survives_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("dot.png");
    std::fs::write(&shot, DOT_PNG).unwrap();
    let mut panel = panel(vec![]);
    panel.apply(AgentEvent::AgentStart);
    type_text(&mut panel, "what is ");
    panel.paste(&shot.display().to_string());
    let placeholder = termide_i18n::t()
        .agent_paste_placeholder_fmt(1, &termide_i18n::t().agent_paste_image_fmt(1, 1));
    assert_eq!(panel.input_text(), format!("what is {placeholder}"));
    assert_eq!(panel.held_pictures(&panel.input_text()).len(), 1);

    panel.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(panel.runtime.queue_lens(), (1, 0));
    assert!(panel.input_text().is_empty());

    // Taken back into the input, the picture is held under its placeholder.
    panel.handle_key(chord(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(panel.input_text(), format!("what is {placeholder}"));
    let held = panel.held_pictures(&panel.input_text());
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].0, "image/png");
    // Deleting the placeholder drops the picture.
    assert!(panel.held_pictures("what is").is_empty());
}

#[test]
fn a_call_that_fails_before_its_first_token_shows_no_cost() {
    let mut panel = AgentPanel::new(setup(vec![]));
    panel.apply(AgentEvent::AgentStart);
    panel.apply(AgentEvent::MessageStart {
        prompt_tokens: None,
    });
    let failed = AssistantMessage::failed("p", "m", StopReason::Error, "connection refused");
    panel.apply(AgentEvent::MessageEnd(Message::Assistant(failed)));
    let answer = panel
        .transcript
        .items()
        .iter()
        .find(|item| matches!(item, Item::Assistant { .. }))
        .expect("the failure shows on an answer block");
    assert!(matches!(
        answer,
        Item::Assistant {
            cost: None,
            error: Some(_),
            ..
        }
    ));
}

#[test]
fn a_permission_wait_is_timed_apart_from_the_call() {
    let mut panel = panel(vec![]);
    let call = termide_agent_core::ToolCall {
        id: "c".into(),
        name: "shell".into(),
        arguments: serde_json::json!({ "command": "cat notes.txt" }),
        extra_content: None,
    };
    panel.apply(AgentEvent::AgentStart);
    panel.apply(AgentEvent::ToolExecutionStart { call: call.clone() });
    // The call started 7s ago and its question has been up for 5s.
    panel
        .tool_starts
        .insert("c".into(), Instant::now() - Duration::from_secs(7));
    let (reply, _rx) = std::sync::mpsc::channel();
    panel.pending = Some(Pending::Permission {
        envelope: Box::new(PermissionEnvelope {
            id: 1,
            request: termide_agent_core::PermissionRequest {
                tool: "shell".into(),
                subject: "cat notes.txt".into(),
                call: call.clone(),
                suggested_pattern: "cat *".into(),
                can_persist: true,
                can_allow_session: true,
                scopes: Vec::new(),
                preferred_scope: 0,
                parts: vec![termide_agent_core::AskedPart {
                    text: "cat notes.txt".into(),
                    pattern: Some("cat *".into()),
                    scopes: Vec::new(),
                }],
            },
            reply,
            withdrawn: termide_agent_core::CancelToken::default(),
            delegate: None,
            task: None,
        }),
        form: ChoiceForm::new("", vec![]),
        answers: Vec::new(),
        scoping: None,
    });
    panel.permission_wait = Some((Instant::now() - Duration::from_secs(5), 0));
    panel.tick();
    // While the question is up, the call's wait ticks as a pause.
    let rows = strip_text(panel.transcript.lines(60));
    assert!(rows.iter().any(|r| r.contains("‖ 5s")), "{rows:?}");
    assert!(matches!(
        panel.transcript.items().last(),
        Some(Item::Tool { waiting: true, .. })
    ));
    // Answered: the wait rests, and the call's duration leaves it out.
    assert!(panel.answer_permission(PermissionAnswer::AllowOnce));
    panel.apply(AgentEvent::ToolExecutionEnd {
        result: ToolResultMessage::text(&call, "notes"),
    });
    let Some(Item::Tool {
        waited_ms: Some(waited),
        waiting: false,
        duration_ms: Some(duration),
        ..
    }) = panel.transcript.items().last().cloned()
    else {
        panic!("the call keeps its wait and duration");
    };
    assert!((5000..6000).contains(&waited), "{waited}");
    assert!((1500..2500).contains(&duration), "{duration}");
    // Folded, the finished call hides both; unfolded, they show together.
    let rows = strip_text(panel.transcript.lines(60));
    assert!(rows.iter().all(|r| !r.contains('‖')), "{rows:?}");
    let last = panel.transcript.items().len() - 1;
    assert!(panel.transcript.toggle_expanded(last));
    let rows = strip_text(panel.transcript.lines(60));
    assert!(rows.iter().any(|r| r.contains("‖ 5s 🕒 2s")), "{rows:?}");
}

#[test]
fn a_grant_reaches_the_panel_rules_so_it_survives_a_rebuild() {
    let pending_from = |panel: &mut AgentPanel, delegate: Option<&str>| {
        let (reply, _rx) = std::sync::mpsc::channel();
        panel.pending = Some(Pending::Permission {
            envelope: Box::new(PermissionEnvelope {
                id: 1,
                request: termide_agent_core::PermissionRequest {
                    tool: "shell".into(),
                    subject: "cat notes.txt".into(),
                    call: termide_agent_core::ToolCall {
                        id: "c".into(),
                        name: "shell".into(),
                        arguments: serde_json::json!({ "command": "cat notes.txt" }),
                        extra_content: None,
                    },
                    suggested_pattern: "cat *".into(),
                    can_persist: true,
                    can_allow_session: true,
                    scopes: Vec::new(),
                    preferred_scope: 0,
                    parts: vec![termide_agent_core::AskedPart {
                        text: "cat notes.txt".into(),
                        pattern: Some("cat *".into()),
                        scopes: Vec::new(),
                    }],
                },
                reply,
                withdrawn: termide_agent_core::CancelToken::default(),
                delegate: delegate.map(str::to_string),
                task: None,
            }),
            form: ChoiceForm::new("", vec![]),
            answers: Vec::new(),
            scoping: None,
        });
    };
    let pending = |panel: &mut AgentPanel| pending_from(panel, None);

    // "Allow for the session" lands in the session rules, which
    // `effective_rules` — what every rebuilt agent starts from — carries
    // apart from the persistent rules; "deny for the session" too.
    let mut session = panel(vec![]);
    pending(&mut session);
    assert!(session.answer_permission(PermissionAnswer::AllowSession));
    assert_eq!(
        session.effective_rules().evaluate_session("shell", "cat x"),
        Some(Decision::Allow)
    );
    assert_eq!(session.effective_rules().evaluate("shell", "cat x"), None);
    pending(&mut session);
    assert!(session.answer_permission(PermissionAnswer::DenySession));
    assert_eq!(
        session.effective_rules().evaluate_session("shell", "cat x"),
        Some(Decision::Deny)
    );

    // "Allow always" lands in the persistent rules.
    let mut always = panel(vec![]);
    pending(&mut always);
    assert!(always.answer_permission(PermissionAnswer::AllowAlways));
    assert_eq!(
        always.rules.evaluate("shell", "cat x"),
        Some(Decision::Allow)
    );

    // What a delegate is granted stays with its task: the panel's own
    // rules are left as they were.
    let mut delegated = panel(vec![]);
    pending_from(&mut delegated, Some("search"));
    assert!(delegated.answer_permission(PermissionAnswer::AllowSession));
    assert_eq!(
        delegated
            .effective_rules()
            .evaluate_session("shell", "cat x"),
        None
    );
}

/// A runtime in a run until told otherwise, which keeps the connections it
/// is moved to and counts the stops asked of it.
#[derive(Clone, Default)]
struct Reconnecting {
    moved: Arc<Mutex<Vec<Reconnect>>>,
    idle: Arc<std::sync::atomic::AtomicBool>,
    stops: Arc<std::sync::atomic::AtomicUsize>,
    pauses: Arc<std::sync::atomic::AtomicUsize>,
    resumes: Arc<std::sync::atomic::AtomicUsize>,
    /// Messages that wait for the run.
    queue: Arc<Mutex<Vec<UserMessage>>>,
    /// An external agent's: it stops at a step only for a switch.
    cli: bool,
}

impl Reconnecting {
    fn end_run(&self) {
        self.idle.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Backend for Reconnecting {
    termide_agent_core::null_backend!(except prompt, steer, queue_lens, abort, is_busy, update, compact);
    fn prompt(&self, _message: UserMessage) -> Result<(), PromptError> {
        Err(PromptError::Busy)
    }
    fn take_queued(&self) -> Vec<UserMessage> {
        std::mem::take(&mut *self.queue.lock().unwrap())
    }
    fn steer(&self, message: UserMessage) {
        self.queue.lock().unwrap().push(message);
    }
    fn queue_lens(&self) -> (usize, usize) {
        (self.queue.lock().unwrap().len(), 0)
    }
    fn abort(&self) {
        self.stops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    fn is_busy(&self) -> bool {
        !self.idle.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn capabilities(&self) -> termide_agent_core::Capabilities {
        termide_agent_core::Capabilities {
            can_pause: !self.cli,
            stops_at_step: true,
            ..Default::default()
        }
    }
    fn pause(&self) {
        self.pauses
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    fn resume(&self) -> Result<(), PromptError> {
        self.resumes
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.idle.store(false, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
    fn set_model(&self, _model: ModelSpec) -> Result<(), PromptError> {
        Ok(())
    }
    fn reconnect(&self, reconnect: Reconnect) -> Result<(), PromptError> {
        self.moved.lock().unwrap().push(reconnect);
        Ok(())
    }
    fn update(&self, _update: Box<dyn FnOnce(&mut Agent) + Send>) -> Result<(), PromptError> {
        Err(PromptError::Busy)
    }
    fn compact(&self, _focus: Option<String>) -> Result<(), PromptError> {
        Err(PromptError::Busy)
    }
}

/// A connection picked in the middle of a run is not refused: the loop moves
/// to it at its next step, the chips saying so until then.
#[test]
fn a_connection_picked_during_a_run_takes_over_from_the_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    let runtime = Reconnecting::default();
    let moved = Arc::clone(&runtime.moved);
    panel.runtime = Box::new(runtime);
    panel.apply(AgentEvent::AgentStart);

    assert!(panel.switch_connection("cloud"));
    assert_eq!(panel.connection, "cloud");
    assert_eq!(chip(&panel, CONNECTION_ACTION), "→ cloud");
    assert_eq!(chip(&panel, MODEL_ACTION), "→ claude-x");
    let said = notices(&panel);
    assert!(
        said.iter()
            .any(|n| n == "connection: cloud — from the next step"),
        "{said:?}"
    );
    {
        let moved = moved.lock().unwrap();
        let reconnect = moved.last().expect("the loop is moved, not restarted");
        assert_eq!(reconnect.model.id, "claude-x");
        assert_eq!(reconnect.model.context_window, 200_000);
        assert_eq!(
            reconnect.reviewer.session_model.as_deref(),
            Some("cloud-reviewer")
        );
    }
    // The log keeps it for a reopen.
    let session = Session::open(panel.session_path().unwrap()).unwrap();
    assert_eq!(session.current_connection(), Some("cloud".to_string()));

    // A CLI agent's connection waits for the step's end, where the run stops
    // for it; a pick back drops it.
    assert!(!panel.switch_connection("cli"));
    assert_eq!(panel.connection, "cloud");
    assert!(!panel.external);
    assert!(panel.switch_connection("cloud"));

    // The step that takes it up ends the wait.
    panel.apply(AgentEvent::Reconnected { id: 1 });
    let model = panel.model.clone();
    panel.apply(AgentEvent::ModelAdopted { model });
    assert_eq!(chip(&panel, CONNECTION_ACTION), "cloud");
    assert_eq!(chip(&panel, MODEL_ACTION), "claude-x");

    // A pick the loop has not taken yet stays marked through the report of
    // an earlier one, and the run's end leaves nothing waiting.
    assert!(panel.switch_connection("local"));
    assert_eq!(chip(&panel, CONNECTION_ACTION), "→ local");
    panel.apply(AgentEvent::Reconnected { id: 1 });
    assert_eq!(chip(&panel, CONNECTION_ACTION), "→ local");
    panel.apply(AgentEvent::AgentEnd);
    assert_eq!(chip(&panel, CONNECTION_ACTION), "local");
    assert_eq!(moved.lock().unwrap().len(), 2);
}

/// Tasks handed over in the background no longer hold a switch between
/// built-in connections back: the loop moves where it stands.
#[test]
fn background_tasks_do_not_hold_back_a_switch_between_built_in_connections() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    let background = crate::live::register(crate::live::LiveTask {
        panel: Some(panel.panel_id()),
        call: "call-bg-2",
        from: "default",
        agent: "search",
        task: "find the loader",
        session: None,
        background: true,
        in_panel: false,
    });
    assert!(panel.switch_connection("cloud"));
    assert_eq!(panel.connection, "cloud");
    assert_eq!(chip(&panel, CONNECTION_ACTION), "cloud");
    assert_eq!(panel.provider_kind, "anthropic_compatible");
    assert_eq!(panel.model.id, "claude-x");
    // Onto a CLI agent the session restarts, which the task still holds back.
    assert!(!panel.switch_connection("cli"));
    drop(background);
}

/// A pause holding a task handed over in the background is left whole by a
/// switch onto a CLI agent, which the task holds back: the run stays paused
/// and the task stays held.
#[test]
fn a_held_background_task_keeps_the_pause_from_a_cli_agent_switch() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    let background = crate::live::register(crate::live::LiveTask {
        panel: Some(panel.panel_id()),
        call: "call-bg-held",
        from: "default",
        agent: "search",
        task: "find the loader",
        session: None,
        background: true,
        in_panel: false,
    });
    panel.apply(AgentEvent::AgentStart);
    crate::live::pause_all(panel.panel_id());
    panel.apply(AgentEvent::Paused);
    panel.apply(AgentEvent::AgentEnd);
    assert!(!panel.switch_connection("cli"));
    assert_eq!(panel.connection, "local");
    assert!(panel.paused);
    assert!(panel.pause_start.is_some());
    assert!(crate::live::is_paused(panel.panel_id(), "call-bg-held"));
    drop(background);
}

/// A run in flight on the built-in loop, and a session in the panel.
fn running_panel(dir: &std::path::Path) -> (AgentPanel, Reconnecting) {
    let mut panel = connected_panel(dir);
    panel.transcript.push(Item::User {
        text: "go".into(),
        at: String::new(),
        command: None,
        images: Vec::new(),
    });
    let runtime = Reconnecting::default();
    panel.runtime = Box::new(runtime.clone());
    panel.apply(AgentEvent::AgentStart);
    (panel, runtime)
}

/// Taken at the next step, the switch pauses the run at its step boundary,
/// without stopping the step under way, restarts the session there and
/// carries the run on on the new connection.
#[test]
fn a_cli_agent_picked_during_a_run_takes_over_at_its_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, runtime) = running_panel(dir.path());
    assert!(!panel.switch_connection("cli"));
    assert!(
        !panel.pending_events.iter().any(|event| matches!(
            event,
            PanelEvent::ShowSelect { .. } | PanelEvent::ShowChoice { .. }
        )),
        "nothing is asked"
    );
    assert_eq!(runtime.stops.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(runtime.pauses.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(chip(&panel, CONNECTION_ACTION), "→ cli");
    let said = notices(&panel);
    assert!(
        said.iter()
            .any(|n| n == "connection: cli — from the next step"),
        "{said:?}"
    );
    // The step under way goes on.
    panel.tick();
    assert_eq!(panel.connection, "local");

    // Its boundary is the pause, which the switch is made on and ends.
    panel.apply(AgentEvent::Paused);
    runtime.end_run();
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert_eq!(panel.connection, "cli");
    assert!(panel.external);
    assert!(!panel.paused, "the run carries on on the new connection");
    assert_eq!(panel.restored, None);
}

/// A connection picked during a CLI agent's run takes over at its next step
/// as well, and a message typed for that run goes on with it.
#[test]
fn a_connection_picked_during_a_cli_agents_run_takes_over_at_its_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = connected_panel(dir.path());
    assert!(panel.switch_connection("cli"));
    assert!(panel.external);
    let runtime = Reconnecting {
        cli: true,
        ..Reconnecting::default()
    };
    panel.runtime = Box::new(runtime.clone());
    panel.apply(AgentEvent::AgentStart);
    assert!(!panel.request_pause(), "a pause of the user's own is not");

    assert!(!panel.switch_connection("local"));
    assert_eq!(runtime.pauses.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(runtime.stops.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert_eq!(chip(&panel, CONNECTION_ACTION), "→ local");
    let said = notices(&panel);
    assert!(
        said.iter()
            .any(|n| n == "connection: local — from the next step"),
        "{said:?}"
    );
    runtime
        .queue
        .lock()
        .unwrap()
        .push(UserMessage::text("and the tests"));

    panel.apply(AgentEvent::Paused);
    runtime.end_run();
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert_eq!(panel.connection, "local");
    assert!(!panel.external);
    assert!(!panel.paused, "the run carries on on the new connection");
    // The new loop takes the message that waited for the old one.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !panel
        .transcript
        .items()
        .iter()
        .any(|item| matches!(item, Item::User { text, .. } if text == "and the tests"))
    {
        assert!(Instant::now() < deadline, "{:?}", panel.transcript.items());
        std::thread::sleep(Duration::from_millis(5));
        panel.tick();
    }
}

/// The task a run waits on is part of the step a switch waits for: it is not
/// held as by a pause, or the step would never end.
#[test]
fn a_step_switch_does_not_hold_the_task_the_run_waits_on() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, _runtime) = running_panel(dir.path());
    let waited = crate::live::register(crate::live::LiveTask {
        panel: Some(panel.panel_id()),
        call: "call-fg-step",
        from: "default",
        agent: "search",
        task: "find the loader",
        session: None,
        background: false,
        in_panel: false,
    });
    assert!(!panel.switch_connection("cli"));
    assert!(panel.pause_requested);
    assert!(!crate::live::is_paused(panel.panel_id(), "call-fg-step"));
    drop(waited);
}

/// A task handed over in the background, for as long as it is held.
fn background_task(panel: &AgentPanel, call: &str) -> crate::live::Registration {
    crate::live::register(crate::live::LiveTask {
        panel: Some(panel.panel_id()),
        call,
        from: "default",
        agent: "search",
        task: "find the loader",
        session: None,
        background: true,
        in_panel: false,
    })
}

/// A run stopped at its step boundary for a switch onto a CLI agent, which a
/// task in the background holds back.
fn held_switch(
    dir: &std::path::Path,
    call: &str,
) -> (AgentPanel, Reconnecting, crate::live::Registration) {
    let (mut panel, runtime) = running_panel(dir);
    let background = background_task(&panel, call);
    assert!(!panel.switch_connection("cli"));
    panel.apply(AgentEvent::Paused);
    runtime.end_run();
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    panel.tick();
    (panel, runtime, background)
}

/// A task in the background holds the switch at the step boundary: the run
/// waits at its pause, the pick is kept, and the switch is made once the task
/// is over. A message that comes meanwhile goes on with the run.
#[test]
fn a_step_switch_waits_at_the_pause_for_background_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, runtime, background) = held_switch(dir.path(), "call-bg-step");
    assert_eq!(panel.connection, "local");
    assert_eq!(chip(&panel, CONNECTION_ACTION), "→ cli");
    assert!(panel.paused);
    assert_eq!(runtime.resumes.load(std::sync::atomic::Ordering::SeqCst), 0);
    let told = notices(&panel)
        .iter()
        .filter(|n| n.contains("delegated tasks still running"))
        .count();
    assert_eq!(told, 1, "said once");

    // The stand-in refuses a request: a message sent as one would not queue.
    panel.send_message(UserMessage::text("and the tests"));
    assert!(panel.paused);
    assert_eq!(panel.queued_texts.len(), 1);

    drop(background);
    panel.tick();
    assert_eq!(panel.connection, "cli");
    assert!(panel.external);
    assert!(!panel.paused, "the run carries on on the new connection");
}

/// `/continue` before the task is over lets the run go on where it is; the
/// switch then waits for the run's end.
#[test]
fn a_run_continued_before_its_switch_takes_it_at_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, runtime, background) = held_switch(dir.path(), "call-bg-continue");
    panel.resume();
    assert_eq!(runtime.resumes.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(!panel.paused);
    drop(background);
    panel.tick();
    assert_eq!(panel.connection, "local");
    runtime.end_run();
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert_eq!(panel.connection, "cli");
}

/// A pick back while the switch waits for a task lets the run go on.
#[test]
fn a_pick_back_at_the_pause_carries_the_run_on() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, runtime, background) = held_switch(dir.path(), "call-bg-back");
    assert!(panel.switch_connection("local"));
    assert_eq!(chip(&panel, CONNECTION_ACTION), "local");
    assert!(!panel.paused);
    assert_eq!(runtime.resumes.load(std::sync::atomic::Ordering::SeqCst), 1);
    drop(background);
}

/// A pause the user asked for before stays theirs: the switch is made on
/// it, and the run waits for their `/continue`.
#[test]
fn a_step_switch_keeps_a_pause_the_user_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, runtime) = running_panel(dir.path());
    assert!(panel.request_pause());
    assert!(!panel.switch_connection("cli"));
    assert_eq!(runtime.pauses.load(std::sync::atomic::Ordering::SeqCst), 1);
    panel.apply(AgentEvent::Paused);
    runtime.end_run();
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert_eq!(panel.connection, "cli");
    assert!(panel.paused);
    assert_eq!(panel.restored, Some(unfinished::Restored::Prompt));
    assert!(panel.pause_start.is_some());
}

/// A pause the user asks for once a switch waits for the step's end is
/// theirs as well: the switch does not carry the run on.
#[test]
fn a_pause_asked_for_after_a_step_switch_keeps_the_run_paused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, runtime) = running_panel(dir.path());
    assert!(!panel.switch_connection("cli"));
    assert!(panel.request_pause());
    panel.apply(AgentEvent::Paused);
    runtime.end_run();
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert_eq!(panel.connection, "cli");
    assert!(panel.paused, "it waits for the user's /continue");
}

/// Paused by the user while a background task holds the switch, the task is
/// held with the run, and `/continue` lets both go on: the switch then comes
/// at the run's end.
#[test]
fn a_pause_asked_for_while_a_switch_waits_for_a_task_holds_both() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, runtime, background) = held_switch(dir.path(), "call-bg-pause");
    assert!(panel.request_pause());
    assert!(crate::live::is_paused(panel.panel_id(), "call-bg-pause"));
    panel.tick();
    assert!(panel.paused);
    assert_eq!(panel.connection, "local");

    panel.resume();
    assert!(!panel.paused);
    assert!(!crate::live::is_paused(panel.panel_id(), "call-bg-pause"));
    drop(background);
    runtime.end_run();
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert_eq!(panel.connection, "cli");
}

/// A task that ends all the same during the user's pause lets the switch be
/// made, and its answer waits for `/continue` with the run.
#[test]
fn an_answer_during_a_users_pause_does_not_carry_the_run_on() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, _runtime, background) = held_switch(dir.path(), "call-bg-answer");
    assert!(panel.request_pause());
    drop(background);
    let answer = UserMessage::text("The background task is over").with_origin(
        termide_agent_core::MessageOrigin {
            session: String::new(),
            agent: "search".into(),
            kind: termide_agent_core::OriginKind::Reply,
            panel: None,
            hops: 1,
        },
    );
    panel.deliver(answer).unwrap();
    assert!(panel.paused, "the answer starts no turn");
    assert_eq!(panel.held_reports.len(), 1);
    panel.tick();
    assert_eq!(panel.connection, "cli");
    assert!(panel.paused);
    assert_eq!(panel.held_reports.len(), 1, "kept through the restart");

    panel.resume();
    assert!(!panel.paused);
    assert!(panel.held_reports.is_empty(), "gone on with the run");
}

/// A pick back to the connection in use drops a switch waiting for the next
/// step, and the pause asked for it: the run goes on.
#[test]
fn a_pick_back_drops_a_switch_waiting_for_the_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let (mut panel, _runtime) = running_panel(dir.path());
    panel.switch_connection("cli");
    assert!(panel.pause_requested);
    assert!(panel.switch_connection("local"));
    assert!(!panel.pause_requested);
    assert_eq!(chip(&panel, CONNECTION_ACTION), "local");
}
