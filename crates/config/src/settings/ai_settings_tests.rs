use super::*;

#[test]
fn agent_messages_default_to_a_hundred_and_are_read() {
    let ai = |text: &str| toml::from_str::<Config>(text).unwrap().ai;
    assert_eq!(ai("").max_agent_messages, 100);
    assert_eq!(
        ai("[ai]\nbell_on_attention = false\n").max_agent_messages,
        100
    );
    assert_eq!(ai("[ai]\nmax_agent_messages = 0\n").max_agent_messages, 0);
    assert_eq!(ai("[ai]\nmax_agent_messages = 40\n").max_agent_messages, 40);
}

#[test]
fn a_pasted_key_is_told_from_a_variable_name() {
    let with = |value: &str| Connection {
        api_key_env: value.to_string(),
        ..Connection::default()
    };
    for name in ["OPENROUTER_API_KEY", "HF_TOKEN", "my_key_2", ""] {
        assert!(!with(name).api_key_env_looks_like_key(), "{name}");
    }
    for key in [
        "sk-or-v1-0123abcd",
        "sk-ant-api03-xyz",
        "gsk_abcdef",
        "AIzaSyD0123456789",
        "2abc",
        "has space",
        "Ab3dEf6hIj9kLm2nOp5qRs8tUv1wXy4z",
    ] {
        assert!(with(key).api_key_env_looks_like_key(), "{key}");
    }
    assert_eq!(
        with(" OPENAI_API_KEY ").api_key_env_name(),
        Some("OPENAI_API_KEY")
    );
    assert_eq!(with("sk-or-v1-0").api_key_env_name(), None);
    assert_eq!(with("").api_key_env_name(), None);
}

#[test]
fn recall_settings_keep_their_defaults_where_left_out() {
    let parsed: AiSettings = toml::from_str(
        r#"
            [recall]
            git_timeout_secs = 0
            solver = true
            "#,
    )
    .unwrap();
    assert_eq!(
        parsed.recall,
        RecallSettings {
            git_timeout_secs: 0,
            solver: true,
            ..RecallSettings::default()
        }
    );
    assert_eq!(parsed.recall.files_timeout_secs, 60);
    assert_eq!(AiSettings::default().recall, RecallSettings::default());
}

#[test]
fn new_sessions_start_on_the_named_connection_or_the_first() {
    let mut parsed: AiSettings = toml::from_str(
        r#"
            connection = "local"
            [connections.local]
            model = "local-model"
            [connections.cloud]
            provider = "anthropic_compatible"
            model = "claude-x"
            "#,
    )
    .unwrap();
    assert_eq!(parsed.default_connection(), Some("local"));
    let local = &parsed.connections["local"];
    // What a connection leaves out takes the field's own default.
    assert_eq!(local.provider, "openai_compatible");
    assert_eq!(local.base_url, agent_defaults::base_url());
    parsed.connection = "gone".into();
    assert_eq!(parsed.default_connection(), Some("cloud"));
    assert_eq!(AiSettings::default().default_connection(), None);
}

#[test]
fn a_connection_writes_only_what_it_sets() {
    let cli = Connection {
        provider: "claude_code".into(),
        ..Connection::default()
    };
    assert_eq!(
        toml::to_string(&cli).unwrap().trim(),
        r#"provider = "claude_code""#
    );
    let local = Connection {
        model: "qwen".into(),
        ..Connection::default()
    };
    let text = toml::to_string(&local).unwrap();
    assert_eq!(
        text.trim(),
        "provider = \"openai_compatible\"\nmodel = \"qwen\""
    );
    // What it leaves out reads back as the default.
    assert_eq!(toml::from_str::<Connection>(&text).unwrap(), local);
}

