//! External agents and the goal check against them.

use super::*;

/// An external agent still starting — a reopen, then `/continue` on the
/// goal at once — is asked again shortly; the goal stays, with no warning.
#[test]
fn a_goal_check_refused_as_busy_is_asked_again_soon() {
    let panel = goal_check_refused(PromptError::Busy);
    let task = panel.goal_task.as_ref().expect("the goal is kept");
    assert!(!task.judging);
    assert!(task.judge_at.is_some_and(|at| at > Instant::now()));
    assert_eq!(task.judge_failures, 0);
}

/// A gone agent fails the check like a failed call: retried after a wait,
/// the goal kept rather than dropped.
#[test]
fn a_goal_check_on_a_stopped_agent_keeps_the_goal() {
    let panel = goal_check_refused(PromptError::Stopped);
    let task = panel.goal_task.as_ref().expect("the goal is kept");
    assert!(!task.judging);
    assert_eq!(task.judge_failures, 1);
    assert!(task.judge_at.is_some());
}

#[test]
fn an_external_agent_replaces_the_loop_and_hides_its_knobs() {
    let dir = tempfile::tempdir().unwrap();
    let mut panel = AgentPanel::new(AgentPanelSetup {
        session_dir: Some(dir.path().to_path_buf()),
        ..setup(vec![reply("native")])
    });
    type_text(&mut panel, "hello");
    panel.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
    settle(&mut panel);

    assert!(panel.switch_agent("outside"));
    assert_eq!(chip(&panel, AGENT_ACTION), "outside");
    let texts: Vec<String> = panel
        .status_segments()
        .into_iter()
        .map(|s| s.text)
        .collect();
    assert!(!texts.iter().any(|t| t.starts_with("Mode")), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("Model")), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("acp")), "{texts:?}");
    // The earlier conversation is shown, and handed to the agent, which has
    // no session of its own to resume yet.
    let items = panel.transcript().items();
    assert!(matches!(&items[0], Item::User { text, .. } if text == "hello"));
    assert_eq!(
        EXTERNAL_START.with(|start| start.borrow_mut().take()),
        Some((None, vec!["user:hello".into(), "assistant:native".into()]))
    );

    // Model and mode are not ours any more.
    let events = panel.handle_status_action(MODE_ACTION);
    assert!(!events
        .iter()
        .any(|e| matches!(e, PanelEvent::ShowSelect { .. })));
    panel.handle_key(chord(KeyCode::BackTab, KeyModifiers::SHIFT));
    assert_eq!(panel.mode.get(), Mode::Configured);

    type_text(&mut panel, "go");
    panel.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
    settle(&mut panel);
    assert!(panel
        .transcript()
        .items()
        .iter()
        .any(|i| matches!(i, Item::Assistant { text, .. } if text == "from outside")));
    // It reports no tokens and times no prefill: no made-up indicators.
    assert!(panel.transcript().items().iter().all(
        |i| !matches!(i, Item::Assistant { text, cost: Some(_), .. } if text == "from outside")
    ));
    // The log records the switch, the session the agent opened and its
    // answer.
    let session = Session::open(panel.session_path().unwrap()).unwrap();
    assert_eq!(session.current_agent().as_deref(), Some("outside"));
    assert_eq!(session.context_messages().len(), 4);
    assert_eq!(
        session.external_session().map(|r| r.session_id),
        Some("ext-1".into())
    );
    // Reopened, the conversation goes on in the agent's own session.
    let session = panel.session.take();
    panel.switch_session(session);
    assert_eq!(
        EXTERNAL_START
            .with(|start| start.borrow_mut().take())
            .and_then(|(resume, _)| resume),
        Some("outside:ext-1".into())
    );

    // Back to the built-in loop.
    assert!(panel.switch_agent("default"));
    assert!(!panel.external);
    assert_eq!(chip(&panel, MODE_ACTION), "configured");
}

#[test]
fn an_external_agent_on_termides_tools_lists_gets_and_refuses_them() {
    let served = Arc::new(Mutex::new(Vec::new()));
    let external = |on_ours: bool| {
        let (tx, rx) = mpsc::channel();
        let served = Arc::clone(&served);
        let mut panel = AgentPanel::new(AgentPanelSetup {
            backend: Some(Arc::new(move |setup: BackendSetup| {
                let backend = if on_ours {
                    External::on_termides_tools(setup, Arc::clone(&served))
                } else {
                    External::new(setup)
                };
                Ok(Box::new(backend) as Box<dyn Backend>)
            })),
            late_tools: Some(rx),
            ..setup(vec![])
        });
        panel.toolset.offer_tools(&["read", "shell"]);
        // An MCP server of termide's connects after the agent started.
        tx.send(LateTools::Ready {
            source: "db".into(),
            tools: vec![Arc::new(Late("db__query")) as Arc<dyn termide_agent_core::Tool>],
        })
        .unwrap();
        panel.tick();
        panel
    };

    // On its own tools there is nothing of termide's to show or serve.
    let mut own = external(false);
    assert!(own.external);
    assert!(own.handle_status_action(TOOLSET_ACTION).is_empty());
    assert!(!own
        .status_segments()
        .iter()
        .any(|s| s.action == Some(TOOLSET_ACTION)));
    assert!(served.lock().unwrap().is_empty());

    // On termide's tools it is served the MCP server's tools as they come,
    // and the list and the chip are there, with them.
    let mut panel = external(true);
    assert!(panel.external && panel.is_fresh());
    assert!(
        served.lock().unwrap().iter().any(|n| n == "db__query"),
        "{served:?}"
    );
    assert!(!panel.toolset.has_handover());
    assert_eq!(chip(&panel, TOOLSET_ACTION), "3/3");
    let events = panel.handle_status_action(TOOLSET_ACTION);
    let Some(PanelEvent::ShowChecklist { items, .. }) = events.first() else {
        panic!("the toolset list opens: {events:?}");
    };
    let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys, ["read", "shell", "db__query"]);

    // After the first request a tool switched off is refused rather than
    // taken out, as with the built-in loop.
    type_text(&mut panel, "go");
    panel.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
    settle(&mut panel);
    panel.apply_toolset(&["read".to_string(), "db__query".to_string()]);
    assert!(panel.toolset.off().contains("shell"));
    assert!(panel.toolset.built_without().is_empty());
    assert!(panel.toolset.refused().contains("shell"));
    assert_eq!(chip(&panel, TOOLSET_ACTION), "2/3");
    let items = panel.toolset_items();
    let bash = items.iter().find(|i| i.key == "shell").unwrap();
    assert!(
        bash.enabled && !bash.checked && !bash.note.is_empty(),
        "{bash:?}"
    );
}

