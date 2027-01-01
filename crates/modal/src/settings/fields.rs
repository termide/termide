//! Field descriptors and per-field helpers for the settings modal.
//!
//! This module holds the pure data side of settings — which fields exist in
//! each tab, how to read/write them on a `Config`, and the type markers used
//! by the renderer. It deliberately contains no UI state or rendering logic.

use termide_config::{Config, LimitPolicy, SideModel, HIDEABLE_MENUS, INDICATORS};

use termide_i18n as i18n;
use termide_theme::Theme;

use super::SettingsTab;

/// The General field of the first hideable menu; the others follow it in
/// the order of [`HIDEABLE_MENUS`].
pub(super) const MENU_FIELDS: usize = 12;
/// The General field of the first menu bar indicator; the others follow it
/// in the order of [`INDICATORS`].
pub(super) const INDICATOR_FIELDS: usize = MENU_FIELDS + HIDEABLE_MENUS.len();

/// Type of a settings field for rendering and editing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FieldType {
    /// Boolean toggle — [✓] / [ ]
    Bool,
    /// Unsigned integer (u16, u32, u64, usize)
    Number,
    /// Enum cycling through a fixed list of variants
    Enum,
    /// Optional string — shows "(auto)" placeholder when None
    OptionalText,
    /// Optional unsigned integer: an empty or zero entry clears it back to
    /// None. The None display is chosen per field (e.g. a default value).
    OptionalNumber,
}

/// Descriptor for a single settings field.
#[derive(Clone, Copy)]
pub(super) struct FieldDescriptor {
    pub label: &'static str,
    pub field_type: FieldType,
}

/// A single renderable row in the content area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContentRow {
    /// Non-selectable group header.
    Header(&'static str),
    /// Non-selectable blank row used as a spacer between groups.
    Spacer,
    /// A scalar field (index into `fields_for_tab`).
    Field(usize),
    /// LSP: "+ Add server" action row.
    LspAddServer,
    /// LSP: existing server (index into `lsp_server_keys`).
    LspServer(usize),
    /// AI: a connection (index into `ai.connections`, which keeps its names
    /// sorted); opens its page.
    Connection(usize),
    /// AI: "+ Add connection" action row.
    ConnectionAdd,
    /// A page's buttons: back to the list, and deleting what it has open
    /// (resetting, for a debugger).
    PageButtons,
    /// Debug: a debugger (index into `debugger::DEBUGGERS`); opens its page.
    Debugger(usize),
    /// Plugins: an installed plugin (index into the names); steps its value.
    Plugin(usize),
}

impl ContentRow {
    pub(super) fn is_selectable(&self) -> bool {
        !matches!(self, ContentRow::Header(_) | ContentRow::Spacer)
    }
}