#[test]
fn new_sessions_reason_and_start_in_auto() {
    let defaults = AiSettings::default();
    assert_eq!(defaults.reasoning, termide_agent_core::ThinkingLevel::High);
    assert!(defaults.bell_on_attention);
    assert_eq!(defaults.permissions.mode, termide_agent_core::Mode::Auto);
    // A file that only adds a rule keeps the mode.
    let parsed: AiSettings = toml::from_str("[permissions.shell]\n\"ls *\" = \"allow\"\n").unwrap();
    assert_eq!(parsed.permissions.mode, termide_agent_core::Mode::Auto);
    assert_eq!(
        parsed.permissions.evaluate("shell", "ls -la"),
        Some(termide_agent_core::Decision::Allow)
    );
    let parsed: AiSettings =
        toml::from_str("prefer_reasoning = false\n[permissions]\nmode = \"auto\"\n").unwrap();
    assert_eq!(parsed.permissions.mode, termide_agent_core::Mode::Auto);
    assert_eq!(parsed.auto_reviewer, SideModel::default());

    assert_eq!(parsed.reasoning, termide_agent_core::ThinkingLevel::Off);
    let reviewer: AiSettings =
        toml::from_str("[auto_reviewer]\nconnection = \"claude\"\nmodel = \"haiku\"\n").unwrap();
    assert_eq!(
        reviewer.auto_reviewer,
        SideModel {
            connection: "claude".into(),
            model: "haiku".into()
        }
    );
    let parsed: AiSettings = toml::from_str("prefer_reasoning = true\n").unwrap();
    assert_eq!(parsed.reasoning, termide_agent_core::ThinkingLevel::High);
    let parsed: AiSettings = toml::from_str("reasoning = \"xhigh\"\n").unwrap();
    assert_eq!(parsed.reasoning, termide_agent_core::ThinkingLevel::XHigh);
    assert!(toml::from_str::<AiSettings>("reasoning = \"extreme\"\n").is_err());
}

#[test]
fn a_connection_reads_its_reasoning_budget_and_saves_none_by_default() {
    let parsed: AiSettings =
        toml::from_str("[connections.local]\nreasoning_budget = 12000\n").unwrap();
    assert_eq!(parsed.connections["local"].reasoning_budget(), Some(12_000));
    let parsed: AiSettings = toml::from_str("[connections.local]\n").unwrap();
    assert_eq!(parsed.connections["local"].reasoning_budget(), None);
    let saved = toml::to_string(&parsed.connections["local"]).unwrap();
    assert!(!saved.contains("reasoning_budget"), "{saved}");
}

/// The settings that chose the reasoning field and the echo by hand are
/// gone — the server's own answer decides — and a config that still
/// names them loads, the keys read past.
#[test]
fn a_connection_with_the_old_reasoning_keys_still_loads() {
    let text = "provider = \"openai_compatible\"\n\
                    model = \"qwen\"\n\
                    prefill_progress = true\n\
                    reasoning_param = \"enable_thinking\"\n\
                    send_reasoning = \"on\"\n";
    let connection: Connection = toml::from_str(text).unwrap();
    assert_eq!(connection.model, "qwen");
    let saved = toml::to_string(&connection).unwrap();
    assert!(!saved.contains("reasoning_param"), "{saved}");
    assert!(!saved.contains("send_reasoning"), "{saved}");
    assert!(!saved.contains("prefill_progress"), "{saved}");
}

/// The old stock `theme = "default"` names no theme; it reads as the one
/// it always fell back to, and another name stays as written.
#[test]
fn the_old_default_theme_name_reads_as_the_default_theme() {
    let theme = |text: &str| toml::from_str::<Config>(text).unwrap().general.theme;
    assert_eq!(theme("[general]\ntheme = \"default\"\n"), "windows-xp");
    assert_eq!(theme("[general]\ntheme = \"dracula\"\n"), "dracula");
    assert_eq!(theme(""), "windows-xp");
}

/// However the file spells the provider, every check sees one name: a
/// `Claude_Code` connection is a CLI agent, not an unknown model API.
#[test]
fn a_connections_provider_is_read_in_one_spelling() {
    let connection: Connection = toml::from_str("provider = \" Claude_Code \"\n").unwrap();
    assert_eq!(connection.provider, "claude_code");
    assert!(connection.is_cli());
}

#[test]
fn a_connection_names_its_subagents_connection_only_when_set() {
    let mut claude = Connection {
        provider: "claude_code".into(),
        ..Connection::default()
    };
    assert!(!toml::to_string(&claude).unwrap().contains("subagents"));
    claude.subagents = "local".into();
    let text = toml::to_string(&claude).unwrap();
    assert!(text.contains("subagents = \"local\""), "{text}");
    assert_eq!(toml::from_str::<Connection>(&text).unwrap(), claude);
}

#[test]
fn a_connection_names_its_request_limit_only_when_set() {
    let mut local = Connection::default();
    assert!(!toml::to_string(&local)
        .unwrap()
        .contains("max_concurrent_requests"));
    local.max_concurrent_requests = 1;
    let text = toml::to_string(&local).unwrap();
    assert!(text.contains("max_concurrent_requests = 1"), "{text}");
    assert_eq!(toml::from_str::<Connection>(&text).unwrap(), local);
}