#[test]
fn the_tools_chip_counts_only_what_the_list_offers() {
    // A resumed session switched off the tools of an MCP server that has not
    // connected (yet): they are not in the list, so not in the count either.
    let mut panel = AgentPanel::new(setup(vec![]));
    panel.toolset.offer_tools(&["read", "shell"]);
    panel.toolset.switch_off(&["gone__a", "gone__b", "gone__c"]);
    assert_eq!(chip(&panel, TOOLSET_ACTION), "2/2");
    panel.toolset.switch_off(&["shell"]);
    assert_eq!(chip(&panel, TOOLSET_ACTION), "1/2");
}

#[test]
fn an_external_agent_on_its_own_tools_gets_and_lists_the_mcp_servers_alone() {
    let served = Arc::new(Mutex::new(Vec::new()));
    let (tx, rx) = mpsc::channel();
    let for_backend = Arc::clone(&served);
    let mut panel = AgentPanel::new(AgentPanelSetup {
        backend: Some(Arc::new(move |setup: BackendSetup| {
            Ok(
                Box::new(External::taking_mcp_tools(setup, Arc::clone(&for_backend)))
                    as Box<dyn Backend>,
            )
        })),
        late_tools: Some(rx),
        ..setup(vec![])
    });
    panel.toolset.offer_tools(&["read", "shell"]);
    // No MCP tools yet: nothing of termide's to show.
    assert!(!panel
        .status_segments()
        .iter()
        .any(|s| s.action == Some(TOOLSET_ACTION)));

    tx.send(LateTools::Ready {
        source: "db".into(),
        tools: vec![
            Arc::new(Late("db__query")) as Arc<dyn termide_agent_core::Tool>,
            Arc::new(Late("db__drop")) as Arc<dyn termide_agent_core::Tool>,
        ],
    })
    .unwrap();
    panel.tick();
    // Served the MCP server's tools, none of termide's own beside its own.
    assert_eq!(*served.lock().unwrap(), ["db__query", "db__drop"]);
    assert_eq!(chip(&panel, TOOLSET_ACTION), "2/2");
    let events = panel.handle_status_action(TOOLSET_ACTION);
    let Some(PanelEvent::ShowChecklist { items, .. }) = events.first() else {
        panic!("the toolset list opens: {events:?}");
    };
    let keys: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(keys, ["db__query", "db__drop"]);

    // Switched off after the first request, one is refused.
    type_text(&mut panel, "go");
    panel.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
    settle(&mut panel);
    panel.apply_toolset(&["db__query".to_string()]);
    assert!(panel.toolset.refused().contains("db__drop"));
    assert_eq!(chip(&panel, TOOLSET_ACTION), "1/2");
}

/// The names `served` holds, sorted.
fn served_names(served: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    let mut names = served.lock().unwrap().clone();
    names.sort();
    names
}

/// Before the first request an external agent's toolset works as the
/// built-in loop's: what is switched off leaves its context and what is
/// switched on comes back, the agent started again on the new set.
#[test]
fn switching_off_before_the_first_request_starts_an_external_agent_again_without_it() {
    let served = Arc::new(Mutex::new(Vec::new()));
    let mut panel = external_with_server(External::on_termides_tools, &served, None);
    assert!(panel.external && panel.is_fresh());
    assert_eq!(
        served_names(&served),
        ["db__drop", "db__query", "read", "shell"]
    );

    panel.apply_toolset(&["read".to_string(), "db__query".to_string()]);
    panel.tick();
    assert!(panel.external);
    assert_eq!(served_names(&served), ["db__query", "read"]);
    let off: BTreeSet<String> = ["db__drop".to_string(), "shell".to_string()].into();
    assert_eq!(*panel.toolset.off(), off);
    assert_eq!(*panel.toolset.built_without(), off);
    assert!(panel.toolset.refused().is_empty());
    assert_eq!(chip(&panel, TOOLSET_ACTION), "2/4");
    assert!(panel.toolset_items().iter().all(|item| item.enabled));

    // Ticked on again, they come back.
    let all: Vec<String> = ["read", "shell", "db__query", "db__drop"]
        .map(String::from)
        .into();
    panel.apply_toolset(&all);
    panel.tick();
    assert_eq!(
        served_names(&served),
        ["db__drop", "db__query", "read", "shell"]
    );
    assert!(panel.toolset.off().is_empty() && panel.toolset.built_without().is_empty());
    assert_eq!(chip(&panel, TOOLSET_ACTION), "4/4");
}