/// Returns the field descriptors for a given tab.
pub(super) fn fields_for_tab(tab: SettingsTab) -> Vec<FieldDescriptor> {
    let t = i18n::t();
    match tab {
        SettingsTab::General => vec![
            FieldDescriptor {
                label: t.settings_general_vim_mode(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_general_theme(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_general_language(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_general_icon_mode(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_general_auto_stack_threshold(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_general_min_panel_width(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_general_bell(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_general_resource_interval(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_general_always_detachable(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_general_restore_projects(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_general_report_all_keys(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_general_unicode_git_graph(),
                field_type: FieldType::Bool,
            },
            // 12..16: the hideable menus of the menu bar, shown or hidden
            FieldDescriptor {
                label: t.menu_bookmarks(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.menu_commands(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.menu_windows(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.menu_ai(),
                field_type: FieldType::Bool,
            },
            // 16..21: the indicators of the menu bar, shown or hidden
            FieldDescriptor {
                label: t.settings_indicator_net(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_indicator_battery(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: "RAM",
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: "CPU",
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_indicator_clock(),
                field_type: FieldType::Bool,
            },
        ],
        SettingsTab::Editor => vec![
            FieldDescriptor {
                label: t.settings_editor_tab_size(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_editor_word_wrap(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_editor_auto_indent(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_editor_auto_close_brackets(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_editor_show_git_diff(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_editor_show_blame(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_editor_large_file_threshold(),
                field_type: FieldType::Number,
            },
        ],
        SettingsTab::FileManager => vec![
            FieldDescriptor {
                label: t.settings_fm_extended_view_width(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_fm_content_search_max_size(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_fm_dir_size_in_wide_view(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_fm_dir_size_budget_ms(),
                field_type: FieldType::Number,
            },
        ],
        SettingsTab::Terminal => vec![
            FieldDescriptor {
                label: t.settings_terminal_default_shell(),
                field_type: FieldType::OptionalText,
            },
            FieldDescriptor {
                label: t.settings_terminal_scrollback_lines(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_terminal_shell_integration(),
                field_type: FieldType::Bool,
            },
        ],
        SettingsTab::Lsp => vec![
            FieldDescriptor {
                label: t.settings_lsp_enabled(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_lsp_auto_completion(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_lsp_completion_delay(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_lsp_hover_delay(),
                field_type: FieldType::Number,
            },
        ],
        SettingsTab::Logging => vec![
            FieldDescriptor {
                label: t.settings_logging_file_path(),
                field_type: FieldType::OptionalText,
            },
            FieldDescriptor {
                label: t.settings_logging_min_level(),
                field_type: FieldType::Enum,
            },
        ],
        SettingsTab::Vfs => vec![
            FieldDescriptor {
                label: t.settings_vfs_connection_timeout(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_vault_lock_after(),
                field_type: FieldType::Number,
            },
        ],
        SettingsTab::Ai => vec![
            FieldDescriptor {
                label: t.settings_agent_max_tokens(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_agent_reasoning(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_agent_autofold(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_web_backend(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_web_engine(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_web_display(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_web_chrome_path(),
                field_type: FieldType::OptionalText,
            },
            FieldDescriptor {
                label: t.settings_agent_permission_mode(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_agent_auto_reviewer(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_agent_auto_reviewer_model(),
                field_type: FieldType::OptionalText,
            },
            FieldDescriptor {
                label: t.settings_agent_on_limit(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_agent_subagents(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_agent_subagents_model(),
                field_type: FieldType::OptionalText,
            },
            FieldDescriptor {
                label: t.settings_agent_goal_judge(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_agent_goal_judge_model(),
                field_type: FieldType::OptionalText,
            },
            FieldDescriptor {
                label: t.settings_agent_handoff(),
                field_type: FieldType::Enum,
            },
            FieldDescriptor {
                label: t.settings_agent_handoff_model(),
                field_type: FieldType::OptionalText,
            },
            FieldDescriptor {
                label: t.settings_agent_max_agent_messages(),
                field_type: FieldType::Number,
            },
            FieldDescriptor {
                label: t.settings_agent_bell_on_attention(),
                field_type: FieldType::Bool,
            },
            FieldDescriptor {
                label: t.settings_agent_max_terminal_sessions(),
                field_type: FieldType::Number,
            },
        ],
        SettingsTab::Connection => super::connection::connection_fields(),
        SettingsTab::LspServer => super::lsp_server::lsp_server_fields(),
        SettingsTab::Debug => super::debugger::debug_fields(),
        SettingsTab::DebuggerPage => super::debugger::debugger_fields(),
        SettingsTab::Plugins | SettingsTab::Keybindings => vec![],
    }
}

/// Returns the current string value of a field.
pub(super) fn get_field_value(config: &Config, tab: SettingsTab, index: usize) -> String {
    match tab {
        SettingsTab::General => match index {
            0 => bool_str(config.general.vim_mode),
            1 => config.general.theme.clone(),
            2 => i18n::get_language_name(&config.general.language)
                .map(|s| s.to_string())
                .unwrap_or_else(|| config.general.language.clone()),
            3 => format!("{:?}", config.general.icon_mode).to_lowercase(),
            4 => config.general.auto_stack_threshold.to_string(),
            5 => config.general.min_panel_width.to_string(),
            6 => bool_str(config.general.bell_on_operation_complete),
            7 => config.general.resource_monitor_interval.to_string(),
            8 => bool_str(config.general.always_detachable),
            9 => bool_str(config.general.restore_projects),
            10 => bool_str(config.general.report_all_keys),
            11 => bool_str(config.git_log.unicode_graph),
            12..=15 => bool_str(config.menu.shows(HIDEABLE_MENUS[index - MENU_FIELDS])),
            16..=20 => bool_str(
                config
                    .menu
                    .shows_indicator(INDICATORS[index - INDICATOR_FIELDS]),
            ),
            _ => String::new(),
        },
        SettingsTab::Editor => match index {
            0 => config.editor.tab_size.to_string(),
            1 => bool_str(config.editor.word_wrap),
            2 => bool_str(config.editor.auto_indent),
            3 => bool_str(config.editor.auto_close_brackets),
            4 => bool_str(config.editor.show_git_diff),
            5 => bool_str(config.editor.show_blame),
            6 => config.editor.large_file_threshold_mb.to_string(),
            _ => String::new(),
        },
        SettingsTab::FileManager => match index {
            0 => config.file_manager.extended_view_width.to_string(),
            1 => config
                .file_manager
                .content_search_max_file_size_mb
                .to_string(),
            2 => bool_str(config.file_manager.dir_size_in_wide_view),
            3 => config.file_manager.dir_size_budget_ms.to_string(),
            _ => String::new(),
        },
        SettingsTab::Terminal => match index {
            0 => config
                .terminal
                .default_shell
                .clone()
                .unwrap_or_else(|| i18n::t().settings_value_auto().to_string()),
            1 => config.terminal.scrollback_lines.to_string(),
            2 => bool_str(config.terminal.shell_integration),
            _ => String::new(),
        },
        SettingsTab::Lsp => match index {
            0 => bool_str(config.lsp.enabled),
            1 => bool_str(config.lsp.auto_completion),
            2 => config.lsp.completion_delay_ms.to_string(),
            3 => config.lsp.hover_delay_ms.to_string(),
            _ => String::new(),
        },
        SettingsTab::Logging => match index {
            0 => config
                .logging
                .file_path
                .clone()
                .unwrap_or_else(|| i18n::t().settings_value_none().to_string()),
            1 => config.logging.min_level.clone(),
            _ => String::new(),
        },
        SettingsTab::Vfs => match index {
            0 => config.vfs.connection_timeout_secs.to_string(),
            1 => config.vault.lock_after_mins.to_string(),
            _ => String::new(),
        },
        SettingsTab::Ai => match index {
            0 => config.ai.output_limit().map_or_else(
                || i18n::t().settings_value_no_limit().to_string(),
                |n| n.to_string(),
            ),
            1 => config.ai.reasoning.label().to_string(),
            2 => fold_blocks_label(config.ai.fold_blocks),
            3 => config.ai.web.backend.clone(),
            4 => config.ai.web.engine.clone(),
            5 => config.ai.web.display.clone(),
            6 => {
                if config.ai.web.chrome_path.is_empty() {
                    i18n::t().settings_value_auto().to_string()
                } else {
                    config.ai.web.chrome_path.clone()
                }
            }
            AI_PERMISSION_MODE_FIELD => permission_mode_label(config.ai.permission_mode()),
            AI_ON_LIMIT_FIELD => on_limit_label(config.ai.on_limit),
            AI_MAX_AGENT_MESSAGES_FIELD => match config.ai.max_agent_messages {
                0 => i18n::t().settings_value_no_limit().to_string(),
                n => n.to_string(),
            },
            AI_BELL_ON_ATTENTION_FIELD => bool_str(config.ai.bell_on_attention),
            AI_MAX_TERMINAL_SESSIONS_FIELD => config.ai.max_terminal_sessions.to_string(),
            index => match side_field(config, index) {
                Some((side, false)) => side_connection_label(&side.connection),
                Some((side, true)) if side.model.is_empty() => i18n::t()
                    .settings_agent_auto_reviewer_model_default()
                    .to_string(),
                Some((side, true)) => side.model.clone(),
                None => String::new(),
            },
        },
        SettingsTab::Debug => match index {
            super::debugger::NATIVE => config.debug.native.join(", "),
            super::debugger::CONSOLE => super::debugger::console_label(&config.debug.console),
            _ => String::new(),
        },
        // Read from the open page by the modal, not the config alone.
        SettingsTab::Connection | SettingsTab::LspServer | SettingsTab::DebuggerPage => {
            String::new()
        }
        SettingsTab::Plugins | SettingsTab::Keybindings => String::new(),
    }
}

/// A string field's value, or the `(unset)` placeholder when it is empty.
pub(super) fn empty_or(value: &str) -> String {
    if value.is_empty() {
        i18n::t().settings_value_unset().to_string()
    } else {
        value.to_string()
    }
}

/// A comma-separated list as a field takes it (an LSP server's arguments
/// and root markers, the native debuggers), empty items dropped.
pub(super) fn split_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Display label for a provider value: the wire protocol is stored, but the
/// row shows that the endpoint is free-form (base_url picks the real server).
pub(super) fn provider_label(value: &str) -> String {
    match value {
        "anthropic_compatible" | "anthropic" => "Anthropic compatible".to_string(),
        "openai_compatible" | "openai" => "OpenAI compatible".to_string(),
        "claude_code" => "Claude Code".to_string(),
        "codex" => "Codex".to_string(),
        "gemini_cli" => "Gemini CLI".to_string(),
        other => other.to_string(),
    }
}

/// The AI provider values offered in the dropdown, and their labels, sorted by
/// label. `claude_code`, `codex` and `gemini_cli` drive the matching CLI over ACP (they own
/// their own model, endpoint and auth), so they are named after the tool, not
/// "subscription" — the CLI may sign in with a subscription or an API key.
pub(super) const PROVIDER_VALUES: [&str; 5] = [
    "anthropic_compatible",
    "claude_code",
    "codex",
    "gemini_cli",
    "openai_compatible",
];

pub(super) fn bool_str(v: bool) -> String {
    if v {
        "true".to_string()
    } else {
        "false".to_string()
    }
}

/// Toggle a bool field.
pub(super) fn toggle_field(config: &mut Config, tab: SettingsTab, index: usize) {
    match tab {
        SettingsTab::General => match index {
            0 => config.general.vim_mode = !config.general.vim_mode,
            6 => {
                config.general.bell_on_operation_complete =
                    !config.general.bell_on_operation_complete
            }
            8 => config.general.always_detachable = !config.general.always_detachable,
            9 => config.general.restore_projects = !config.general.restore_projects,
            10 => config.general.report_all_keys = !config.general.report_all_keys,
            11 => config.git_log.unicode_graph = !config.git_log.unicode_graph,
            12..=15 => {
                let menu = HIDEABLE_MENUS[index - MENU_FIELDS];
                let shown = config.menu.shows(menu);
                config.menu.set_shown(menu, !shown);
            }
            16..=20 => {
                let indicator = INDICATORS[index - INDICATOR_FIELDS];
                let shown = config.menu.shows_indicator(indicator);
                config.menu.set_indicator_shown(indicator, !shown);
            }
            _ => {}
        },
        SettingsTab::Editor => match index {
            1 => config.editor.word_wrap = !config.editor.word_wrap,
            2 => config.editor.auto_indent = !config.editor.auto_indent,
            3 => config.editor.auto_close_brackets = !config.editor.auto_close_brackets,
            4 => config.editor.show_git_diff = !config.editor.show_git_diff,
            5 => config.editor.show_blame = !config.editor.show_blame,
            _ => {}
        },
        SettingsTab::Lsp => match index {
            0 => config.lsp.enabled = !config.lsp.enabled,
            1 => config.lsp.auto_completion = !config.lsp.auto_completion,
            _ => {}
        },
        SettingsTab::FileManager => {
            if index == 2 {
                config.file_manager.dir_size_in_wide_view =
                    !config.file_manager.dir_size_in_wide_view;
            }
        }
        SettingsTab::Terminal => {
            if index == 2 {
                config.terminal.shell_integration = !config.terminal.shell_integration;
            }
        }
        SettingsTab::Ai if index == AI_BELL_ON_ATTENTION_FIELD => {
            config.ai.bell_on_attention = !config.ai.bell_on_attention;
        }
        _ => {}
    }
}

/// The choices behind an enum field: what to store and what to show.
///
/// Cycling through variants with Left/Right is fine for three of them and
/// unusable for twenty-five themes, so the same list also backs a dropdown.
pub(super) struct EnumOptions {
    /// Values as they are written into the config.
    pub values: Vec<String>,
    /// Labels as they are shown to the user.
    pub labels: Vec<String>,
    /// Index of the value currently held by the config, or `None` when the
    /// config holds something the list does not offer.
    ///
    /// That is not hypothetical: a theme file the user removed leaves its
    /// name in the config, which is not a theme in `all_theme_names()`.
    /// Cycling with Left/Right silently did nothing in that state, because it
    /// looked the current value up by position and found none.
    pub current: Option<usize>,
}

/// Enumerate the choices for an enum field, or `None` if it is not one.
pub(super) fn enum_options(config: &Config, tab: SettingsTab, index: usize) -> Option<EnumOptions> {
    let (values, labels, current_value) = match (tab, index) {
        (SettingsTab::General, 1) => {
            let names: Vec<String> = Theme::all_theme_names();
            (names.clone(), names, config.general.theme.clone())
        }
        (SettingsTab::General, 2) => {
            let langs = i18n::get_language_list();
            (
                langs.iter().map(|(c, _)| c.to_string()).collect(),
                langs.iter().map(|(_, n)| n.to_string()).collect(),
                config.general.language.clone(),
            )
        }
        (SettingsTab::General, 3) => {
            let values: Vec<String> = ["auto", "emoji", "unicode"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            let current = format!("{:?}", config.general.icon_mode).to_lowercase();
            (values.clone(), values, current)
        }
        (SettingsTab::Debug, super::debugger::CONSOLE) => {
            let values = strings(&super::debugger::CONSOLES);
            let labels = values
                .iter()
                .map(|v| super::debugger::console_label(v))
                .collect();
            (values, labels, config.debug.console.clone())
        }
        (SettingsTab::Logging, 1) => {
            let values: Vec<String> = LOG_LEVELS.iter().map(|s| s.to_string()).collect();
            (values.clone(), values, config.logging.min_level.clone())
        }
        (SettingsTab::Ai, 1) => {
            let values: Vec<String> = termide_config::ThinkingLevel::ALL
                .iter()
                .map(|level| level.label().to_string())
                .collect();
            (
                values.clone(),
                values,
                config.ai.reasoning.label().to_string(),
            )
        }
        (SettingsTab::Ai, 2) => {
            let values: Vec<String> = termide_config::FoldBlocks::ALL
                .iter()
                .map(|f| f.label().to_string())
                .collect();
            let labels = termide_config::FoldBlocks::ALL
                .iter()
                .map(|f| fold_blocks_label(*f))
                .collect();
            (values, labels, config.ai.fold_blocks.label().to_string())
        }
        (SettingsTab::Ai, 3) => {
            let values = strings(&termide_config::WEB_BACKENDS);
            (values.clone(), values, config.ai.web.backend.clone())
        }
        (SettingsTab::Ai, 4) => {
            // The shipped engines, plus a user-defined one when it is set.
            let mut values = strings(&termide_config::builtin_web_engines());
            if !values.contains(&config.ai.web.engine) {
                values.push(config.ai.web.engine.clone());
            }
            (values.clone(), values, config.ai.web.engine.clone())
        }
        (SettingsTab::Ai, 5) => {
            let values = strings(&termide_config::WEB_DISPLAYS);
            (values.clone(), values, config.ai.web.display.clone())
        }
        (SettingsTab::Ai, AI_PERMISSION_MODE_FIELD) => {
            let values = strings(&termide_config::permission_modes());
            let labels = values.iter().map(|v| permission_mode_label(v)).collect();
            (values, labels, config.ai.permission_mode().to_string())
        }
        (SettingsTab::Ai, AI_ON_LIMIT_FIELD) => {
            let values: Vec<String> = LimitPolicy::ALL
                .iter()
                .map(|p| p.label().to_string())
                .collect();
            let labels = LimitPolicy::ALL
                .iter()
                .map(|p| on_limit_label(*p))
                .collect();
            (values, labels, config.ai.on_limit.label().to_string())
        }
        (SettingsTab::Ai, index) if AI_SIDE_FIELDS.contains(&index) => {
            let values = side_choices(config, index);
            let labels = values.iter().map(|v| side_connection_label(v)).collect();
            let (side, _) = side_field(config, index)?;
            (values, labels, side.connection.clone())
        }
        _ => return None,
    };

    let current = values.iter().position(|v| *v == current_value);
    Some(EnumOptions {
        values,
        labels,
        current,
    })
}

/// Store the value chosen in the dropdown.
pub(super) fn apply_enum_value(config: &mut Config, tab: SettingsTab, index: usize, value: &str) {
    match (tab, index) {
        (SettingsTab::General, 1) => config.general.theme = value.to_string(),
        (SettingsTab::General, 2) => config.general.language = value.to_string(),
        (SettingsTab::Debug, super::debugger::CONSOLE) => config.debug.console = value.to_string(),
        (SettingsTab::General, 3) => {
            config.general.icon_mode = match value {
                "emoji" => termide_config::IconMode::Emoji,
                "unicode" => termide_config::IconMode::Unicode,
                _ => termide_config::IconMode::Auto,
            }
        }
        (SettingsTab::Logging, 1) => config.logging.min_level = value.to_string(),
        (SettingsTab::Ai, 1) => {
            if let Some(level) = termide_config::ThinkingLevel::parse(value) {
                config.ai.reasoning = level;
            }
        }
        (SettingsTab::Ai, 2) => {
            if let Some(fold) = termide_config::FoldBlocks::ALL
                .into_iter()
                .find(|f| f.label() == value)
            {
                config.ai.fold_blocks = fold;
            }
        }
        (SettingsTab::Ai, 3) => config.ai.web.backend = value.to_string(),
        (SettingsTab::Ai, 4) => config.ai.web.engine = value.to_string(),
        (SettingsTab::Ai, 5) => config.ai.web.display = value.to_string(),
        (SettingsTab::Ai, AI_PERMISSION_MODE_FIELD) => config.ai.set_permission_mode(value),
        (SettingsTab::Ai, AI_ON_LIMIT_FIELD) => {
            if let Some(policy) = LimitPolicy::ALL.into_iter().find(|p| p.label() == value) {
                config.ai.on_limit = policy;
            }
        }
        (SettingsTab::Ai, index) if AI_SIDE_FIELDS.contains(&index) => {
            if let Some(side) = side_field_mut(config, index) {
                side.connection = value.to_string();
            }
        }
        _ => {}
    }
}

/// A fold mode's localized name.
fn fold_blocks_label(fold: termide_config::FoldBlocks) -> String {
    let t = i18n::t();
    match fold {
        termide_config::FoldBlocks::Immediately => t.settings_agent_fold_immediately(),
        termide_config::FoldBlocks::OnFinish => t.settings_agent_fold_on_finish(),
        termide_config::FoldBlocks::Never => t.settings_agent_fold_never(),
    }
    .to_string()
}

/// Step the fold mode to the next (or previous) one, wrapping.
fn cycle_fold_blocks(config: &mut Config, forward: bool) {
    let all = termide_config::FoldBlocks::ALL;
    let pos = all
        .iter()
        .position(|f| *f == config.ai.fold_blocks)
        .unwrap_or(0);
    let len = all.len();
    config.ai.fold_blocks = all[if forward {
        (pos + 1) % len
    } else {
        (pos + len - 1) % len
    }];
}

/// The AI tab's field for what a run stopped by a limit or an outage does.
pub(super) const AI_ON_LIMIT_FIELD: usize = 10;
/// The AI tab's field for how many messages agents pass one another
/// without the user.
pub(super) const AI_MAX_AGENT_MESSAGES_FIELD: usize = 17;
/// The AI tab's field for the bell when a panel waits for the user.
pub(super) const AI_BELL_ON_ATTENTION_FIELD: usize = 18;
/// The AI tab's field for how many terminal sessions an agent session may
/// have open at once.
pub(super) const AI_MAX_TERMINAL_SESSIONS_FIELD: usize = 19;

/// A limit policy's localized name.
fn on_limit_label(policy: LimitPolicy) -> String {
    let t = i18n::t();
    match policy {
        LimitPolicy::Ask => t.settings_agent_on_limit_ask(),
        LimitPolicy::AskElseWait => t.settings_agent_on_limit_ask_else_wait(),
        LimitPolicy::Wait => t.settings_agent_on_limit_wait(),
        LimitPolicy::Stop => t.settings_agent_on_limit_stop(),
    }
    .to_string()
}

/// Step the limit policy to the next (or previous) one, wrapping.
fn cycle_on_limit(config: &mut Config, forward: bool) {
    let all = LimitPolicy::ALL;
    let pos = all
        .iter()
        .position(|p| *p == config.ai.on_limit)
        .unwrap_or(0);
    let len = all.len();
    config.ai.on_limit = all[if forward {
        (pos + 1) % len
    } else {
        (pos + len - 1) % len
    }];
}

/// The AI tab's browser program field.
pub(super) const AI_CHROME_PATH_FIELD: usize = 6;
/// The AI tab's field for the permission mode new sessions start in.
pub(super) const AI_PERMISSION_MODE_FIELD: usize = 7;

/// A permission mode's localized name, as the agent panel's mode picker
/// shows it.
fn permission_mode_label(mode: &str) -> String {
    let t = i18n::t();
    match mode {
        "ask" => t.agent_mode_ask(),
        "plan" => t.agent_mode_plan(),
        "edit" => t.agent_mode_edit(),
        "auto" => t.agent_mode_auto(),
        "all" => t.agent_mode_all(),
        _ => t.agent_mode_configured(),
    }
    .to_string()
}

/// The AI tab's field for the connection whose model reviews in `auto` mode.
pub(super) const AI_AUTO_REVIEWER_FIELD: usize = 8;

/// The AI tab's fields for where subagents run, `[ai.subagents]`.
pub(super) const AI_SUBAGENTS_FIELD: usize = 11;
/// The AI tab's fields for the `/goal` judge's model, `[ai.goal_judge]`.
pub(super) const AI_GOAL_JUDGE_FIELD: usize = 13;
/// The AI tab's fields for the `/handoff` brief's model, `[ai.handoff]`.
pub(super) const AI_HANDOFF_FIELD: usize = 15;

/// The AI tab's side-model connection fields, each followed by the field of
/// the model of that connection.
const AI_SIDE_FIELDS: [usize; 4] = [
    AI_AUTO_REVIEWER_FIELD,
    AI_SUBAGENTS_FIELD,
    AI_GOAL_JUDGE_FIELD,
    AI_HANDOFF_FIELD,
];

/// The side model field `index` of the AI tab edits, and whether it is the
/// model field rather than the connection one.
pub(super) fn side_field(config: &Config, index: usize) -> Option<(&SideModel, bool)> {
    let (connection_field, is_model) = side_field_index(index)?;
    let ai = &config.ai;
    let side = match connection_field {
        AI_AUTO_REVIEWER_FIELD => &ai.auto_reviewer,
        AI_SUBAGENTS_FIELD => &ai.subagents,
        AI_GOAL_JUDGE_FIELD => &ai.goal_judge,
        _ => &ai.handoff,
    };
    Some((side, is_model))
}

/// [`side_field`], to change.
pub(super) fn side_field_mut(config: &mut Config, index: usize) -> Option<&mut SideModel> {
    let (connection_field, _) = side_field_index(index)?;
    let ai = &mut config.ai;
    Some(match connection_field {
        AI_AUTO_REVIEWER_FIELD => &mut ai.auto_reviewer,
        AI_SUBAGENTS_FIELD => &mut ai.subagents,
        AI_GOAL_JUDGE_FIELD => &mut ai.goal_judge,
        _ => &mut ai.handoff,
    })
}

fn side_field_index(index: usize) -> Option<(usize, bool)> {
    if AI_SIDE_FIELDS.contains(&index) {
        Some((index, false))
    } else {
        index
            .checked_sub(1)
            .filter(|field| AI_SIDE_FIELDS.contains(field))
            .map(|field| (field, true))
    }
}

/// What a side model's connection can be: the session's (empty), or any
/// connection — a CLI agent answers through its subscription — save that
/// subagents run only where termide can run them, see
/// [`Connection::runs_subagents`](termide_config::Connection::runs_subagents).
fn side_choices(config: &Config, field: usize) -> Vec<String> {
    let connections = config
        .ai
        .connections
        .iter()
        .filter(|(_, connection)| field != AI_SUBAGENTS_FIELD || connection.runs_subagents())
        .map(|(name, _)| name.clone());
    std::iter::once(String::new()).chain(connections).collect()
}

fn side_connection_label(value: &str) -> String {
    if value.is_empty() {
        i18n::t().settings_agent_auto_reviewer_session().to_string()
    } else {
        value.to_string()
    }
}

fn cycle_side(config: &mut Config, field: usize, forward: bool) {
    let choices = side_choices(config, field);
    if let Some(side) = side_field_mut(config, field) {
        step_value(&mut side.connection, &choices, forward);
    }
}

/// Step the permission mode to the next (or previous) one, wrapping.
fn cycle_permission_mode(config: &mut Config, forward: bool) {
    let modes = termide_config::permission_modes();
    let mut value = config.ai.permission_mode().to_string();
    step_value(&mut value, &strings(&modes), forward);
    config.ai.set_permission_mode(&value);
}

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| value.to_string()).collect()
}

/// Step a string enum field through `options`, wrapping; a value outside
/// the list starts from the first option.
pub(super) fn step_value(value: &mut String, options: &[String], forward: bool) {
    let len = options.len();
    if len == 0 {
        return;
    }
    let next = match options.iter().position(|option| option == value) {
        Some(pos) if forward => (pos + 1) % len,
        Some(pos) => (pos + len - 1) % len,
        None => 0,
    };
    *value = options[next].clone();
}

/// Step the reasoning level new sessions ask for, wrapping.
fn cycle_reasoning(config: &mut Config, forward: bool) {
    let all = termide_config::ThinkingLevel::ALL;
    let pos = all
        .iter()
        .position(|level| *level == config.ai.reasoning)
        .unwrap_or(0);
    let len = all.len();
    config.ai.reasoning = all[if forward {
        (pos + 1) % len
    } else {
        (pos + len - 1) % len
    }];
}

/// Cycle one of the AI tab's web enum fields (3 to 5).
fn cycle_web_field(config: &mut Config, index: usize, forward: bool) {
    let Some(options) = enum_options(config, SettingsTab::Ai, index) else {
        return;
    };
    let field = match index {
        3 => &mut config.ai.web.backend,
        4 => &mut config.ai.web.engine,
        5 => &mut config.ai.web.display,
        _ => return,
    };
    step_value(field, &options.values, forward);
}

/// The model dropdown's value that stands for "type an id by hand" instead
/// of choosing a listed model.
pub(super) const MODEL_TYPE_SENTINEL: &str = "\u{0}type-a-model-id";

/// Cycle an enum field to the next variant.
pub(super) fn cycle_enum_forward(config: &mut Config, tab: SettingsTab, index: usize) {
    match tab {
        // Two choices: either way is the other one.
        SettingsTab::Debug if index == super::debugger::CONSOLE => {
            config.debug.console = if config.debug.console == "panel" {
                "terminal".to_string()
            } else {
                "panel".to_string()
            };
        }
        SettingsTab::General => match index {
            1 => {
                let names = Theme::all_theme_names();
                if let Some(pos) = names.iter().position(|n| n == &config.general.theme) {
                    config.general.theme = names[(pos + 1) % names.len()].clone();
                }
            }
            2 => {
                let langs = i18n::get_language_list();
                if let Some(pos) = langs
                    .iter()
                    .position(|(c, _)| *c == config.general.language)
                {
                    let next = (pos + 1) % langs.len();
                    config.general.language = langs[next].0.to_string();
                }
            }
            3 => {
                config.general.icon_mode = match config.general.icon_mode {
                    termide_config::IconMode::Auto => termide_config::IconMode::Emoji,
                    termide_config::IconMode::Emoji => termide_config::IconMode::Unicode,
                    termide_config::IconMode::Unicode => termide_config::IconMode::Auto,
                }
            }
            _ => {}
        },
        SettingsTab::Logging => {
            if index == 1 {
                config.logging.min_level = step_log_level(&config.logging.min_level, true);
            }
        }
        SettingsTab::Ai => match index {
            1 => cycle_reasoning(config, true),
            2 => cycle_fold_blocks(config, true),
            3..=5 => cycle_web_field(config, index, true),
            AI_PERMISSION_MODE_FIELD => cycle_permission_mode(config, true),
            index if AI_SIDE_FIELDS.contains(&index) => cycle_side(config, index, true),
            AI_ON_LIMIT_FIELD => cycle_on_limit(config, true),
            _ => {}
        },
        _ => {}
    }
}

/// Cycle an enum field to the previous variant.
pub(super) fn cycle_enum_backward(config: &mut Config, tab: SettingsTab, index: usize) {
    match tab {
        // Two choices: either way is the other one.
        SettingsTab::Debug if index == super::debugger::CONSOLE => {
            config.debug.console = if config.debug.console == "panel" {
                "terminal".to_string()
            } else {
                "panel".to_string()
            };
        }
        SettingsTab::General => match index {
            1 => {
                let names = Theme::all_theme_names();
                if let Some(pos) = names.iter().position(|n| n == &config.general.theme) {
                    let prev = if pos == 0 { names.len() - 1 } else { pos - 1 };
                    config.general.theme = names[prev].clone();
                }
            }
            2 => {
                let langs = i18n::get_language_list();
                if let Some(pos) = langs
                    .iter()
                    .position(|(c, _)| *c == config.general.language)
                {
                    let prev = if pos == 0 { langs.len() - 1 } else { pos - 1 };
                    config.general.language = langs[prev].0.to_string();
                }
            }
            3 => {
                config.general.icon_mode = match config.general.icon_mode {
                    termide_config::IconMode::Auto => termide_config::IconMode::Unicode,
                    termide_config::IconMode::Emoji => termide_config::IconMode::Auto,
                    termide_config::IconMode::Unicode => termide_config::IconMode::Emoji,
                }
            }
            _ => {}
        },
        SettingsTab::Logging => {
            if index == 1 {
                config.logging.min_level = step_log_level(&config.logging.min_level, false);
            }
        }
        SettingsTab::Ai => match index {
            1 => cycle_reasoning(config, false),
            2 => cycle_fold_blocks(config, false),
            3..=5 => cycle_web_field(config, index, false),
            AI_PERMISSION_MODE_FIELD => cycle_permission_mode(config, false),
            index if AI_SIDE_FIELDS.contains(&index) => cycle_side(config, index, false),
            AI_ON_LIMIT_FIELD => cycle_on_limit(config, false),
            _ => {}
        },
        _ => {}
    }
}

/// The log levels in the order the field steps through them.
const LOG_LEVELS: [&str; 5] = ["trace", "debug", "info", "warn", "error"];

/// The level one step from `level`, wrapping at either end; an unknown
/// level steps to `info`.
fn step_log_level(level: &str, forward: bool) -> String {
    let Some(at) = LOG_LEVELS.iter().position(|l| *l == level) else {
        return "info".to_string();
    };
    let n = LOG_LEVELS.len();
    let next = if forward {
        (at + 1) % n
    } else {
        (at + n - 1) % n
    };
    LOG_LEVELS[next].to_string()
}

#[cfg(test)]
mod field_index_tests {
    use super::*;

    /// The descriptor list, the value getter and the toggle each match on the
    /// same bare index, in three separate `match` arms. Nothing checks that
    /// they agree, so a field added at the wrong index reads one setting and
    /// writes another. This pins the newest one down end to end.
    #[test]
    fn always_detachable_reads_and_writes_the_same_field() {
        let index = 8;
        let mut config = Config::default();

        let fields = fields_for_tab(SettingsTab::General);
        assert!(matches!(fields[index + 1].field_type, FieldType::Bool));
        assert!(matches!(fields[index].field_type, FieldType::Bool));

        assert!(!config.general.always_detachable);
        assert_eq!(
            get_field_value(&config, SettingsTab::General, index),
            bool_str(false)
        );

        toggle_field(&mut config, SettingsTab::General, index);
        assert!(
            config.general.always_detachable,
            "toggling index {index} must flip always_detachable, not a neighbour"
        );
        assert_eq!(
            get_field_value(&config, SettingsTab::General, index),
            bool_str(true)
        );

        // Neighbours must be untouched by that toggle.
        assert_eq!(
            config.general.resource_monitor_interval,
            Config::default().general.resource_monitor_interval
        );
        assert_eq!(
            config.general.bell_on_operation_complete,
            Config::default().general.bell_on_operation_complete
        );
    }

    /// The same end-to-end pin for the field after it.
    #[test]
    fn restore_projects_reads_and_writes_the_same_field() {
        let index = 9;
        let mut config = Config::default();

        let fields = fields_for_tab(SettingsTab::General);
        assert_eq!(
            fields.len(),
            index + 3 + HIDEABLE_MENUS.len() + INDICATORS.len(),
            "only report_all_keys, unicode_graph, the menus and the indicators follow restore_projects"
        );
        assert!(matches!(fields[index].field_type, FieldType::Bool));

        assert!(config.general.restore_projects, "on by default");
        toggle_field(&mut config, SettingsTab::General, index);
        assert!(!config.general.restore_projects);
        assert_eq!(
            get_field_value(&config, SettingsTab::General, index),
            bool_str(false)
        );
        assert!(
            !config.general.always_detachable,
            "toggling index {index} must not flip always_detachable"
        );
    }

    /// Each menu field shows and hides its own menu of the bar.
    #[test]
    fn the_menu_fields_hide_and_show_their_menus() {
        let fields = fields_for_tab(SettingsTab::General);
        for (offset, menu) in HIDEABLE_MENUS.iter().enumerate() {
            let index = MENU_FIELDS + offset;
            assert!(matches!(fields[index].field_type, FieldType::Bool));
            let mut config = Config::default();
            assert_eq!(
                get_field_value(&config, SettingsTab::General, index),
                bool_str(true)
            );
            toggle_field(&mut config, SettingsTab::General, index);
            assert!(!config.menu.shows(menu), "{menu} hidden");
            assert_eq!(config.menu.bar().len(), 5, "only {menu}");
            toggle_field(&mut config, SettingsTab::General, index);
            assert_eq!(config.menu, Config::default().menu, "{menu} back in place");
        }
    }

    /// And each indicator field its own indicator.
    #[test]
    fn the_indicator_fields_hide_and_show_their_indicators() {
        for (offset, indicator) in INDICATORS.iter().enumerate() {
            let index = INDICATOR_FIELDS + offset;
            let mut config = Config::default();
            toggle_field(&mut config, SettingsTab::General, index);
            assert!(!config.menu.shows_indicator(indicator));
            assert_eq!(config.menu.indicators.len(), INDICATORS.len() - 1);
            assert_eq!(
                get_field_value(&config, SettingsTab::General, index),
                bool_str(false)
            );
            toggle_field(&mut config, SettingsTab::General, index);
            assert_eq!(config.menu, Config::default().menu);
        }
    }

    /// The toggles for keys that had no field: each flips its own setting,
    /// and only it.
    #[test]
    fn the_late_toggles_read_and_write_their_own_settings() {
        type Read = fn(&Config) -> bool;
        let cases: [(SettingsTab, usize, Read); 3] = [
            (SettingsTab::General, 10, |c| c.general.report_all_keys),
            (SettingsTab::General, 11, |c| c.git_log.unicode_graph),
            (SettingsTab::Ai, AI_BELL_ON_ATTENTION_FIELD, |c| {
                c.ai.bell_on_attention
            }),
        ];
        for (tab, index, read) in cases {
            let mut config = Config::default();
            assert!(matches!(
                fields_for_tab(tab)[index].field_type,
                FieldType::Bool
            ));
            let before = read(&config);
            assert_eq!(get_field_value(&config, tab, index), bool_str(before));
            toggle_field(&mut config, tab, index);
            assert_eq!(read(&config), !before, "{tab:?} field {index}");
            assert_eq!(get_field_value(&config, tab, index), bool_str(!before));
            for (_, _, other) in cases.iter().filter(|c| (c.0, c.1) != (tab, index)) {
                assert_eq!(other(&config), other(&Config::default()));
            }
        }
        assert!(matches!(
            fields_for_tab(SettingsTab::Ai)[AI_MAX_TERMINAL_SESSIONS_FIELD].field_type,
            FieldType::Number
        ));
    }

    #[test]
    fn web_fields_read_and_write_their_own_settings() {
        let mut config = Config::default();
        let fields = fields_for_tab(SettingsTab::Ai);
        assert_eq!(
            fields.len(),
            20,
            "the permission mode, its reviewer and model, the limit policy, the side \
             models, the agent message limit, the bell and the terminal session limit \
             follow the web fields"
        );
        assert!(matches!(fields[6].field_type, FieldType::OptionalText));
        assert!(matches!(fields[7].field_type, FieldType::Enum));

        assert_eq!(get_field_value(&config, SettingsTab::Ai, 3), "auto");
        assert_eq!(get_field_value(&config, SettingsTab::Ai, 4), "duckduckgo");
        assert_eq!(get_field_value(&config, SettingsTab::Ai, 5), "headless");
        assert_eq!(get_field_value(&config, SettingsTab::Ai, 6), "(auto)");

        apply_enum_value(&mut config, SettingsTab::Ai, 4, "bing");
        assert_eq!(config.ai.web.engine, "bing");
        cycle_enum_forward(&mut config, SettingsTab::Ai, 3);
        assert_eq!(config.ai.web.backend, "chrome");
        cycle_enum_backward(&mut config, SettingsTab::Ai, 5);
        assert_eq!(config.ai.web.display, "visible");

        // A user-defined engine stays selectable.
        config.ai.web.engine = "intranet".into();
        let options = enum_options(&config, SettingsTab::Ai, 4).unwrap();
        assert_eq!(options.values.last().map(String::as_str), Some("intranet"));
        assert_eq!(options.current, Some(options.values.len() - 1));
    }
}

#[cfg(test)]
mod enum_option_tests {
    use super::*;

    /// Left and Right skipped `trace`, though the list offers it.
    #[test]
    fn the_log_level_steps_through_every_level() {
        let mut level = "error".to_string();
        let mut seen = Vec::new();
        for _ in 0..LOG_LEVELS.len() {
            level = step_log_level(&level, true);
            seen.push(level.clone());
        }
        assert_eq!(seen, ["trace", "debug", "info", "warn", "error"]);
        assert_eq!(step_log_level("trace", false), "error");
        assert_eq!(step_log_level("debug", false), "trace");
    }

    /// Every field declared as an enum must be able to list its choices —
    /// otherwise its dropdown opens empty and the value becomes uneditable
    /// from the UI.
    #[test]
    fn every_enum_field_can_enumerate_its_choices() {
        let config = Config::default();
        let tabs = [
            SettingsTab::General,
            SettingsTab::Editor,
            SettingsTab::FileManager,
            SettingsTab::Terminal,
            SettingsTab::Lsp,
            SettingsTab::Debug,
            SettingsTab::Logging,
            SettingsTab::Vfs,
            SettingsTab::Ai,
        ];

        for tab in tabs {
            for (index, desc) in fields_for_tab(tab).iter().enumerate() {
                if desc.field_type != FieldType::Enum {
                    assert!(
                        enum_options(&config, tab, index).is_none(),
                        "{tab:?} field {index} is not an enum but offers choices"
                    );
                    continue;
                }
                let options = enum_options(&config, tab, index)
                    .unwrap_or_else(|| panic!("{tab:?} field {index} lists no choices"));
                assert!(!options.values.is_empty());
                assert_eq!(options.values.len(), options.labels.len());
                if let Some(current) = options.current {
                    assert!(current < options.values.len());
                }
            }
        }
    }

    #[test]
    fn blocks_fold_immediately_on_finish_or_never() {
        let mut config = Config::default();
        let options = enum_options(&config, SettingsTab::Ai, 2).unwrap();
        assert_eq!(options.values, ["immediately", "on-finish", "never"]);
        assert_eq!(options.current, Some(0));
        assert_eq!(
            get_field_value(&config, SettingsTab::Ai, 2),
            i18n::t().settings_agent_fold_immediately()
        );
        apply_enum_value(&mut config, SettingsTab::Ai, 2, "never");
        assert_eq!(config.ai.fold_blocks, termide_config::FoldBlocks::Never);
        cycle_enum_forward(&mut config, SettingsTab::Ai, 2);
        assert_eq!(
            config.ai.fold_blocks,
            termide_config::FoldBlocks::Immediately
        );
        cycle_enum_backward(&mut config, SettingsTab::Ai, 2);
        assert_eq!(config.ai.fold_blocks, termide_config::FoldBlocks::Never);
    }

    #[test]
    fn the_permission_mode_for_new_sessions_is_chosen_from_the_six() {
        let mut config = Config::default();
        let field = AI_PERMISSION_MODE_FIELD;
        // Auto by default, shown by its localized name.
        assert_eq!(config.ai.permission_mode(), "auto");
        let options = enum_options(&config, SettingsTab::Ai, field).unwrap();
        assert_eq!(
            options.values,
            ["ask", "plan", "edit", "configured", "auto", "all"]
        );
        assert_eq!(options.current, Some(4));
        assert_eq!(
            get_field_value(&config, SettingsTab::Ai, field),
            i18n::t().agent_mode_auto()
        );
        apply_enum_value(&mut config, SettingsTab::Ai, field, "edit");
        assert_eq!(config.ai.permission_mode(), "edit");
        cycle_enum_forward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.permission_mode(), "configured");
        cycle_enum_forward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.permission_mode(), "auto");
        cycle_enum_forward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.permission_mode(), "all");
        cycle_enum_forward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.permission_mode(), "ask");
        cycle_enum_backward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.permission_mode(), "all");
    }

    #[test]
    fn the_limit_policy_cycles_and_reads_back() {
        let mut config = Config::default();
        let field = AI_ON_LIMIT_FIELD;
        assert_eq!(
            fields_for_tab(SettingsTab::Ai)[field].label,
            i18n::t().settings_agent_on_limit()
        );
        assert_eq!(config.ai.on_limit, LimitPolicy::Ask);
        cycle_enum_forward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.on_limit, LimitPolicy::AskElseWait);
        cycle_enum_forward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.on_limit, LimitPolicy::Wait);
        cycle_enum_backward(&mut config, SettingsTab::Ai, field);
        cycle_enum_backward(&mut config, SettingsTab::Ai, field);
        cycle_enum_backward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.on_limit, LimitPolicy::Stop);
        apply_enum_value(&mut config, SettingsTab::Ai, field, "ask_else_wait");
        assert_eq!(config.ai.on_limit, LimitPolicy::AskElseWait);
        apply_enum_value(&mut config, SettingsTab::Ai, field, "wait");
        assert_eq!(config.ai.on_limit, LimitPolicy::Wait);
        let options = enum_options(&config, SettingsTab::Ai, field).unwrap();
        assert_eq!(options.values, ["ask", "ask_else_wait", "wait", "stop"]);
        assert_eq!(options.current, Some(2));
    }

    #[test]
    fn the_auto_reviewer_is_the_session_model_or_a_model_connection() {
        let mut config = Config::default();
        for (name, provider) in [("cloud", "anthropic_compatible"), ("cli", "claude_code")] {
            config.ai.connections.insert(
                name.to_string(),
                termide_config::Connection {
                    provider: provider.to_string(),
                    ..termide_config::Connection::default()
                },
            );
        }
        let field = AI_AUTO_REVIEWER_FIELD;
        let options = enum_options(&config, SettingsTab::Ai, field).unwrap();
        // A CLI agent reviews through its subscription.
        assert_eq!(options.values, ["", "cli", "cloud"]);
        assert_eq!(options.current, Some(0));
        assert_eq!(
            get_field_value(&config, SettingsTab::Ai, field),
            i18n::t().settings_agent_auto_reviewer_session()
        );
        cycle_enum_forward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.auto_reviewer.connection, "cli");
        assert_eq!(get_field_value(&config, SettingsTab::Ai, field), "cli");
        cycle_enum_backward(&mut config, SettingsTab::Ai, field);
        assert_eq!(config.ai.auto_reviewer.connection, "");
        apply_enum_value(&mut config, SettingsTab::Ai, field, "cloud");
        assert_eq!(config.ai.auto_reviewer.connection, "cloud");
        // The model beside it: the connection's own until one is named.
        let model = AI_AUTO_REVIEWER_FIELD + 1;
        assert_eq!(
            get_field_value(&config, SettingsTab::Ai, model),
            i18n::t().settings_agent_auto_reviewer_model_default()
        );
        config.ai.auto_reviewer.model = "haiku".into();
        assert_eq!(get_field_value(&config, SettingsTab::Ai, model), "haiku");
    }

    /// Subagents, the goal judge and the handoff brief each take a connection
    /// and a model of it, as the reviewer does; subagents only where termide
    /// can run them.
    #[test]
    fn the_side_models_take_a_connection_and_a_model() {
        let mut config = Config::default();
        for (name, provider) in [
            ("cloud", "anthropic_compatible"),
            ("cli", "claude_code"),
            ("codex", "codex"),
        ] {
            config.ai.connections.insert(
                name.to_string(),
                termide_config::Connection {
                    provider: provider.to_string(),
                    ..termide_config::Connection::default()
                },
            );
        }
        let options = enum_options(&config, SettingsTab::Ai, AI_SUBAGENTS_FIELD).unwrap();
        assert_eq!(options.values, ["", "cli", "cloud"]);
        let options = enum_options(&config, SettingsTab::Ai, AI_GOAL_JUDGE_FIELD).unwrap();
        assert_eq!(options.values, ["", "cli", "cloud", "codex"]);

        apply_enum_value(&mut config, SettingsTab::Ai, AI_GOAL_JUDGE_FIELD, "cloud");
        assert_eq!(config.ai.goal_judge.connection, "cloud");
        cycle_enum_forward(&mut config, SettingsTab::Ai, AI_HANDOFF_FIELD);
        assert_eq!(config.ai.handoff.connection, "cli");
        assert_eq!(
            get_field_value(&config, SettingsTab::Ai, AI_SUBAGENTS_FIELD),
            i18n::t().settings_agent_auto_reviewer_session()
        );
        let model = AI_HANDOFF_FIELD + 1;
        assert_eq!(
            get_field_value(&config, SettingsTab::Ai, model),
            i18n::t().settings_agent_auto_reviewer_model_default()
        );
        side_field_mut(&mut config, model).unwrap().model = "haiku".into();
        assert_eq!(config.ai.handoff.model, "haiku");
        assert_eq!(get_field_value(&config, SettingsTab::Ai, model), "haiku");
        assert!(config.ai.goal_judge.model.is_empty());
    }

    /// Choosing from the dropdown and cycling with Left/Right must write the
    /// same field, or the two ways of setting a value would disagree.
    #[test]
    fn applying_a_choice_matches_what_the_getter_reports() {
        let mut config = Config::default();
        let options = enum_options(&config, SettingsTab::Logging, 1).unwrap();

        for (index, value) in options.values.iter().enumerate() {
            apply_enum_value(&mut config, SettingsTab::Logging, 1, value);
            let back = enum_options(&config, SettingsTab::Logging, 1).unwrap();
            assert_eq!(back.current, Some(index), "round trip failed for {value}");
            assert_eq!(get_field_value(&config, SettingsTab::Logging, 1), *value);
        }
    }
}

#[cfg(test)]
mod unlisted_value_tests {
    use super::*;

    /// The config may name a theme that is not in the theme list, and the
    /// dropdown must still open on it — marking nothing as current rather than
    /// pointing at an unrelated entry.
    #[test]
    fn a_value_outside_the_list_marks_nothing_as_current() {
        let mut config = Config::default();
        config.general.theme = "no-such-theme".to_string();

        let options = enum_options(&config, SettingsTab::General, 1).unwrap();
        assert!(!options.values.is_empty());
        assert_eq!(options.current, None);

        // Choosing from the list still lands somewhere real.
        let first = options.values[0].clone();
        apply_enum_value(&mut config, SettingsTab::General, 1, &first);
        let after = enum_options(&config, SettingsTab::General, 1).unwrap();
        assert_eq!(after.current, Some(0));
    }
}