#[test]
fn a_connection_names_its_reviewer_over_the_default_one() {
    let mut settings = AiSettings {
        auto_reviewer: SideModel {
            connection: "cloud".into(),
            model: "small".into(),
        },
        ..AiSettings::default()
    };
    settings
        .connections
        .insert("local".into(), Connection::default());
    assert_eq!(settings.reviewer_of("local"), settings.auto_reviewer);
    assert_eq!(settings.reviewer_of("gone"), settings.auto_reviewer);
    settings.connections.get_mut("local").unwrap().reviewer = " claude ".into();
    assert_eq!(settings.reviewer_of("local"), SideModel::from("claude"));
    let text = toml::to_string(&settings.connections["local"]).unwrap();
    assert!(text.contains("reviewer = \" claude \""), "{text}");
}

/// A connection's `reviewer` and `subagents` name a model as the global
/// keys do, and a bare name, the form they had before, still reads.
#[test]
fn a_connections_side_model_reads_as_a_name_or_a_table() {
    let text = "reviewer = \"claude\"\n\
                    subagents = { connection = \"local\", model = \"qwen\" }\n";
    let connection: Connection = toml::from_str(text).unwrap();
    assert_eq!(connection.reviewer, SideModel::from("claude"));
    assert_eq!(
        connection.subagents,
        SideModel {
            connection: "local".into(),
            model: "qwen".into(),
        }
    );
    let saved = toml::to_string(&connection).unwrap();
    assert!(saved.contains("reviewer = \"claude\""), "{saved}");
    assert_eq!(toml::from_str::<Connection>(&saved).unwrap(), connection);
}

/// `[ai.agents.<name>]` reads and writes back; an agent the user left
/// unrouted is not written.
#[test]
fn agent_routes_read_and_write_back() {
    let text = "[agents.scout]\nconnection = \"local\"\nmodel = \"qwen\"\n\
                    [agents.reviewer]\nreasoning = \"max\"\n";
    let settings: AiSettings = toml::from_str(text).unwrap();
    assert_eq!(
        settings.agents["scout"],
        AgentRoute {
            connection: "local".into(),
            model: "qwen".into(),
            reasoning: String::new(),
        }
    );
    assert_eq!(settings.agents["reviewer"].reasoning, "max");
    let saved = toml::to_string(&settings).unwrap();
    assert!(saved.contains("[agents.scout]"), "{saved}");
    assert!(!saved.contains("reasoning = \"\""), "{saved}");
    let back: AiSettings = toml::from_str(&saved).unwrap();
    assert_eq!(back.agents, settings.agents);
    let none = toml::to_string(&AiSettings::default()).unwrap();
    assert!(!none.contains("[agents"), "{none}");
}

fn routed_settings() -> AiSettings {
    let mut settings = AiSettings::default();
    for (name, provider, model) in [
        ("opus", "anthropic_compatible", "opus"),
        ("local", "openai_compatible", "qwen-big"),
        ("cheap", "openai_compatible", "mini"),
        ("claude", "claude_code", ""),
        ("codex", "codex", ""),
    ] {
        settings.connections.insert(
            name.into(),
            Connection {
                provider: provider.into(),
                model: model.into(),
                ..Connection::default()
            },
        );
    }
    settings
}

fn route(connection: &str, model: &str, reasoning: &str) -> AgentRoute {
    AgentRoute {
        connection: connection.into(),
        model: model.into(),
        reasoning: reasoning.into(),
    }
}