/// A new session keeps what the last one switched off, out of the agent's
/// context, and before its first request it can be switched on again: the
/// agent opens a session of its own anew rather than resuming the empty one.
#[test]
fn an_external_agent_s_new_session_can_switch_on_what_the_last_switched_off() {
    let dir = tempfile::tempdir().unwrap();
    let served = Arc::new(Mutex::new(Vec::new()));
    let mut panel = external_with_server(
        External::taking_mcp_tools,
        &served,
        Some(dir.path().to_path_buf()),
    );
    assert_eq!(served_names(&served), ["db__drop", "db__query"]);
    type_text(&mut panel, "go");
    panel.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
    settle(&mut panel);
    panel.apply_toolset(&["db__query".to_string()]);
    assert!(panel.toolset.refused().contains("db__drop"));

    assert!(panel.switch_session(None));
    panel.tick();
    assert_eq!(served_names(&served), ["db__query"]);
    assert!(panel.toolset.built_without().contains("db__drop"));
    let items = panel.toolset_items();
    let drop = items.iter().find(|i| i.key == "db__drop").unwrap();
    assert!(drop.enabled && !drop.checked, "{drop:?}");

    panel.apply_toolset(&["db__query".to_string(), "db__drop".to_string()]);
    panel.tick();
    assert!(panel.external);
    assert_eq!(served_names(&served), ["db__drop", "db__query"]);
    assert!(panel.toolset.off().is_empty() && panel.toolset.built_without().is_empty());
    assert!(panel.toolset.refused().is_empty());
    assert_eq!(
        EXTERNAL_START
            .with(|start| start.borrow_mut().take())
            .and_then(|(resume, _)| resume),
        None
    );
}

#[test]
fn an_agent_that_lists_its_tools_once_is_told_when_the_mcp_servers_answered() {
    use termide_agent_core::{McpServerState, McpSignIn, McpStatus};
    let state = |status| McpServerState {
        name: "db".into(),
        status,
        sign_in: McpSignIn::None,
        launch: String::new(),
        fingerprint: String::new(),
    };
    let statuses = Arc::new(Mutex::new(vec![state(McpStatus::Connecting)]));
    let served = Arc::new(Mutex::new(Vec::new()));
    let settled: Arc<Mutex<Option<Vec<String>>>> = Arc::default();
    let (tx, rx) = mpsc::channel();
    let (for_backend, settled_for_backend) = (Arc::clone(&served), Arc::clone(&settled));
    let mut panel = AgentPanel::new(AgentPanelSetup {
        backend: Some(Arc::new(move |setup: BackendSetup| {
            let mut backend = External::taking_mcp_tools(setup, Arc::clone(&for_backend));
            backend.settled = Arc::clone(&settled_for_backend);
            Ok(Box::new(backend) as Box<dyn Backend>)
        })),
        catalog: Arc::new(Statuses(Arc::clone(&statuses))),
        late_tools: Some(rx),
        ..setup(vec![])
    });
    // Still connecting: not yet.
    panel.tick();
    assert!(settled.lock().unwrap().is_none());
    // Reported connected, its tools not here yet: not yet either.
    *statuses.lock().unwrap() = vec![state(McpStatus::Ready { tools: 1 })];
    panel.tick();
    assert!(settled.lock().unwrap().is_none());
    // Its tools came: handed over first, then told.
    tx.send(LateTools::Ready {
        source: "db".into(),
        tools: vec![Arc::new(Late("db__query")) as Arc<dyn termide_agent_core::Tool>],
    })
    .unwrap();
    panel.tick();
    assert_eq!(
        settled.lock().unwrap().as_deref(),
        Some(&["db__query".to_string()][..])
    );
}

#[test]
fn an_external_agent_that_follows_the_mode_gets_termides_prompt_tools_and_mode() {
    let seen: Arc<Mutex<Option<ModeBackend>>> = Arc::new(Mutex::new(None));
    let modes = Arc::new(Mutex::new(Vec::new()));
    let (for_factory, modes_for_factory) = (Arc::clone(&seen), Arc::clone(&modes));
    let mut panel = AgentPanel::new(AgentPanelSetup {
        backend: Some(Arc::new(move |setup: BackendSetup| {
            let backend = |modes| ModeBackend {
                modes,
                setup_mode: setup.mode.get(),
                prompt: setup.system_prompt.clone(),
                tools: setup
                    .host_tools
                    .as_ref()
                    .map(|host| host.tools.names().iter().map(|n| n.to_string()).collect())
                    .unwrap_or_default(),
            };
            *for_factory.lock().unwrap() = Some(backend(Arc::new(Mutex::new(Vec::new()))));
            Ok(Box::new(backend(Arc::clone(&modes_for_factory))) as Box<dyn Backend>)
        })),
        ..setup(vec![])
    });
    assert!(panel.external);
    {
        let seen = seen.lock().unwrap();
        let handed = seen.as_ref().unwrap();
        assert_eq!(handed.setup_mode, Mode::Configured);
        assert_eq!(handed.prompt, panel.system_prompt);
        assert_eq!(
            handed.tools,
            panel
                .tools
                .names()
                .iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
        );
    }
    // The context's fill and size come from the agent's report.
    panel.tick();
    assert_eq!(
        (panel.meter.context(), panel.model.context_window),
        (975, 1_000_000)
    );
    // Its own loop cannot pause between steps: a run shows stop alone.
    panel.busy = true;
    assert_eq!(panel.run_buttons(), vec![RunButton::Stop]);
    assert!(!panel.request_pause());
    panel.busy = false;
    // The Mode chip is there, and a switch reaches the agent.
    assert_eq!(chip(&panel, MODE_ACTION), "configured");
    panel.handle_key(chord(KeyCode::BackTab, KeyModifiers::SHIFT));
    assert_eq!(*modes.lock().unwrap(), vec![Mode::Auto]);
}

