//! Reading a settings table that leaves fields out fills them from the
//! type's `Default`: an empty table is the default, and a table setting
//! any one field (to its default value) changes nothing else.
use super::*;
use serde::de::DeserializeOwned;

fn value_of<T: Serialize>(settings: &T) -> toml::Value {
    toml::Value::try_from(settings).expect("settings serialize")
}

fn check<T: Serialize + DeserializeOwned + Default>(name: &str) {
    let default = value_of(&T::default());
    let empty: T = toml::from_str("").unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(value_of(&empty), default, "{name}: empty table");
    let toml::Value::Table(fields) = &default else {
        panic!("{name}: not a table");
    };
    for (key, value) in fields {
        let mut one = toml::Table::new();
        one.insert(key.clone(), value.clone());
        let partial: T = toml::Value::Table(one)
            .try_into()
            .unwrap_or_else(|e| panic!("{name}.{key}: {e}"));
        assert_eq!(value_of(&partial), default, "{name}: only `{key}` set");
    }
}

#[test]
fn missing_fields_take_the_default() {
    check::<Config>("Config");
    check::<AiSettings>("AiSettings");
    check::<Connection>("Connection");
    check::<RecallSettings>("RecallSettings");
    check::<WebSettings>("WebSettings");
    check::<HighlightSettings>("HighlightSettings");
    check::<CustomLanguage>("CustomLanguage");
    check::<GeneralSettings>("GeneralSettings");
    check::<EditorSettings>("EditorSettings");
    check::<FileManagerSettings>("FileManagerSettings");
    check::<GitStatusSettings>("GitStatusSettings");
    check::<GitDiffSettings>("GitDiffSettings");
    check::<GitLogSettings>("GitLogSettings");
    check::<DatabaseSettings>("DatabaseSettings");
    check::<ViewerSettings>("ViewerSettings");
    check::<TerminalSettings>("TerminalSettings");
    check::<LoggingSettings>("LoggingSettings");
    check::<VfsSettings>("VfsSettings");
    check::<VaultSettings>("VaultSettings");
    check::<DebugSettings>("DebugSettings");
    check::<DebuggerSettings>("DebuggerSettings");
    check::<LspSettings>("LspSettings");
}

/// The default values themselves, pinned so that moving them between
/// serde attributes and `Default` impls cannot change one.
#[test]
fn default_values_are_pinned() {
    let config: Config = toml::from_str("").unwrap();
    let ai = &config.ai;
    assert_eq!(ai.max_tokens_per_turn, 0);
    assert_eq!(ai.reasoning, termide_agent_core::ThinkingLevel::High);
    assert!(ai.bell_on_attention);
    assert_eq!(ai.max_terminal_sessions, 10);
    assert_eq!(ai.max_agent_messages, 100);
    assert_eq!(ai.recall.sessions_timeout_secs, 60);
    assert_eq!(ai.recall.git_timeout_secs, 60);
    assert_eq!(ai.recall.files_timeout_secs, 60);
    assert_eq!(ai.web.backend, "auto");
    assert_eq!(ai.web.engine, "duckduckgo");
    assert_eq!(ai.web.display, "headless");

    let connection: Connection = toml::from_str("").unwrap();
    assert_eq!(connection.provider, "openai_compatible");
    assert_eq!(connection.base_url, "http://127.0.0.1:10000/v1");
    assert!(connection.app_attribution);
    assert_eq!(
        toml::to_string(&connection).unwrap(),
        "provider = \"openai_compatible\"\n"
    );

    let general = &config.general;
    assert_eq!(general.theme, "windows-xp");
    assert_eq!(general.language, "auto");
    assert_eq!(general.auto_stack_threshold, 80);
    assert_eq!(general.min_panel_width, 20);
    assert!(!general.vim_mode);
    assert!(general.bell_on_operation_complete);
    assert_eq!(general.resource_monitor_interval, 2000);
    assert!(general.report_all_keys);
    assert!(!general.always_detachable);
    assert!(general.restore_projects);

    let editor = &config.editor;
    assert_eq!(editor.tab_size, 4);
    assert!(editor.show_git_diff);
    assert!(editor.word_wrap);
    assert!(!editor.vim_mode);
    assert!(editor.auto_indent);
    assert!(editor.auto_close_brackets);
    assert_eq!(editor.large_file_threshold_mb, 5);
    assert!(editor.show_blame);

    let fm = &config.file_manager;
    assert_eq!(fm.extended_view_width, 50);
    assert_eq!(fm.content_search_max_file_size_mb, 1);
    assert!(fm.dir_size_in_wide_view);
    assert_eq!(fm.dir_size_budget_ms, 100);

    assert!(config.git_log.unicode_graph);
    assert_eq!(config.terminal.default_shell, None);
    assert_eq!(config.terminal.scrollback_lines, 10_000);
    assert!(config.terminal.shell_integration);
    assert_eq!(config.logging.file_path, None);
    assert_eq!(config.logging.min_level, "info");
    assert_eq!(config.vfs.connection_timeout_secs, 60);
    assert_eq!(config.vault.lock_after_mins, 15);
    assert_eq!(config.debug.native, ["lldb-dap", "gdb-dap", "lldb"]);
    assert_eq!(config.debug.console, "terminal");
    assert!(config.debug.debuggers.is_empty());
    assert!(config.lsp.enabled);
    assert!(config.lsp.auto_completion);
    assert_eq!(config.lsp.completion_delay_ms, 150);
    assert_eq!(config.lsp.hover_delay_ms, 1000);
    assert_eq!(
        value_of(&config.lsp.servers),
        value_of(&default_lsp_servers())
    );
}

/// A legacy flat file that sets nothing migrates to the defaults, but
/// for `auto_stack_threshold`, which takes the old `min_panel_width`.
#[test]
fn empty_legacy_config_migrates_to_the_defaults() {
    let legacy: LegacyConfig = toml::from_str("").unwrap();
    let mut migrated = Config::from(legacy);
    assert_eq!(migrated.general.auto_stack_threshold, 20);
    migrated.general.auto_stack_threshold = defaults::AUTO_STACK_THRESHOLD;
    assert_eq!(value_of(&migrated), value_of(&Config::default()));
}

/// A value the old flat file sets is carried over.
#[test]
fn legacy_config_values_carry_over() {
    let legacy: LegacyConfig = toml::from_str(
        "theme = \"default\"\ntab_size = 2\nlanguage = \"ru\"\nlog_file_path = \"/tmp/l\"\n\
             resource_monitor_interval = 5\nmin_panel_width = 30\nshow_git_diff = false\n\
             fm_extended_view_width = 70\nword_wrap = false\nmin_log_level = \"warn\"\n\
             large_file_threshold_mb = 9\n",
    )
    .unwrap();
    let config = Config::from(legacy);
    assert_eq!(config.general.theme, defaults::THEME_NAME);
    assert_eq!(config.general.language, "ru");
    assert_eq!(config.general.auto_stack_threshold, 30);
    assert_eq!(config.general.min_panel_width, 20);
    assert_eq!(config.general.resource_monitor_interval, 5);
    assert_eq!(config.editor.tab_size, 2);
    assert!(!config.editor.show_git_diff);
    assert!(!config.editor.word_wrap);
    assert_eq!(config.editor.large_file_threshold_mb, 9);
    assert_eq!(config.file_manager.extended_view_width, 70);
    assert_eq!(config.logging.file_path.as_deref(), Some("/tmp/l"));
    assert_eq!(config.logging.min_level, "warn");
}