/// The user's route, then the agent's definition, then the session's
/// subagents, then `[ai.subagents]`, then the session's own connection;
/// a model goes with the connection it was named for.
#[test]
fn a_route_takes_the_first_layer_that_names_each_part() {
    let mut settings = routed_settings();
    let none = AgentRoute::default();
    // Nothing named: the session's connection and its own model.
    assert_eq!(
        settings.route_of("scout", &none, "opus").unwrap(),
        route("opus", "", "")
    );
    // `[ai.subagents]`, and the session connection's `subagents` over it.
    settings.subagents = SideModel::from("cheap");
    assert_eq!(
        settings.route_of("scout", &none, "opus").unwrap(),
        route("cheap", "", "")
    );
    settings.connections.get_mut("opus").unwrap().subagents = SideModel {
        connection: "local".into(),
        model: "qwen-small".into(),
    };
    assert_eq!(
        settings.route_of("scout", &none, "opus").unwrap(),
        route("local", "qwen-small", "")
    );
    // The definition over them; its model without a connection is one of
    // the connection the task lands on.
    assert_eq!(
        settings
            .route_of("scout", &route("", "qwen-tiny", "low"), "opus")
            .unwrap(),
        route("local", "qwen-tiny", "low")
    );
    assert_eq!(
        settings
            .route_of("scout", &route("cheap", "", ""), "opus")
            .unwrap(),
        route("cheap", "", ""),
        "the subagents' model is local's, not cheap's"
    );
    // The user's route over everything; the definition's model was named
    // for another connection, so it is not taken.
    settings
        .agents
        .insert("scout".into(), route("claude", "", ""));
    assert_eq!(
        settings
            .route_of("scout", &route("cheap", "mini-2", "low"), "opus")
            .unwrap(),
        route("claude", "", "")
    );
    // Only part of it named: the rest comes from below.
    settings
        .agents
        .insert("scout".into(), route("", "", "high"));
    assert_eq!(
        settings
            .route_of("scout", &route("cheap", "mini-2", "low"), "opus")
            .unwrap(),
        route("cheap", "mini-2", "high")
    );
}

/// A connection that is not there, or a CLI agent that cannot run
/// subagents, is an error naming the layer that routed there.
#[test]
fn a_route_to_a_connection_that_cannot_run_it_is_refused() {
    let mut settings = routed_settings();
    let error = settings
        .route_of("scout", &route("gone", "", ""), "opus")
        .unwrap_err();
    assert!(error.contains("scout's AGENT.md"), "{error}");
    assert!(error.contains("not configured"), "{error}");
    settings
        .agents
        .insert("scout".into(), route("codex", "", ""));
    let error = settings
        .route_of("scout", &AgentRoute::default(), "opus")
        .unwrap_err();
    assert!(error.contains("[ai.agents.scout]"), "{error}");
    assert!(error.contains("cannot run subagents"), "{error}");
    assert_eq!(
        settings.subagent_connections(),
        ["cheap", "claude", "local", "opus"]
    );
    assert!(settings.check_subagent_connection("local").is_ok());
}

/// A route chosen for one task goes over the resolved one; a model of
/// the connection it leaves does not come along.
#[test]
fn a_chosen_route_goes_over_the_resolved_one() {
    let resolved = route("local", "qwen-small", "low");
    assert_eq!(AgentRoute::default().over(&resolved), resolved);
    assert_eq!(
        route("", "", "high").over(&resolved),
        route("local", "qwen-small", "high")
    );
    assert_eq!(
        route("local", "", "").over(&resolved),
        route("local", "qwen-small", "low")
    );
    assert_eq!(route("opus", "", "").over(&resolved), route("opus", "", ""));
    assert_eq!(
        route(" opus ", "opus-4", "").over(&resolved),
        route("opus", "opus-4", "")
    );
}

/// Subagents run where the connection says, else where `[ai.subagents]`
/// says; the judge and the handoff have a key each.
#[test]
fn subagents_fall_back_to_the_global_key() {
    let mut settings: AiSettings = toml::from_str(
        "[subagents]\nconnection = \"cloud\"\n\
             [goal_judge]\nmodel = \"big\"\n\
             [handoff]\nconnection = \"local\"\n",
    )
    .unwrap();
    assert_eq!(settings.goal_judge.model, "big");
    assert_eq!(settings.handoff, SideModel::from("local"));
    settings
        .connections
        .insert("local".into(), Connection::default());
    assert_eq!(settings.subagents_of("local"), SideModel::from("cloud"));
    settings.connections.get_mut("local").unwrap().subagents = SideModel {
        connection: String::new(),
        model: "small".into(),
    };
    assert_eq!(settings.subagents_of("local").model, "small");
    assert_eq!(settings.subagents_of("gone"), SideModel::from("cloud"));
}