#[test]
fn token_totals_keep_the_cache_apart_from_what_is_billed_in_full() {
    let mut billed = panel(vec![]);
    billed.apply(AgentEvent::AgentStart);
    billed.apply(AgentEvent::MessageEnd(Message::Assistant(
        AssistantMessage {
            usage: Usage {
                input: 4,
                output: 63,
                cache_read: 919,
                cache_write: 1009,
                ..Default::default()
            },
            ..reply("ok")
        },
    )));
    // Written to the cache is billed in full; read from it is apart.
    assert_eq!(billed.token_totals(), "↑1k ↻919 ↓63");
    let texts: Vec<String> = billed
        .status_segments()
        .into_iter()
        .map(|s| s.text)
        .collect();
    assert!(texts.iter().any(|t| t.contains("↻919")), "{texts:?}");
    // No cache, no cache figure.
    let mut plain = panel(vec![]);
    plain.meter.count(&termide_agent_core::Usage {
        input: 12,
        output: 3,
        ..Default::default()
    });
    assert_eq!(plain.token_totals(), "↑12 ↓3");
}

#[test]
fn an_external_agent_lists_and_switches_models() {
    let dir = tempfile::tempdir().unwrap();
    let picked = Arc::new(Mutex::new(None));
    let for_factory = Arc::clone(&picked);
    let mut panel = AgentPanel::new(AgentPanelSetup {
        session_dir: Some(dir.path().to_path_buf()),
        backend: Some(Arc::new(move |_setup: BackendSetup| {
            Ok(Box::new(ModelBackend {
                picked: Arc::clone(&for_factory),
                starting: Arc::default(),
            }) as Box<dyn Backend>)
        })),
        ..setup(vec![])
    });
    assert!(panel.external);
    // A tick adopts the advertised current model for the banner and chip.
    panel.tick();
    assert_eq!(panel.model.id, "m-fast");
    let texts: Vec<String> = panel
        .status_segments()
        .into_iter()
        .map(|s| s.text)
        .collect();
    // The chip shows the name the agent gives the model, not its id.
    assert!(texts.iter().any(|t| t == "Fast"), "{texts:?}");

    // The Model chip opens the agent's model list.
    let events = panel.handle_status_action(MODEL_ACTION);
    let Some(PanelEvent::ShowSelect { options, .. }) = events.first() else {
        panic!("expected a model picker, got {events:?}");
    };
    assert_eq!(options.len(), 2);
    assert!(options.iter().any(|o| o.contains("Slow")), "{options:?}");

    // Picking the second switches it over ACP and updates the chip.
    panel.handle_command(PanelCommand::SelectionMade {
        action: MODEL_ACTION.to_string(),
        index: 1,
    });
    assert_eq!(*picked.lock().unwrap(), Some("m-slow".to_string()));
    assert_eq!(panel.model.id, "m-slow");
}

#[test]
fn an_external_agent_spins_in_place_of_its_model_while_starting() {
    let starting = Arc::new(AtomicBool::new(true));
    let for_factory = Arc::clone(&starting);
    let mut panel = AgentPanel::new(AgentPanelSetup {
        backend: Some(Arc::new(move |_setup: BackendSetup| {
            Ok(Box::new(ModelBackend {
                picked: Arc::default(),
                starting: Arc::clone(&for_factory),
            }) as Box<dyn Backend>)
        })),
        ..setup(vec![])
    });
    assert!(panel.external);
    // Starting: the chip is there, holding a spinner, and opens nothing.
    let spinner = termide_config::constants::SPINNER_FRAMES;
    let display = panel.model_display();
    assert!(spinner.contains(&display.as_str()), "{display}");
    let label = termide_i18n::t().agent_chip_model();
    assert!(panel.status_segments().iter().any(|s| s.text == label));
    assert!(panel.handle_status_action(MODEL_ACTION).is_empty());
    // Started: the model's name.
    starting.store(false, Ordering::SeqCst);
    panel.tick();
    assert_eq!(panel.model_display(), "Fast");
}

#[test]
fn an_external_agents_model_picker_lists_names_alone() {
    let mut panel = AgentPanel::new(AgentPanelSetup {
        backend: Some(Arc::new(|_setup: BackendSetup| {
            Ok(Box::new(ModelBackend {
                picked: Arc::default(),
                starting: Arc::default(),
            }) as Box<dyn Backend>)
        })),
        ..setup(vec![])
    });
    panel.tick();
    let events = panel.handle_status_action(MODEL_ACTION);
    let Some(PanelEvent::ShowSelect { options, .. }) = events.first() else {
        panic!("no picker: {events:?}");
    };
    assert_eq!(options, &["● Fast", "  Slow"]);
    assert_eq!(chip(&panel, MODEL_ACTION), "Fast");
}

