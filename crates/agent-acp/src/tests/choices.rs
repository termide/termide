//! The agent's models and options: listed, picked and restored.

use super::*;

/// An agent that advertises two models at `session/new` and accepts a
/// `session/set_model`.
fn models_agent(dir: &Path) -> AcpRuntime {
    models_agent_with(
        dir,
        json!({
            "models": {
                "availableModels": [
                    { "modelId": "m-fast", "name": "Fast" },
                    { "modelId": "m-slow", "name": "Slow" }
                ],
                "currentModelId": "m-fast"
            }
        }),
    )
}

/// An agent that advertises the same two models as a `model` config
/// option, one of them in a group, and switches through
/// `session/set_config_option`.
fn config_option_agent(dir: &Path) -> AcpRuntime {
    models_agent_with(
        dir,
        json!({
            "configOptions": [
                { "id": "mode", "category": "mode", "type": "select",
                  "currentValue": "ask", "options": [{ "value": "ask", "name": "Ask" }] },
                { "id": "model", "category": "model", "type": "select",
                  "currentValue": "m-fast",
                  "options": [
                      { "value": "m-fast", "name": "Fast" },
                      { "group": "older", "name": "Older",
                        "options": [{ "value": "m-slow", "name": "Slow" }] }
                  ] }
            ]
        }),
    )
}

/// An agent whose session opens with `advertised` and which accepts a
/// switch to `m-slow`, by `session/set_model` or the `model` option.
fn models_agent_with(dir: &Path, advertised: Value) -> AcpRuntime {
    FakeAgent::new(dir)
        .on("session/new", move |_, _| {
            let mut result = advertised.clone();
            result["sessionId"] = json!("s1");
            Reply::Result(result)
        })
        .on("session/set_model", |_, message| {
            assert_eq!(message["params"]["modelId"], "m-slow");
            Reply::Result(json!({}))
        })
        .on("session/set_config_option", |_, message| {
            assert_eq!(message["params"]["configId"], "model");
            assert_eq!(message["params"]["value"], "m-slow");
            Reply::Result(json!({}))
        })
        .start()
        .runtime
}

fn switches_between_fast_and_slow(runtime: &AcpRuntime) {
    // The handshake runs on a thread; wait for the advertised models.
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.available_models().is_empty() {
        assert!(Instant::now() < deadline, "models never arrived");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        runtime.available_models(),
        vec![
            BackendModel {
                id: "m-fast".into(),
                name: "Fast".into()
            },
            BackendModel {
                id: "m-slow".into(),
                name: "Slow".into()
            },
        ]
    );
    assert_eq!(runtime.current_model(), Some("m-fast".to_string()));

    runtime.select_model("m-slow".to_string()).unwrap();
    assert_eq!(runtime.current_model(), Some("m-slow".to_string()));
}

#[test]
fn models_are_read_from_the_session_and_switched_over_acp() {
    for agent in [models_agent, config_option_agent] {
        let dir = tempfile::tempdir().unwrap();
        let runtime = agent(dir.path());
        switches_between_fast_and_slow(&runtime);
    }
}