/// The identification comes from the endpoint and the switch together:
/// neither alone sends anything.
#[test]
fn a_connection_identifies_termide_only_where_the_endpoint_files_by_app() {
    // A listed host, and one under it; port and path aside.
    assert!(attribution_of("https://openrouter.ai/api/v1").is_some());
    assert!(attribution_of("https://eu.openrouter.ai/api/v1").is_some());
    let trusted = attribution_of("https://api.trustedrouter.com/v1").unwrap();
    assert_eq!((trusted.title, trusted.categories), ("Termide", ""));
    let martllm = attribution_of("https://api.martllm.com/v1").unwrap();
    assert_eq!(
        (martllm.title, martllm.categories),
        ("Termide", "cli-agent,programming-app")
    );
    assert!(attribution_of("https://api.martllm.com.evil.example/v1").is_none());
    // A server with no such notion, and a host that only holds the name:
    // neither is offered the switch.
    assert!(attribution_of("http://127.0.0.1:10000/v1").is_none());
    assert!(attribution_of("https://openrouter.ai.example/v1").is_none());

    let mut connection = Connection {
        base_url: "https://openrouter.ai/api/v1".into(),
        ..Connection::default()
    };
    // On by default, so a listed endpoint is identified at once.
    let named = connection.attribution().unwrap();
    assert_eq!(named.title, "Termide");
    assert_eq!(named.referer, "https://github.com/termide/termide");
    assert_eq!(named.categories, "cli-agent,programming-app");
    // Turned off, nothing goes, though the endpoint would take it.
    connection.app_attribution = false;
    assert_eq!(connection.attribution(), None);
    // The endpoint changed under a switch left on: inert again.
    connection.app_attribution = true;
    connection.base_url = "http://127.0.0.1:8080/v1".into();
    assert_eq!(connection.attribution(), None);

    // Written only when turned off, the default being on, and read back.
    assert!(!toml::to_string(&Connection::default())
        .unwrap()
        .contains("app_attribution"));
    let text = toml::to_string(&Connection {
        app_attribution: false,
        ..Connection::default()
    })
    .unwrap();
    assert!(text.contains("app_attribution = false"), "{text}");
    assert!(!toml::from_str::<Connection>(&text).unwrap().app_attribution);
    assert!(toml::from_str::<Connection>("").unwrap().app_attribution);
}

#[test]
fn a_non_positive_output_limit_means_none() {
    let mut settings = AiSettings::default();
    // No bound by default: the model decides.
    assert_eq!(settings.output_limit(), None);
    settings.max_tokens_per_turn = 4096;
    assert_eq!(settings.output_limit(), Some(4096));
    settings.max_tokens_per_turn = 0;
    assert_eq!(settings.output_limit(), None);
    settings.max_tokens_per_turn = -1;
    assert_eq!(settings.output_limit(), None);
    // A negative number is valid in the config file.
    let parsed: AiSettings = toml::from_str("max_tokens_per_turn = -1").unwrap();
    assert_eq!(parsed.output_limit(), None);
}

/// A model the subagents' keys name without a connection is the session
/// connection's: a task routed elsewhere runs that connection's own.
#[test]
fn a_subagents_model_without_a_connection_stays_on_the_session() {
    let mut settings = routed_settings();
    settings.subagents = SideModel {
        connection: String::new(),
        model: "haiku".into(),
    };
    let none = AgentRoute::default();
    assert_eq!(
        settings.route_of("scout", &none, "opus").unwrap(),
        route("opus", "haiku", "")
    );
    assert_eq!(
        settings
            .route_of("scout", &route("local", "", ""), "opus")
            .unwrap(),
        route("local", "", "")
    );
}

/// A panel switched to an agent runs where a task delegated to it would,
/// but for the subagents' keys: the layers merge the same way.
#[test]
fn a_panel_merges_an_agents_own_layers_as_a_task_does() {
    let mut settings = routed_settings();
    let defined = route("", "qwen-tiny", "low");
    assert_eq!(
        settings.own_route_of("scout", &defined),
        route("", "qwen-tiny", "low")
    );
    settings
        .agents
        .insert("scout".into(), route("local", "", ""));
    let own = settings.own_route_of("scout", &defined);
    assert_eq!(own, route("local", "qwen-tiny", "low"));
    assert_eq!(settings.route_of("scout", &defined, "opus").unwrap(), own);
    // A model named for another connection is not taken.
    assert_eq!(
        settings.own_route_of("scout", &route("cheap", "mini-2", "")),
        route("local", "", "")
    );
}

/// With no layer naming a connection, a session that cannot run subagents
/// says so as the route, not only once the task starts.
#[test]
fn a_session_that_cannot_run_subagents_routes_nowhere() {
    let settings = routed_settings();
    let none = AgentRoute::default();
    let error = settings.route_of("scout", &none, "codex").unwrap_err();
    assert!(error.contains("cannot run subagents"), "{error}");
    assert_eq!(
        settings.route_of("scout", &none, "claude").unwrap(),
        route("claude", "", "")
    );
    // A session on a connection since removed is left to the task's start.
    assert_eq!(
        settings.route_of("scout", &none, "gone").unwrap(),
        route("gone", "", "")
    );
}