#[test]
fn an_external_agents_settings_change_during_a_run_and_outlive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let busy = Arc::new(AtomicBool::new(true));
    let (for_factory, busy_for_factory) = (Arc::clone(&asked), Arc::clone(&busy));
    let mut panel = AgentPanel::new(AgentPanelSetup {
        session_dir: Some(dir.path().to_path_buf()),
        backend: Some(Arc::new(move |_setup: BackendSetup| {
            Ok(Box::new(OptionsBackend::new(&for_factory, &busy_for_factory)) as Box<dyn Backend>)
        })),
        ..setup(vec![])
    });
    panel.tick();
    // The effort is on the Reasoning chip, the fast mode on Options.
    assert_eq!(chip(&panel, REASONING_ACTION), "Low");
    assert_eq!(chip(&panel, OPTIONS_ACTION), "Off");
    // A run is in flight: the effort changes all the same.
    assert!(panel.runtime.is_busy());
    let events = panel.handle_status_action(REASONING_ACTION);
    let Some(PanelEvent::ShowSelect { options, .. }) = events.first() else {
        panic!("expected the efforts, got {events:?}");
    };
    assert_eq!(options.len(), 2);
    panel.handle_command(PanelCommand::SelectionMade {
        action: REASONING_ACTION.to_string(),
        index: 1,
    });
    assert_eq!(chip(&panel, REASONING_ACTION), "High");
    // The one other setting opens its values at once.
    panel.handle_status_action(OPTIONS_ACTION);
    panel.handle_command(PanelCommand::SelectionMade {
        action: OPTION_VALUE_ACTION.to_string(),
        index: 1,
    });
    panel.handle_status_action(MODEL_ACTION);
    panel.handle_command(PanelCommand::SelectionMade {
        action: MODEL_ACTION.to_string(),
        index: 1,
    });
    let picked = vec![
        ("effort".to_string(), "high".to_string()),
        ("fast".to_string(), "on".to_string()),
        (MODEL_OPTION.to_string(), "m-slow".to_string()),
    ];
    assert_eq!(*asked.lock().unwrap(), picked);
    assert_eq!(panel.session.as_ref().unwrap().agent_options(), picked);

    // Reopened, the agent starts on its defaults and is asked for the same.
    asked.lock().unwrap().clear();
    busy.store(false, Ordering::SeqCst);
    let path = panel.session.as_ref().unwrap().path().to_path_buf();
    panel.session = None;
    assert!(panel.switch_session(Some(Session::open(&path).unwrap())));
    panel.tick();
    let mut again = asked.lock().unwrap().clone();
    again.sort();
    let mut expected = picked;
    expected.sort();
    assert_eq!(again, expected);
    assert_eq!(chip(&panel, REASONING_ACTION), "High");
    assert_eq!(panel.model.id, "m-slow");
}

/// A pick an agent settles off the UI thread changes the panel only once it
/// is settled: the tick then shows it, records it in the session and says
/// so, and asks for a redraw.
#[test]
fn an_external_agents_settings_picked_off_the_ui_thread_show_once_settled() {
    let dir = tempfile::tempdir().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let busy = Arc::new(AtomicBool::new(false));
    let released = Arc::new(AtomicBool::new(false));
    let (for_factory, busy_for_factory, released_for_factory) =
        (Arc::clone(&asked), Arc::clone(&busy), Arc::clone(&released));
    let mut panel = AgentPanel::new(AgentPanelSetup {
        session_dir: Some(dir.path().to_path_buf()),
        backend: Some(Arc::new(move |_setup: BackendSetup| {
            let mut backend = OptionsBackend::new(&for_factory, &busy_for_factory);
            backend.deferred = Some(Arc::clone(&released_for_factory));
            Ok(Box::new(backend) as Box<dyn Backend>)
        })),
        ..setup(vec![])
    });
    panel.tick();
    let notices = |panel: &AgentPanel| {
        panel
            .transcript
            .items()
            .iter()
            .filter(|item| matches!(item, Item::Notice { .. }))
            .count()
    };
    let before = notices(&panel);
    panel.handle_status_action(REASONING_ACTION);
    panel.handle_command(PanelCommand::SelectionMade {
        action: REASONING_ACTION.to_string(),
        index: 1,
    });
    panel.handle_status_action(MODEL_ACTION);
    panel.handle_command(PanelCommand::SelectionMade {
        action: MODEL_ACTION.to_string(),
        index: 1,
    });
    // Held: nothing changed, nothing recorded, and a tick has nothing new.
    assert!(asked.lock().unwrap().is_empty());
    assert!(panel.tick().is_empty(), "no redraw for nothing new");
    assert_eq!(chip(&panel, REASONING_ACTION), "Low");
    assert_eq!(panel.model.id, "m-fast");
    assert!(panel.session.as_ref().unwrap().agent_options().is_empty());
    assert_eq!(notices(&panel), before);

    // Settled: shown, recorded in the order picked, and told.
    released.store(true, Ordering::SeqCst);
    assert!(panel
        .tick()
        .iter()
        .any(|e| matches!(e, PanelEvent::NeedsRedraw)));
    assert_eq!(chip(&panel, REASONING_ACTION), "High");
    assert_eq!(panel.model.id, "m-slow");
    let picked = vec![
        ("effort".to_string(), "high".to_string()),
        (MODEL_OPTION.to_string(), "m-slow".to_string()),
    ];
    assert_eq!(*asked.lock().unwrap(), picked);
    assert_eq!(panel.session.as_ref().unwrap().agent_options(), picked);
    assert!(notices(&panel) > before);
}