/// A restored session's settings are asked for off the caller's thread:
/// the panels of a project ask on entering it, on the UI thread, and an
/// agent may take seconds to answer each one.
#[test]
fn restored_choices_do_not_wait_for_the_agent() {
    let dir = tempfile::tempdir().unwrap();
    let (release, gate) = mpsc::channel::<()>();
    let runtime = FakeAgent::new(dir.path())
        .on("session/new", |_, _| {
            Reply::Result(json!({
                "sessionId": "s1",
                "models": {
                    "availableModels": [
                        { "modelId": "m-fast", "name": "Fast" },
                        { "modelId": "m-slow", "name": "Slow" }
                    ],
                    "currentModelId": "m-fast"
                }
            }))
        })
        // Held until the test lets it through.
        .on("session/set_model", move |_, _| {
            gate.recv().unwrap();
            Reply::Result(json!({}))
        })
        .start()
        .runtime;
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.available_models().is_empty() {
        assert!(Instant::now() < deadline, "models never arrived");
        std::thread::sleep(Duration::from_millis(5));
    }

    runtime.apply_choices(vec![(MODEL_OPTION.to_string(), "m-slow".to_string())]);
    assert_eq!(runtime.current_model(), Some("m-fast".to_string()));

    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.current_model().as_deref() != Some("m-slow") {
        assert!(Instant::now() < deadline, "the model was never switched");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// An agent on model `m-a` of `m-a`, `m-b` and `m-c`, with an effort of
/// `low`, `mid` and `high` at `mid`, that tells `seen` of each change it
/// is asked for, as `model=<id>` or `<option>=<value>`, and answers it only
/// once `release` lets it.
fn gated_agent(dir: &Path) -> (AcpRuntime, mpsc::Receiver<String>, mpsc::Sender<()>) {
    let (release, gate) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(gate));
    let (seen_tx, seen) = mpsc::channel::<String>();
    let effort = |current: &str| {
        json!([{ "id": "effort", "name": "Effort", "category": "thought_level",
            "type": "select", "currentValue": current,
            "options": [{ "value": "low", "name": "Low" },
                        { "value": "mid", "name": "Mid" },
                        { "value": "high", "name": "High" }] }])
    };
    let (model_gate, model_seen) = (Arc::clone(&gate), seen_tx.clone());
    let runtime = FakeAgent::new(dir)
        .on("session/new", move |_, _| {
            Reply::Result(json!({
                "sessionId": "s1",
                "models": {
                    "availableModels": [
                        { "modelId": "m-a", "name": "A" },
                        { "modelId": "m-b", "name": "B" },
                        { "modelId": "m-c", "name": "C" }
                    ],
                    "currentModelId": "m-a"
                },
                "configOptions": effort("mid")
            }))
        })
        .on("session/set_model", move |_, message| {
            let model = message["params"]["modelId"].as_str().unwrap();
            let _ = model_seen.send(format!("model={model}"));
            model_gate.lock().unwrap().recv().unwrap();
            Reply::Result(json!({}))
        })
        .on("session/set_config_option", move |_, message| {
            let params = &message["params"];
            let value = params["value"].as_str().unwrap();
            let _ = seen_tx.send(format!("{}={value}", params["configId"].as_str().unwrap()));
            gate.lock().unwrap().recv().unwrap();
            Reply::Result(json!({ "configOptions": effort(value) }))
        })
        .start()
        .runtime;
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.available_models().is_empty() {
        assert!(Instant::now() < deadline, "models never arrived");
        std::thread::sleep(Duration::from_millis(5));
    }
    (runtime, seen, release)
}

/// The change the agent is asked for next.
fn next_seen(seen: &mpsc::Receiver<String>) -> String {
    seen.recv_timeout(Duration::from_secs(5))
        .expect("the agent was asked nothing")
}

/// A model the user picks while a restore's switch is on its way wins: the
/// restore's reply, coming first, is not taken as the model in effect, and
/// the pick goes to the agent after it, so the agent ends on it too.
#[test]
fn a_pick_during_a_restore_wins() {
    let dir = tempfile::tempdir().unwrap();
    let (runtime, seen, release) = gated_agent(dir.path());
    runtime.apply_choices(vec![(MODEL_OPTION.to_string(), "m-b".to_string())]);
    assert_eq!(next_seen(&seen), "model=m-b");

    // Asked off the caller's thread: nothing settled yet.
    assert_eq!(
        runtime.choose(MODEL_OPTION.to_string(), "m-c".to_string()),
        None
    );
    assert!(runtime.choice_outcomes().is_empty());

    // The restore's reply lands; the pick is asked for only then.
    release.send(()).unwrap();
    assert_eq!(next_seen(&seen), "model=m-c");
    assert_eq!(runtime.current_model().as_deref(), Some("m-a"));

    release.send(()).unwrap();
    wait_until(&runtime, "the pick's outcome", |r| {
        r.current_model().as_deref() == Some("m-c")
    });
    let outcomes = runtime.choice_outcomes();
    assert_eq!(
        outcomes,
        [ChoiceOutcome {
            id: MODEL_OPTION.to_string(),
            value: "m-c".to_string(),
            result: Ok(()),
        }]
    );
    assert!(runtime.choice_outcomes().is_empty(), "told once");
}

/// Changes reach the agent in the order they were asked for; a restored
/// setting the user picked before the restore got to it is left to the
/// pick, and the restore's model goes first, its settings judged by what
/// the agent states after it.
#[test]
fn choices_reach_the_agent_in_order_and_a_pick_supersedes_the_rest_of_a_restore() {
    let dir = tempfile::tempdir().unwrap();
    let (runtime, seen, release) = gated_agent(dir.path());
    // Saved effort first, model after: the model is asked for first.
    runtime.apply_choices(vec![
        ("effort".to_string(), "high".to_string()),
        ("effort-gone".to_string(), "x".to_string()),
        (MODEL_OPTION.to_string(), "m-b".to_string()),
    ]);
    assert_eq!(next_seen(&seen), "model=m-b");
    // While it waits, the user picks the effort, then the model.
    assert_eq!(
        runtime.choose("effort".to_string(), "low".to_string()),
        None
    );
    assert_eq!(
        runtime.choose(MODEL_OPTION.to_string(), "m-c".to_string()),
        None
    );
    release.send(()).unwrap();
    // The restore's effort gives way to the pick; the picks go in order.
    assert_eq!(next_seen(&seen), "effort=low");
    release.send(()).unwrap();
    assert_eq!(next_seen(&seen), "model=m-c");
    release.send(()).unwrap();
    wait_until(&runtime, "the model pick", |r| {
        r.current_model().as_deref() == Some("m-c")
    });
    assert_eq!(runtime.config_options()[0].current, "low");
    let outcomes: Vec<(String, String, bool)> = runtime
        .choice_outcomes()
        .into_iter()
        .map(|o| (o.id, o.value, o.result.is_ok()))
        .collect();
    assert_eq!(
        outcomes,
        [
            ("effort".to_string(), "low".to_string(), true),
            (MODEL_OPTION.to_string(), "m-c".to_string(), true),
        ]
    );
    assert!(seen.try_recv().is_err(), "nothing else was asked");

    // A restored setting already in effect is not asked for; one that is
    // not is, after the model.
    runtime.apply_choices(vec![
        ("effort".to_string(), "high".to_string()),
        (MODEL_OPTION.to_string(), "m-c".to_string()),
    ]);
    assert_eq!(next_seen(&seen), "effort=high");
    release.send(()).unwrap();
    wait_until(&runtime, "the restored effort", |r| {
        r.config_options()[0].current == "high"
    });
    // A blocking pick waits its turn and is not told as an outcome.
    let picker = std::thread::spawn({
        let shared = Arc::clone(&runtime.shared);
        move || shared.pick_and_wait("effort".to_string(), "mid".to_string())
    });
    assert_eq!(next_seen(&seen), "effort=mid");
    release.send(()).unwrap();
    assert_eq!(picker.join().unwrap(), Ok(()));
    assert!(runtime.choice_outcomes().is_empty());
}

/// The connection's reasoning level goes to the agent's setting of the
/// `thought_level` category, after the model; a level the session picked
/// wins over it, and one the agent does not offer is not asked for.
#[test]
fn the_connections_reasoning_level_goes_to_the_agents_thought_level_setting() {
    let dir = tempfile::tempdir().unwrap();
    let (runtime, seen, release) = gated_agent(dir.path());
    runtime.apply_choices(vec![
        (THOUGHT_LEVEL_OPTION.to_string(), "high".to_string()),
        (MODEL_OPTION.to_string(), "m-b".to_string()),
    ]);
    assert_eq!(next_seen(&seen), "model=m-b");
    release.send(()).unwrap();
    assert_eq!(next_seen(&seen), "effort=high");
    release.send(()).unwrap();
    wait_until(&runtime, "the configured level", |r| {
        r.config_options()[0].current == "high"
    });

    // The session's own pick wins; the configured level is not asked for.
    runtime.apply_choices(vec![
        (THOUGHT_LEVEL_OPTION.to_string(), "mid".to_string()),
        ("effort".to_string(), "low".to_string()),
    ]);
    assert_eq!(next_seen(&seen), "effort=low");
    release.send(()).unwrap();
    wait_until(&runtime, "the session's level", |r| {
        r.config_options()[0].current == "low"
    });

    // A level the agent does not offer is left alone.
    runtime.apply_choices(vec![(THOUGHT_LEVEL_OPTION.to_string(), "max".to_string())]);
    std::thread::sleep(Duration::from_millis(200));
    assert!(seen.try_recv().is_err(), "nothing else was asked");
}

/// The config options as an agent states them, effort at `effort`.
fn stated_options(effort: &str) -> Value {
    json!([
        { "id": "model", "category": "model", "type": "select", "currentValue": "m-fast",
          "options": [{ "value": "m-fast", "name": "Fast" }] },
        { "id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
          "currentValue": effort,
          "options": [{ "value": "low", "name": "Low" }, { "value": "high", "name": "High" }] },
        { "id": "brave", "name": "Brave", "type": "boolean", "currentValue": true }
    ])
}

#[test]
fn options_are_listed_and_set_while_a_turn_runs() {
    let dir = tempfile::tempdir().unwrap();
    let prompt_id = Arc::new(Mutex::new(None::<Value>));
    let held = Arc::clone(&prompt_id);
    let runtime = FakeAgent::new(dir.path())
        .on("session/new", |peer, _| {
            peer.out.update(
                "s1",
                json!({
                    "sessionUpdate": "available_commands_update",
                    "availableCommands": [
                        { "name": "compact", "description": "Compact the context" },
                        { "name": "review", "description": "Review", "input": { "hint": "<path>" } }
                    ] }),
            );
            Reply::Result(json!({ "sessionId": "s1", "configOptions": stated_options("low") }))
        })
        // The turn stays open until the option is set.
        .on("session/prompt", move |_, message| {
            *held.lock().unwrap() = Some(message["id"].clone());
            Reply::Later
        })
        .on("session/set_config_option", move |peer, message| {
            assert_eq!(message["params"]["configId"], "effort");
            let value = message["params"]["value"].as_str().unwrap();
            peer.out.reply(
                &message["id"],
                json!({ "configOptions": stated_options(value) }),
            );
            if let Some(prompt) = prompt_id.lock().unwrap().take() {
                peer.out.reply(&prompt, json!({ "stopReason": "end_turn" }));
            }
            Reply::Later
        })
        .start()
        .runtime;
    runtime.prompt(UserMessage::text("go")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while runtime.config_options().is_empty() {
        assert!(Instant::now() < deadline, "options never arrived");
        std::thread::sleep(Duration::from_millis(5));
    }
    // The model is listed as models, a boolean is not understood: the
    // effort alone remains.
    let options = runtime.config_options();
    assert_eq!(options.len(), 1, "{options:?}");
    assert!(options[0].is("thought_level"));
    assert_eq!(options[0].current_name(), "Low");
    assert_eq!(runtime.current_model(), Some("m-fast".to_string()));
    // Its own commands are listed.
    let commands = runtime.agent_commands();
    assert_eq!(
        commands.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["compact", "review"]
    );
    assert_eq!(commands[1].hint, "<path>");

    assert!(runtime.is_busy());
    runtime
        .set_option("effort".to_string(), "high".to_string())
        .unwrap();
    assert_eq!(runtime.config_options()[0].current, "high");
}