#[test]
fn an_external_agents_own_commands_are_offered_and_sent_as_typed() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let busy = Arc::new(AtomicBool::new(false));
    let (for_factory, busy_for_factory) = (Arc::clone(&asked), Arc::clone(&busy));
    let mut panel = AgentPanel::new(AgentPanelSetup {
        backend: Some(Arc::new(move |_setup: BackendSetup| {
            Ok(Box::new(OptionsBackend::new(&for_factory, &busy_for_factory)) as Box<dyn Backend>)
        })),
        ..setup(vec![])
    });
    type_text(&mut panel, "/dep");
    let offered: Vec<String> = panel
        .completion
        .as_ref()
        .map(|list| list.items().iter().map(|i| i.value.clone()).collect())
        .unwrap_or_default();
    assert_eq!(offered, ["deploy"]);
    panel.clear_input();
    // The agent's `/compact` stands for termide's, and both go as typed (a
    // template of the same name would win, as over a skill).
    for typed in ["/deploy staging", "/compact the tests"] {
        type_text(&mut panel, typed);
        panel.submit();
        panel.tick();
    }
    let prompts: Vec<String> = asked
        .lock()
        .unwrap()
        .iter()
        .filter(|(kind, _)| kind == "prompt")
        .map(|(_, text)| text.clone())
        .collect();
    assert_eq!(prompts, ["/deploy staging", "/compact the tests"]);
}

#[test]
fn a_cli_provider_pre_selects_its_configured_model_on_start() {
    let dir = tempfile::tempdir().unwrap();
    let picked = Arc::new(Mutex::new(None));
    let for_factory = Arc::clone(&picked);
    let mut base = setup(vec![]);
    // A CLI provider with a configured model to pre-select.
    base.provider_kind = "claude_code".into();
    base.model = ModelSpec {
        id: "m-slow".into(),
        ..base.model
    };
    let mut panel = AgentPanel::new(AgentPanelSetup {
        session_dir: Some(dir.path().to_path_buf()),
        backend: Some(Arc::new(move |_setup: BackendSetup| {
            Ok(Box::new(ModelBackend {
                picked: Arc::clone(&for_factory),
                starting: Arc::default(),
            }) as Box<dyn Backend>)
        })),
        ..base
    });
    assert!(panel.external);
    // The agent starts on "m-fast"; a tick applies the configured "m-slow".
    panel.tick();
    assert_eq!(*picked.lock().unwrap(), Some("m-slow".to_string()));
    assert_eq!(panel.model.id, "m-slow");
}

/// An external fork's copy: starting until `starting` clears, told the
/// conversation anew when `recap`, offering `/compact` once `commands`;
/// what it is sent goes to `asked`.
struct ForkCopy {
    asked: Arc<Mutex<Vec<String>>>,
    starting: Arc<AtomicBool>,
    recap: bool,
    commands: Arc<AtomicBool>,
}

impl Backend for ForkCopy {
    termide_agent_core::null_backend!(except prompt, steer);
    fn prompt(&self, message: UserMessage) -> Result<(), PromptError> {
        self.asked.lock().unwrap().push(message.plain_text());
        Ok(())
    }
    fn steer(&self, message: UserMessage) {
        self.asked.lock().unwrap().push(message.plain_text());
    }
    fn is_starting(&self) -> bool {
        self.starting.load(Ordering::SeqCst)
    }
    fn awaits_recap(&self) -> bool {
        self.recap
    }
    fn agent_commands(&self) -> Vec<termide_agent_core::AgentCommand> {
        if !self.commands.load(Ordering::SeqCst) {
            return Vec::new();
        }
        vec![termide_agent_core::AgentCommand {
            name: "compact".into(),
            description: "compact it".into(),
            hint: String::new(),
        }]
    }
}

struct ForkCopyHandles {
    asked: Arc<Mutex<Vec<String>>>,
    starting: Arc<AtomicBool>,
    commands: Arc<AtomicBool>,
    /// The session the agent was asked to branch off, if any.
    branched_off: Arc<Mutex<Option<String>>>,
}

/// A panel opened on a fork's copy of an external agent's session.
fn fork_copy(recap: bool) -> (AgentPanel, ForkCopyHandles) {
    let handles = ForkCopyHandles {
        asked: Arc::new(Mutex::new(Vec::new())),
        starting: Arc::new(AtomicBool::new(true)),
        commands: Arc::new(AtomicBool::new(false)),
        branched_off: Arc::new(Mutex::new(None)),
    };
    let (asked, starting, commands, branched_off) = (
        Arc::clone(&handles.asked),
        Arc::clone(&handles.starting),
        Arc::clone(&handles.commands),
        Arc::clone(&handles.branched_off),
    );
    let panel = AgentPanel::new(AgentPanelSetup {
        backend: Some(Arc::new(move |setup: BackendSetup| {
            *branched_off.lock().unwrap() = setup.fork.map(|fork| fork.session.session_id);
            Ok(Box::new(ForkCopy {
                asked: Arc::clone(&asked),
                starting: Arc::clone(&starting),
                recap,
                commands: Arc::clone(&commands),
            }) as Box<dyn Backend>)
        })),
        fork_from: Some(termide_agent_core::ForkSource {
            session: termide_agent_core::ExternalSessionRef {
                agent: "outside".into(),
                session_id: "source".into(),
            },
            opened: None,
        }),
        ..setup(vec![])
    });
    (panel, handles)
}

#[test]
fn a_branched_fork_is_compacted_on_its_focus_by_the_agent_before_its_request() {
    let (mut panel, copy) = fork_copy(false);
    assert_eq!(copy.branched_off.lock().unwrap().as_deref(), Some("source"));
    panel.start_fork(Some("the log format".into()), Some(fork_request("migrate")));
    // Nothing goes while the agent starts, nor before it lists its commands.
    panel.tick();
    copy.starting.store(false, Ordering::SeqCst);
    panel.tick();
    assert!(copy.asked.lock().unwrap().is_empty());
    copy.commands.store(true, Ordering::SeqCst);
    panel.tick();
    assert_eq!(*copy.asked.lock().unwrap(), ["/compact the log format"]);
    // The request waits for the compaction's run to end.
    assert!(panel.fork.holds_first());
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert_eq!(
        *copy.asked.lock().unwrap(),
        ["/compact the log format", "migrate"]
    );
}

#[test]
fn a_fork_told_the_conversation_anew_stays_whole() {
    let (mut panel, copy) = fork_copy(true);
    copy.commands.store(true, Ordering::SeqCst);
    panel.start_fork(Some("the log format".into()), Some(fork_request("migrate")));
    panel.tick();
    assert!(copy.asked.lock().unwrap().is_empty());
    // Its first request would carry the recap ahead of a `/compact`, which
    // the agent would no longer take for a command: the request goes alone,
    // with no notice.
    copy.starting.store(false, Ordering::SeqCst);
    panel.tick();
    assert_eq!(*copy.asked.lock().unwrap(), ["migrate"]);
    assert!(!panel
        .transcript()
        .items()
        .iter()
        .any(|item| matches!(item, Item::Notice { .. })));
}

/// On a connection that drives a CLI agent (Claude Code, Codex, Gemini CLI)
/// another agent picked in the panel runs on that CLI agent too, as one the
/// panel opens with does: the connection's backend wins over the
/// definition's, and a definition with none leaves it in place.
#[test]
fn an_agent_picked_on_a_cli_connection_stays_on_its_cli_agent() {
    let served = Arc::new(Mutex::new(Vec::new()));
    let mut panel = external_with_server(External::on_termides_tools, &served, None);
    assert!(panel.external);
    assert!(panel.switch_agent("review"));
    panel.tick();
    assert!(panel.external, "the connection's CLI agent runs it");
    assert_eq!(chip(&panel, AGENT_ACTION), "review");
}

/// An external agent is restarted on any agent switch, which a run in
/// flight cannot take over: the list opens, and a pick waits for the run's
/// end, the agent having no step boundary to take it at.
#[test]
fn a_busy_external_agent_opens_the_agent_list_and_waits_for_the_run() {
    let mut panel = panel(vec![]);
    assert!(panel.switch_agent("outside"));
    panel.apply(AgentEvent::AgentStart);
    let events = panel.handle_status_action(AGENT_ACTION);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, PanelEvent::ShowSelect { .. })),
        "{events:?}"
    );
    // Leaving it restarts the session, which the run cannot take over.
    assert!(!panel.switch_agent("default"));
    assert!(panel.external);
    assert!(raised(&mut panel, CONNECTION_WHEN_ACTION).is_none());
    assert_eq!(chip(&panel, AGENT_ACTION), "→ default");
}

/// An external agent picked while the built-in loop runs restarts the
/// session: the card asks whether it takes over at the run's next step or
/// waits for the run's end, marked on the chip meanwhile.
#[test]
fn an_external_agent_picked_during_a_run_asks_when_and_waits_for_the_end() {
    let mut panel = panel(vec![]);
    panel.apply(AgentEvent::AgentStart);
    assert!(!panel.switch_agent("outside"));
    assert!(!panel.external);
    let (title, rows) = raised(&mut panel, CONNECTION_WHEN_ACTION).expect("asked when");
    assert_eq!(title, "Switch to outside");
    assert_eq!(rows.len(), 2);
    panel.handle_command(PanelCommand::SelectionMade {
        action: CONNECTION_WHEN_ACTION.to_string(),
        index: 1,
    });
    assert!(!panel.external, "the run goes on as it was");
    assert_eq!(chip(&panel, AGENT_ACTION), "→ outside");
    let said = notices(&panel);
    assert_eq!(
        said.last().map(String::as_str),
        Some("agent: outside — after the current task")
    );
    // A pick back to the agent in use drops the wait.
    assert!(panel.switch_agent("default"));
    assert_eq!(chip(&panel, AGENT_ACTION), "default");
    assert!(!panel.switch_agent("outside"));
    panel.handle_command(PanelCommand::SelectionMade {
        action: CONNECTION_WHEN_ACTION.to_string(),
        index: 1,
    });
    // The run's end makes the switch.
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert!(panel.external);
    assert_eq!(chip(&panel, AGENT_ACTION), "outside");

    // An external agent's run, which cannot pause at a step, is not asked
    // about: the switch off it waits for the run's end.
    panel.apply(AgentEvent::AgentStart);
    assert!(!panel.switch_agent("default"));
    assert!(raised(&mut panel, CONNECTION_WHEN_ACTION).is_none());
    let said = notices(&panel);
    assert_eq!(
        said.last().map(String::as_str),
        Some("agent: default — after the current task")
    );
    panel.apply(AgentEvent::AgentEnd);
    panel.tick();
    assert!(!panel.external);
    assert_eq!(chip(&panel, AGENT_ACTION), "default");
}

/// A catalog whose agents each offer tools, skills and MCP servers of their
/// own: the built-in `default` and `review` some, and `outside`, an external
/// agent on termide's tools, others.
struct OwnOffers;

impl AgentCatalog for OwnOffers {
    fn list(&self) -> Vec<AgentEntry> {
        Agents.list()
    }
    fn resolve(&self, name: &str) -> Option<AgentProfile> {
        let mut profile = Agents.resolve(name)?;
        if name == "outside" {
            profile.offered = vec!["read".into()];
            profile.skills = vec!["deploy".into()];
            profile.backend = Some(Arc::new(|setup: BackendSetup| {
                let served = Arc::default();
                Ok(Box::new(External::on_termides_tools(setup, served)) as Box<dyn Backend>)
            }));
        } else {
            profile.offered = vec!["read".into(), "shell".into()];
            profile.skills = vec!["docs".into()];
            profile.late_tools = Some(db_server());
        }
        Some(profile)
    }
}

/// Switching to an external agent and back shows, in the toolset list, what
/// the agent switched to offers, and no MCP tools of the one left.
#[test]
fn switching_to_an_external_agent_and_back_takes_its_own_toolset() {
    let mut panel = AgentPanel::new(AgentPanelSetup {
        catalog: Arc::new(OwnOffers),
        late_tools: Some(db_server()),
        ..setup(vec![])
    });
    panel.tick();
    let keys = |panel: &AgentPanel| -> Vec<String> {
        let items = panel.toolset_items();
        items.into_iter().map(|item| item.key).collect()
    };
    let own = ["read", "shell", "skill:docs", "db__query", "db__drop"];
    assert_eq!(keys(&panel), own);

    assert!(panel.switch_agent("outside"));
    panel.tick();
    assert!(panel.external);
    assert_eq!(keys(&panel), ["read", "skill:deploy"]);

    assert!(panel.switch_agent("default"));
    panel.tick();
    assert!(!panel.external);
    assert_eq!(keys(&panel), own);
}

/// An agent of the built-in loop that names a model runs on it when it
/// takes over from an external agent, as from another built-in one, and the
/// session remembers it.
#[test]
fn an_agent_taking_over_from_an_external_one_runs_on_its_own_model() {
    let dir = tempfile::tempdir().unwrap();
    for session_dir in [None, Some(dir.path().to_path_buf())] {
        let logged = session_dir.is_some();
        let mut panel = AgentPanel::new(AgentPanelSetup {
            session_dir,
            ..setup(vec![reply("reviewed")])
        });
        assert!(panel.switch_agent("outside"));
        assert!(panel.switch_agent("review"));
        assert!(!panel.external);
        assert_eq!(panel.model.id, "big");
        if logged {
            let recorded = panel.session.as_ref().and_then(Session::current_model);
            assert_eq!(recorded.map(|model| model.id).as_deref(), Some("big"));
        }
        // The loop itself runs on it, not only the panel's chip.
        type_text(&mut panel, "go");
        panel.handle_key(chord(KeyCode::Enter, KeyModifiers::NONE));
        settle(&mut panel);
        let agent = std::mem::replace(&mut panel.runtime, Box::new(Idle)).into_agent();
        assert_eq!(agent.expect("agent").model().id, "big");
    }
}

/// A catalog whose external agent `outside` names the model `m-slow`, which
/// is not the one it starts on; what it is asked for goes to the field.
struct NamesModel(Arc<Mutex<Option<String>>>);

impl AgentCatalog for NamesModel {
    fn list(&self) -> Vec<AgentEntry> {
        Agents.list()
    }
    fn resolve(&self, name: &str) -> Option<AgentProfile> {
        let mut profile = Agents.resolve(name)?;
        if name == "outside" {
            let picked = Arc::clone(&self.0);
            profile.model = Some("m-slow".into());
            profile.backend = Some(Arc::new(move |_setup: BackendSetup| {
                Ok(Box::new(ModelBackend {
                    picked: Arc::clone(&picked),
                    starting: Arc::default(),
                }) as Box<dyn Backend>)
            }));
        }
        Some(profile)
    }
}

/// An external agent switched to is asked for the model its definition
/// names; the built-in loop's own model comes back when it is left.
#[test]
fn an_external_agent_switched_to_is_asked_for_its_own_model() {
    let picked = Arc::new(Mutex::new(None));
    let mut panel = AgentPanel::new(AgentPanelSetup {
        catalog: Arc::new(NamesModel(Arc::clone(&picked))),
        ..setup(vec![])
    });
    assert!(panel.switch_agent("outside"));
    panel.tick();
    assert_eq!(picked.lock().unwrap().as_deref(), Some("m-slow"));
    assert_eq!(panel.model.id, "m-slow");

    assert!(panel.switch_agent("default"));
    assert!(!panel.external);
    assert_eq!(panel.model.id, "m");
}

/// The model an external agent's definition names is asked for again each
/// time the agent is started: after it died or was stopped early, for a new
/// session, and when a session it ran is opened later. One the user picked
/// in the session wins while that session lasts.
#[test]
fn an_external_agent_started_again_is_asked_for_its_own_model() {
    let dir = tempfile::tempdir().unwrap();
    let picked = Arc::new(Mutex::new(None));
    let asked = |panel: &mut AgentPanel| {
        panel.tick();
        picked.lock().unwrap().take()
    };
    let open = |session| {
        AgentPanel::new(AgentPanelSetup {
            catalog: Arc::new(NamesModel(Arc::clone(&picked))),
            session_dir: Some(dir.path().to_path_buf()),
            session,
            ..setup(vec![])
        })
    };
    let mut panel = open(None);
    assert!(panel.switch_agent("outside"));
    let own = Some("m-slow".to_string());
    assert_eq!(asked(&mut panel), own);

    assert!(panel.restart_on_session());
    assert_eq!(asked(&mut panel), own, "after a restart");

    let path = panel.session_path().unwrap().to_path_buf();
    let mut reopened = open(Some(Session::open(&path).unwrap()));
    assert!(reopened.external);
    assert_eq!(asked(&mut reopened), own, "in a session opened later");
    drop(reopened);

    assert!(panel.switch_session(None));
    assert_eq!(asked(&mut panel), own, "in a new session");

    panel.select_acp_model("m-fast");
    assert_eq!(asked(&mut panel).as_deref(), Some("m-fast"));
    // It starts on that one, so there is nothing to ask for.
    assert!(panel.restart_on_session());
    assert_eq!(asked(&mut panel), None);
    assert_eq!(panel.model.id, "m-fast");
}
