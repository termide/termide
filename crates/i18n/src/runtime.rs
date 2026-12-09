use super::{loader, Translation};
use std::collections::HashMap;

/// Runtime translation implementation that loads from TOML files.
///
/// For non-English languages, also loads the English dictionary as a fallback
/// so that missing keys degrade to English rather than rendering as empty.
pub struct RuntimeTranslation {
    plural_category: fn(usize) -> PluralCategory,
    strings: HashMap<String, String>,
    formats: HashMap<String, String>,
    plurals: HashMap<String, loader::PluralRules>,
    fallback_strings: HashMap<String, String>,
    fallback_formats: HashMap<String, String>,
}

/// The form of a counted word, as CLDR names them; only the ones the
/// dictionaries spell out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluralCategory {
    One,
    Few,
    Other,
}

/// How `lang` picks the form of a counted word.
fn plural_category_for(lang: &str) -> fn(usize) -> PluralCategory {
    match lang {
        "ru" => east_slavic_plural,
        _ => one_other_plural,
    }
}

/// 1 → one, anything else → other: English and most languages here.
fn one_other_plural(count: usize) -> PluralCategory {
    if count == 1 {
        PluralCategory::One
    } else {
        PluralCategory::Other
    }
}

/// Russian: 1, 21, 31… → one; 2–4, 22–24… → few; 5–20, 25–30… → other.
fn east_slavic_plural(count: usize) -> PluralCategory {
    match (count % 10, count % 100) {
        (1, n) if n != 11 => PluralCategory::One,
        (2..=4, n) if !(12..=14).contains(&n) => PluralCategory::Few,
        _ => PluralCategory::Other,
    }
}

impl RuntimeTranslation {
    pub fn new(lang: &str) -> anyhow::Result<Self> {
        let data = loader::load_language(lang)?;
        let (fallback_strings, fallback_formats) = if lang == "en" {
            (HashMap::new(), HashMap::new())
        } else {
            let en = loader::load_language("en")?;
            (en.strings, en.formats)
        };
        Ok(Self {
            plural_category: plural_category_for(lang),
            strings: data.strings,
            formats: data.formats,
            plurals: data.plurals,
            fallback_strings,
            fallback_formats,
        })
    }

    fn get_string(&self, key: &str) -> &str {
        if let Some(s) = self.strings.get(key) {
            return s.as_str();
        }
        if let Some(s) = self.fallback_strings.get(key) {
            log::warn!("Missing translation key: {} (using English fallback)", key);
            return s.as_str();
        }
        log::warn!("Missing translation key: {}", key);
        ""
    }

    fn format(&self, key: &str, args: &[(&str, &str)]) -> String {
        let template = self
            .formats
            .get(key)
            .map(|s| s.as_str())
            .or_else(|| {
                let v = self.fallback_formats.get(key).map(|s| s.as_str());
                if v.is_some() {
                    log::warn!("Missing format key: {} (using English fallback)", key);
                }
                v
            })
            .unwrap_or_else(|| {
                log::warn!("Missing format key: {}", key);
                ""
            });
        let mut result = template.to_string();
        for (placeholder, value) in args {
            let pattern = format!("{{{}}}", placeholder);
            result = result.replace(&pattern, value);
        }
        result
    }

    /// Both paste confirmations take the same slots and pluralize the same
    /// way; only the key differs, so they share one formatter.
    fn format_paste(&self, key: &str, count: usize, names: &str, dest: &str) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            key,
            &[
                ("count", &count.to_string()),
                ("dest", dest),
                ("names", names),
                ("plural", plural),
            ],
        )
    }
}

/// Generates trivial translation methods of the shape
///   fn $name(&self) -> &str { self.get_string(stringify!($name)) }
/// for every comma-separated identifier.
macro_rules! i18n_get_string_methods {
    ($($name:ident),* $(,)?) => {
        $(
            fn $name(&self) -> &str {
                self.get_string(stringify!($name))
            }
        )*
    };
}

impl Translation for RuntimeTranslation {
    fn pluralize(&self, count: usize, key: &str) -> &str {
        if let Some(rules) = self.plurals.get(key) {
            match (self.plural_category)(count) {
                PluralCategory::One => &rules.one,
                PluralCategory::Few => rules.few.as_deref().unwrap_or(&rules.other),
                PluralCategory::Other => &rules.other,
            }
        } else if count == 1 {
            ""
        } else {
            "s"
        }
    }

    // Generate the trivial `fn name(&self) -> &str` wrappers over get_string("name").
    i18n_get_string_methods! {
        agent_input_placeholder,
        agent_input_placeholder_shell,
        agent_info_session,
        agent_info_log,
        agent_info_agent,
        agent_info_provider,
        agent_info_model,
        agent_info_mode,
        agent_info_directory,
        agent_info_created,
        agent_info_last_active,
        agent_info_compactions,
        agent_info_messages,
        agent_info_tokens,
        agent_info_context,
        agent_info_output_cleaned,
        agent_info_spent_by,
        agent_info_by_model,
        agent_info_cache_hits,
        agent_info_thinking,
        agent_spender_main,
        agent_spender_subagent,
        agent_spender_reviewer,
        agent_spender_recall,
        agent_spender_compaction,
        agent_spender_goal_judge,
        agent_spender_handoff,
        agent_spender_tool,
        agent_spender_internal,
        agent_model_unknown,
        agent_info_context_parts,
        agent_info_by_tool,
        menu_ai_usage,
        usage_title,
        usage_scope_session,
        usage_scope_project,
        usage_scope_all,
        usage_period_today,
        usage_period_week,
        usage_period_month,
        usage_period_all,
        usage_hint,
        help_filter_placeholder,
        help_hint,
        usage_sessions,
        usage_by_day,
        usage_by_month,
        usage_by_agent,
        usage_by_project,
        usage_top_sessions,
        usage_nothing,
        usage_agent_unnamed,
        agent_context_system,
        agent_context_tools,
        agent_context_skills,
        agent_context_tool_output,
        agent_context_conversation,
        agent_context_summary,
        agent_context_agent,
        agent_tools_others,
        agent_chip_agent,
        agent_chip_mode,
        agent_chip_reasoning,
        agent_chip_options,
        agent_chip_tools,
        agent_chip_connection,
        agent_chip_model,
        agent_chip_on,
        agent_chip_off,
        agent_banner_connection,
        agent_banner_model,
        agent_banner_tools,
        agent_banner_cwd,
        agent_cwd_title,
        agent_banner_sessions,
        agent_session_search_title,
        agent_session_search_placeholder,
        agent_session_search_empty,
        agent_project_command,
        agent_user_skill,
        agent_hint_loop,
        agent_hint_goal,
        agent_model_request_dropped,
        settings_header_appearance,
        settings_header_input,
        settings_header_layout,
        settings_header_notifications,
        settings_header_performance,
        settings_header_instance,
        settings_header_typing,
        settings_header_display,
        settings_header_search,
        settings_header_general,
        settings_header_timing,
        settings_header_servers,
        settings_header_server,
        settings_header_model,
        settings_header_permissions,
        settings_header_transcript,
        settings_header_web,
        settings_header_connections,
        settings_header_connection,
        settings_value_auto,
        settings_value_none,
        settings_value_unset,
        settings_value_no_limit,
        palette_category_panels,
        palette_category_git,
        palette_category_navigation,
        palette_category_panel_management,
        palette_category_application,
        palette_category_commands,
        palette_category_plugins,
        plugins_title,
        palette_plugins_status,
        palette_plugins_reload,
        plugins_state_ready,
        plugins_state_starting,
        plugins_state_gave_up,
        plugins_state_off,
        plugins_none,
        p4_cmd_edit,
        p4_cmd_revert,
        p4_cmd_diff,
        p4_opened_files,
        p4_sync_workspace,
        p4_login_title,
        p4_open_file_first,
        p4_project_not_in_workspace,
        p4_revert_add_modified,
        p4_revert_add,
        p4_revert_modified,
        p4_revert_edit,
        p4_open_for_add_title,
        p4_open_for_edit_title,
        p4_revert_title,
        p4_default_changelist,
        p4_action_open,
        p4_action_diff,
        p4_submit,
        p4_no_opened_files,
        p4_refresh,
        p4_submitted,
        p4_done,
        p4_submit_default_title,
        p4_change_description,
        p4_not_submitted,
        p4_needs_description,
        p4_no_files_picked,
        p4_status_not_in_depot,
        p4_status_locked,
        command_report_no_output,
        git_operation_cancelled,
        modal_ok,
        panel_help,
        panel_journal,
        panel_operations,
        no_active_operations,
        editor_close_unsaved,
        editor_close_unsaved_question,
        editor_save_and_close,
        editor_close_without_saving,
        editor_stop_editing,
        editor_save_and_view,
        editor_view_without_saving,
        editor_cancel,
        editor_close_external,
        editor_close_external_question,
        editor_title_changed_on_disk,
        editor_remote_changed_question,
        editor_overwrite_disk,
        editor_keep_disk_close,
        editor_reload_into_editor,
        editor_close_conflict,
        editor_close_conflict_question,
        editor_reload_from_disk,
        editor_search_no_matches,
        fm_goto_title,
        fm_goto_prompt,
        connection_cancelled_title,
        connection_error_title,
        db_reconnect,
        db_close_panel,
        connection_timeout_title,
        connection_timeout_message,
        vfs_reconnect,
        vfs_open_local,
        vfs_close_panel,
        vfs_host_key_title,
        vfs_host_key_host,
        vfs_host_key_type,
        vfs_host_key_fingerprint,
        vfs_host_key_remember,
        vfs_host_key_once,
        vfs_host_key_changed_title,
        app_quit_confirm,
        app_quit_title,
        help_global_keys,
        help_file_manager_keys,
        help_editor_keys,
        help_terminal_keys,
        help_desc_menu,
        help_desc_quit,
        help_desc_help,
        help_desc_close_panel,
        help_desc_escape_close,
        help_desc_select,
        help_desc_new_terminal,
        help_desc_home,
        help_desc_end,
        help_desc_page_scroll,
        help_desc_create_file,
        help_desc_create_dir,
        help_desc_copy,
        help_desc_move,
        help_desc_rename,
        help_section_panels,
        help_section_git_status,
        help_section_navigation,
        help_section_git_diff,
        help_section_git_log,
        help_desc_new_file_manager,
        help_desc_new_editor,
        help_desc_new_journal,
        help_desc_open_preferences,
        help_desc_open_projects,
        help_desc_open_git_status,
        help_desc_open_outline,
        help_desc_open_agent,
        help_desc_open_diagnostics,
        help_desc_open_git_log,
        help_desc_toggle_stack,
        help_desc_swap_left,
        help_desc_swap_right,
        help_desc_panel_action_menu,
        panel_action_close,
        panel_action_split,
        panel_action_merge,
        panel_action_move_left,
        panel_action_move_right,
        panel_action_move_up,
        panel_action_move_down,
        help_desc_move_first,
        help_desc_move_last,
        help_desc_resize_smaller,
        help_desc_resize_larger,
        help_desc_toggle_fullscreen_panel,
        help_desc_panel_grow_vertical,
        help_desc_panel_shrink_vertical,
        help_desc_prev_group,
        help_desc_next_group,
        help_desc_prev_panel,
        help_desc_next_panel,
        help_desc_goto_panel,
        help_desc_cycle_project,
        help_desc_goto_project,
        help_desc_save_as,
        help_desc_reload,
        help_desc_duplicate_line,
        help_desc_delete_line,
        help_desc_toggle_comment,
        help_desc_search_next,
        help_desc_search_prev,
        help_desc_replace,
        help_desc_replace_current,
        help_desc_replace_all,
        help_desc_trigger_completion,
        help_desc_show_hover,
        help_desc_goto_definition,
        help_desc_find_references,
        help_desc_rename_symbol,
        help_desc_code_action,
        help_desc_toggle_breakpoint,
        help_desc_start_debug,
        help_desc_clear_breakpoints,
        help_desc_configure_debug,
        help_desc_next_change,
        help_desc_prev_change,
        help_desc_stage_change,
        help_desc_unstage_change,
        help_desc_revert_change,
        help_desc_send_to_agent,
        help_desc_prev_prompt,
        help_desc_next_prompt,
        help_desc_copy_command_output,
        help_desc_fold,
        help_desc_unfold,
        help_desc_fold_all,
        help_desc_unfold_all,
        vim_hint_first_line,
        vim_hint_screen_lines,
        vim_hint_toggle_fold,
        vim_hint_panels,
        vim_hint_whole_line,
        vim_hint_words,
        vim_hint_line_ends,
        vim_hint_chars,
        vim_hint_lines,
        vim_hint_file_lines,
        terminal_no_command_output,
        agent_mention_selection,
        agent_mention_term,
        agent_snippet_no_selection,
        agent_snippet_no_editor,
        agent_snippet_no_terminal,
        agent_snippet_empty_terminal,
        editor_no_change_here,
        editor_no_changes,
        debug_select_title,
        debug_no_native_debugger,
        debug_no_delve,
        debug_setup_title,
        debug_setup_name,
        debug_setup_program,
        debug_setup_build,
        debug_setup_debugger,
        debug_setup_debugger_args,
        debug_setup_no_program,
        debug_breakpoints_cleared,
        debug_session_running,
        debug_panel_title,
        debug_section_stack,
        debug_section_variables,
        debug_section_output,
        debug_status_building,
        debug_status_starting,
        debug_status_running,
        debug_status_ended,
        debug_no_session,
        debug_no_frames,
        debug_hints,
        debug_evaluate_prompt,
        lsp_rename_no_identifier,
        lsp_rename_unsaved_file,
        lsp_rename_no_changes,
        lsp_restart_server,
        lsp_restart_no_server,
        help_desc_delete_generic,
        help_desc_trash,
        help_desc_delete_permanently,
        help_desc_open_bookmark_add,
        help_desc_command_palette,
        help_desc_open_path,
        help_desc_word_nav,
        help_desc_paragraph_nav,
        help_desc_view_file,
        help_desc_edit_file,
        help_desc_toggle_hidden,
        help_desc_open_external,
        help_desc_stage_file,
        help_desc_unstage_file,
        help_desc_scroll_up,
        help_desc_scroll_down,
        help_desc_scroll_top,
        help_desc_scroll_bottom,
        help_desc_move_up,
        help_desc_move_down,
        help_desc_scroll_half_up,
        help_desc_toggle_collapse,
        help_desc_toggle_all_folds,
        help_desc_open_file_editor,
        help_desc_view_commit_diff,
        help_desc_tree_search,
        help_desc_expand_dir,
        help_desc_collapse_dir,
        help_desc_word_select,
        help_desc_paragraph_select,
        help_desc_switch_focus,
        help_desc_open_in_browser,
        help_section_diagnostics,
        help_section_operations,
        help_section_outline,
        help_section_references,
        help_section_image,
        help_section_database,
        help_desc_db_sort,
        help_desc_db_filter,
        help_desc_db_clear_filter,
        help_desc_db_detail,
        help_desc_db_copy_row,
        help_desc_toggle_filter,
        help_desc_pause_resume,
        help_desc_cancel_operation,
        help_desc_navigate,
        help_desc_copy_name,
        help_desc_close_image,
        help_desc_image_zoom,
        help_desc_image_fit,
        help_desc_image_pan,
        help_desc_vim_panel_nav,
        help_section_agent,
        help_desc_agent_send,
        help_desc_agent_newline,
        help_desc_agent_esc,
        help_desc_agent_tab,
        help_desc_agent_mode,
        help_desc_agent_fold_all,
        help_desc_agent_history,
        help_desc_agent_shell,
        help_desc_agent_scroll,
        help_desc_agent_jump,
        help_desc_agent_copy,
        help_desc_agent_save,
        help_desc_agent_chat_fold,
        help_desc_agent_chat_open,
        help_desc_agent_chat_open_external,
        help_desc_agent_rename,
        help_desc_agent_info,
        help_desc_agent_rewind,
        help_desc_agent_fork,
        help_desc_agent_switch,
        help_desc_agent_search_sessions,
        help_desc_agent_new,
        help_desc_agent_delete,
        help_section_viewers,
        help_desc_viewer_toggle,
        help_desc_viewer_search,
        help_desc_viewer_reload,
        help_desc_viewer_copy,
        help_desc_viewer_follow,
        help_desc_viewer_external,
        help_desc_viewer_history,
        status_file_reloaded,
        binary_save_before_text_view,
        panel_close_unsaved_question,
        editor_force_saved,
        editor_nothing_to_copy,
        editor_not_utf8,
        editor_encoding_not_utf8,
        mermaid_flowchart_not_laid_out,
        mermaid_kind_not_rendered,
        mermaid_not_recognized,
        references_none,
        fm_search_no_matches,
        modal_create_file_title,
        modal_create_dir_title,
        modal_save_as_title,
        batch_result_file_copied,
        batch_result_file_moved,
        batch_result_error_copy,
        batch_result_error_move,
        batch_result_copied,
        batch_result_moved,
        menu_projects,
        menu_windows,
        menu_commands,
        menu_commands_add,
        menu_copy_diagram,
        menu_save_diagram_as,
        menu_view_as_diagram,
        menu_save_page_as_markdown,
        viewer_loading,
        status_no_diagram_symbols,
        command_params_title,
        command_params_run,
        command_params_cancel,
        command_confirm_project_title,
        lsp_trust_title,
        command_config_label_command,
        command_config_label_group,
        command_config_label_display_name,
        command_config_label_mode,
        command_config_label_hotkey,
        command_config_project_checkbox,
        command_config_cwd_checkbox,
        command_config_hotkey_invalid,
        command_config_hotkey_conflict,
        command_config_button_create,
        command_config_button_save,
        command_config_button_cancel,
        command_config_mode_terminal,
        command_config_mode_background,
        command_config_mode_report,
        menu_options,
        menu_quit,
        menu_bookmarks,
        menu_ai,
        menu_ai_agents,
        menu_ai_sessions,
        menu_ai_skills,
        menu_ai_prompts,
        menu_ai_new_project,
        menu_ai_new_global,
        ai_create_agent_title,
        ai_create_skill_title,
        ai_create_prompt_title,
        ai_rename_title,
        ai_delete_title,
        ai_name_hint,
        ai_name_invalid,
        ai_name_exists,
        ai_empty,
        ai_delete_location_title,
        ai_sessions_open,
        ai_session_untitled,
        bookmarks_add_bookmark,
        bookmarks_no_bookmarks,
        bookmarks_add_title,
        bookmarks_add_path,
        bookmarks_add_description,
        bookmarks_add_group,
        bookmarks_add_project,
        tools_files,
        tools_terminal,
        tools_editor,
        tools_git_status,
        tools_git_log,
        stash_new,
        stash_include_untracked,
        stash_created,
        stash_changes,
        stash_files,
        stash_more,
        stash_pop,
        stash_apply,
        stash_drop,
        stash_diff,
        git_stash_button,
        tools_journal,
        tools_diagnostics,
        tools_operations,
        tools_outline,
        tools_agent,
        panel_agent,
        agent_rename,
        agent_delete_session,
        agent_fork_session,
        agent_rename_prompt,
        agent_resume,
        agent_no_sessions,
        agent_not_configured,
        agent_change_model,
        agent_change_mode,
        agent_change_reasoning,
        agent_change_option,
        agent_model_prompt,
        agent_model_other,
        agent_models_loading,
        agent_mode_ask,
        agent_mode_plan,
        agent_mode_edit,
        agent_mode_configured,
        agent_mode_auto,
        agent_mode_all,
        agent_perm_note_rules_denied,
        agent_perm_note_plan,
        agent_perm_note_hook_allowed,
        agent_perm_note_hook_denied,
        agent_perm_note_unattended,
        agent_perm_note_user_once,
        agent_perm_note_user_ran,
        agent_perm_note_user_session,
        agent_perm_note_user_project,
        agent_perm_note_user_global,
        agent_perm_note_user_denied,
        agent_perm_note_user_denied_session,
        agent_session_info,
        agent_view_dock,
        agent_view_take_over,
        agent_view_stop,
        agent_perm_allow_once,
        agent_perm_allow_session,
        agent_perm_allow_always,
        agent_perm_allow_always_global,
        agent_perm_deny,
        agent_perm_deny_session,
        agent_perm_scope_title,
        agent_perm_scope_project,
        agent_perm_part_once,
        agent_perm_deny_reason,
        agent_perm_stop,
        agent_question_title,
        agent_question_own_answer,
        agent_question_decline,
        agent_question_submit,
        agent_undo_restore,
        agent_undo_keep,
        agent_rewind_conversation_only,
        agent_rewind_files_only,
        agent_plan_carry_title,
        agent_plan_accept_edits,
        agent_plan_keep,
        agent_handoff_ready_title,
        agent_handoff_save,
        agent_handoff_new_session,
        agent_handoff_dismiss,
        agent_cmd_run_once,
        agent_cmd_run_session,
        agent_cmd_run_always,
        agent_cmd_dont_run,
        agent_cmd_desc_compact,
        agent_cmd_desc_undo,
        agent_cmd_desc_changes,
        agent_review_changes,
        agent_cmd_desc_new,
        agent_cmd_desc_fork,
        agent_cmd_desc_clear,
        agent_cmd_desc_rename,
        agent_cmd_desc_pause,
        agent_cmd_desc_continue,
        agent_cmd_desc_loop,
        agent_cmd_desc_goal,
        agent_cmd_desc_handoff,
        agent_cmd_desc_usage,
        agent_cmd_desc_mcp,
        agent_save_chat,
        agent_export_you,
        agent_export_title,
        agent_notice_chat_empty,
        agent_toolset_buttons_hint,
        agent_hint_mcp,
        agent_notice_mcp_none,
        agent_notice_mcp_usage,
        agent_mcp_status_connecting,
        agent_mcp_status_needs_login,
        agent_cmd_desc_trust,
        agent_hint_trust,
        agent_mcp_status_needs_approval,
        agent_notice_trust_none,
        agent_mcp_status_signing_in,
        agent_cmd_desc_prompt,
        agent_notice_busy,
        agent_error_busy,
        agent_error_stopped,
        agent_error_unsupported,
        agent_cache_loss_switch,
        agent_cache_loss_resend,
        agent_cache_loss_cancel,
        agent_notice_no_log_to_name,
        agent_strip_pause,
        agent_strip_after_step,
        agent_strip_paused,
        agent_strip_terminal,
        agent_strip_idle,
        agent_strip_checklist,
        agent_strip_ended,
        agent_notice_no_parent_panel,
        agent_hop_limit_header,
        agent_hop_limit_allow_description,
        agent_hop_limit_stop,
        agent_hop_limit_stop_description,
        agent_unfinished_delegates_title,
        agent_strip_left_unfinished,
        agent_strip_checking,
        agent_notice_nothing_to_pause,
        agent_notice_already_running,
        agent_notice_nothing_to_continue,
        agent_unfinished_title,
        agent_unfinished_continue,
        agent_unfinished_drop,
        agent_unfinished_later,
        agent_unfinished_back_to_back,
        agent_run_cut_off,
        agent_run_cancelled,
        agent_close_confirm_working,
        agent_notice_loop_stopped,
        agent_notice_loop_stopped_by_agent,
        agent_notice_loop_checking,
        agent_notice_loop_met,
        agent_notice_loop_unreachable,
        agent_notice_loop_usage,
        agent_notice_goal_stopped,
        agent_notice_empty_cut_off_retry,
        agent_notice_empty_cut_off_stopped,
        agent_notice_malformed_call_retry,
        agent_notice_reasoning_budget_retry,
        agent_notice_reasoning_budget_stopped,
        agent_notice_goal_usage,
        agent_notice_goal_working,
        agent_state_queued,
        agent_state_sent,
        agent_notice_goal_checking,
        agent_notice_handoff_preparing,
        agent_notice_stopping,
        agent_notice_restarted_after_stop,
        agent_notice_goal_stopped_failed,
        agent_notice_compacting,
        agent_failure_transient,
        agent_failure_rate_limited,
        agent_failure_quota,
        agent_failure_auth,
        agent_failure_bad_request,
        agent_failure_context,
        agent_failure_agent_died,
        agent_failure_unknown,
        agent_failure_retry_now,
        agent_failure_other_connection,
        agent_failure_keep_trying,
        agent_failure_restart,
        agent_failure_compact,
        agent_failure_stop,
        agent_failure_auth_hint,
        agent_failure_auth_key_hint,
        agent_parked_strip,
        agent_parked_title,
        agent_parked_give_up,
        agent_parked_keep_waiting,
        agent_notice_agent_restarting,
        agent_notice_retrying,
        agent_notice_unanswered_retry,
        agent_notice_retry_cancelled,
        agent_notice_no_model_choices,
        agent_notice_plan_no_request,
        agent_notice_nothing_to_open,
        agent_notice_nothing_to_undo,
        agent_notice_fork_no_session,
        agent_notice_nothing_to_rollback,
        agent_notice_rewound,
        agent_notice_command_running,
        agent_notice_command_dropped,
        agent_notice_bang_unavailable,
        agent_notice_bang_running,
        agent_notice_bang_dropped,
        agent_notice_bang_failed,
        agent_notice_bang_done,
        agent_notice_bang_stopped,
        agent_suggest_title,
        agent_suggest_by_agent,
        agent_suggest_run,
        agent_suggest_edit,
        agent_suggest_copy,
        agent_suggest_dismiss,
        agent_suggest_goal_title,
        agent_suggest_loop_title,
        agent_suggest_start_by_agent,
        agent_suggest_start,
        agent_suggest_dont_start,
        agent_suggest_loop_back_to_back,
        agent_suggest_denied_plan,
        agent_suggest_denied_rule,
        agent_notice_clipboard_failed,
        agent_notice_goal_reached,
        agent_notice_session_released,
        agent_notice_goal_impossible,
        agent_autorun_loop,
        agent_notice_looping,
        agent_change_agent,
        agent_prompts,
        agent_no_prompts,
        agent_thinking,
        time_unit_secs,
        time_unit_mins,
        time_unit_hours,
        time_unit_days,
        agent_unit_tok_per_sec,
        agent_tool_shell,
        agent_pick_connection,
        agent_connection_after_run,
        agent_connection_stop_run,
        agent_delete_this_session,
        agent_fork_this_session,
        agent_notice_model_pending,
        agent_queued,
        agent_toolset_title,
        agent_toolset_prompt,
        agent_toolset_builtin,
        agent_toolset_skills,
        agent_toolset_note_refused,
        agent_toolset_note_new_session,
        agent_toolset_note_returning,
        agent_tool_read,
        agent_tool_write,
        agent_tool_edit,
        agent_edit_loose_match,
        agent_tool_fetch,
        agent_tool_web_search,
        agent_tool_recall,
        agent_tool_skill,
        agent_tool_start_session,
        agent_tool_checklist,
        agent_tool_jobs,
        agent_tool_jobs_stop,
        agent_tool_start_session_fork,
        agent_tool_terminals,
        agent_tool_terminals_read,
        agent_tool_terminals_send,
        agent_tool_terminals_screen,
        agent_tool_terminals_interrupt,
        agent_tool_terminals_close,
        agent_tool_mcp,
        agent_tool_question,
        agent_tool_suggest,
        agent_tool_suggest_goal,
        agent_tool_suggest_loop,
        agent_tool_send_message,
        agent_tool_sessions,
        agent_tool_send_question,
        agent_tool_send_reply,
        agent_tool_send_info,
        agent_tool_debug_start,
        agent_tool_debug_set_breakpoint,
        agent_tool_debug_clear_breakpoint,
        agent_tool_debug_continue,
        agent_tool_debug_step_over,
        agent_tool_debug_step_in,
        agent_tool_debug_step_out,
        agent_tool_debug_pause,
        agent_tool_debug_stop,
        agent_tool_debug_evaluate,
        agent_tool_debug_frame,
        agent_tool_debug_state,
        agent_peer_reply,
        agent_peer_question,
        agent_peer_info,
        agent_peer_task,
        agent_peer_fork,
        agent_slash_kind_builtin,
        agent_slash_kind_template,
        agent_slash_kind_script,
        agent_slash_kind_skill,
        settings_tab_agent,
        settings_agent_provider,
        settings_agent_base_url,
        settings_agent_model,
        settings_agent_api_key_env,
        settings_agent_api_key,
        settings_api_key_stored,
        settings_api_key_not_stored,
        settings_api_key_enter,
        settings_api_key_replace,
        settings_api_key_remove,
        settings_api_key_move_env,
        settings_api_key_env_misuse,
        settings_agent_context_window,
        settings_agent_max_tokens,
        settings_agent_reasoning,
        settings_agent_autofold,
        settings_agent_fold_immediately,
        settings_agent_fold_on_finish,
        settings_agent_fold_never,
        settings_agent_permission_mode,
        settings_agent_auto_reviewer,
        settings_agent_auto_reviewer_session,
        settings_agent_auto_reviewer_model,
        settings_agent_auto_reviewer_model_default,
        settings_agent_subagents,
        settings_agent_subagents_model,
        settings_agent_goal_judge,
        settings_agent_goal_judge_model,
        settings_agent_handoff,
        settings_agent_handoff_model,
        settings_agent_on_limit,
        settings_agent_on_limit_ask,
        settings_agent_on_limit_ask_else_wait,
        settings_agent_on_limit_wait,
        settings_agent_on_limit_stop,
        settings_agent_max_agent_messages,
        settings_agent_bell_on_attention,
        settings_agent_max_terminal_sessions,
        settings_ai_add_connection,
        settings_ai_delete_connection,
        settings_ai_connection_back,
        settings_ai_model_auto,
        settings_ai_reasoning_auto,
        settings_ai_connection_hint_claude_code,
        settings_ai_connection_hint_codex,
        settings_ai_connection_hint_gemini_cli,
        settings_ai_connection_name,
        settings_ai_connection_default,
        settings_ai_connection_subagents,
        settings_ai_connection_subagents_own,
        settings_ai_connection_reviewer,
        settings_ai_connection_context_limit,
        settings_ai_connection_max_requests,
        settings_ai_connection_reasoning_budget,
        settings_ai_connection_attribution,
        settings_ai_connection_name_taken,
        settings_web_backend,
        menu_ai_show_browser,
        menu_ai_hide_browser,
        settings_web_engine,
        settings_web_display,
        settings_web_chrome_path,
        tools_open,
        tools_open_prompt,
        options_help,
        git_action_diff,
        git_action_revert,
        git_action_close,
        git_action_init,
        git_action_commit,
        git_action_push,
        git_action_pull,
        git_revert_confirm,
        git_file_properties_title,
        git_props_path,
        git_props_status,
        git_props_size,
        git_props_diff,
        git_props_deleted,
        git_action_edit,
        git_operation_timed_out,
        preferences_themes,
        preferences_language,
        preferences_edit,
        settings_tab_keybindings,
        settings_title,
        settings_kb_global,
        settings_kb_editor,
        settings_kb_file_manager,
        settings_kb_git_status,
        settings_kb_git_diff,
        settings_kb_git_log,
        settings_kb_terminal,
        settings_kb_database,
        settings_kb_viewer,
        settings_btn_cancel,
        settings_general_resource_interval,
        settings_editor_large_file_threshold,
        settings_fm_content_search_max_size,
        settings_fm_dir_size_in_wide_view,
        settings_fm_dir_size_budget_ms,
        settings_terminal_default_shell,
        settings_terminal_scrollback_lines,
        settings_terminal_shell_integration,
        settings_lsp_add_server,
        settings_lsp_delete_server,
        settings_lsp_server_language,
        settings_lsp_server_command,
        settings_lsp_server_args,
        settings_lsp_server_root_markers,
        settings_lsp_server_language_taken,
        settings_logging_min_level,
        settings_vfs_connection_timeout,
        projects_new,
        projects_delete_title,
        projects_delete_sessions_question,
        projects_delete_with_sessions,
        projects_delete_keep_sessions,
        project_created,
        projects_close_title,
        projects_close_warning,
        projects_already_current,
        projects_move,
        projects_copy,
        projects_switch,
        projects_move_title,
        projects_transfer_busy,
        detach_instance,
        detach_not_detached_instance,
        detach_failed,
        settings_general_always_detachable,
        settings_general_restore_projects,
        settings_general_report_all_keys,
        settings_general_unicode_git_graph,
        help_desc_detach_instance,
        directory_picker_create,
        directory_picker_move,
        directory_picker_select,
        directory_picker_cancel,
        directory_picker_new_folder,
        directory_picker_name_empty,
        directory_picker_name_invalid,
        directory_picker_not_empty,
        directory_switcher_title,
        directory_switcher_no_paths,
        directory_switcher_unsupported,
        directory_switcher_process_running,
        settings_kb_hint_bindings,
        settings_kb_hint_capturing,
        settings_kb_hint_capturing_replace,
        projects_title,
        time_just_now,
        status_dir,
        status_file,
        status_mod,
        status_owner,
        status_size,
        status_selected,
        status_tab_modal_title,
        status_plain_text,
        ui_yes,
        ui_no,
        ui_ok,
        ui_cancel,
        ui_continue,
        ui_close,
        ui_hint_separator,
        checkbox_executable,
        checkbox_create_symlink,
        checkbox_relative_symlink,
        size_bytes,
        size_kilobytes,
        size_megabytes,
        size_gigabytes,
        file_info_path,
        file_info_target,
        file_info_size,
        file_info_owner,
        file_info_group,
        file_info_created,
        file_info_modified,
        file_info_calculating,
        file_info_git,
        file_info_git_ignored,
        file_info_follow_symlink,
        perm_permissions,
        perm_owner,
        perm_group,
        perm_others,
        file_type_directory,
        file_type_file,
        progress_delete_title,
        progress_copy_title,
        progress_move_title,
        conflict_directory_title,
        conflict_file_title,
        conflict_overwrite,
        conflict_skip,
        conflict_rename,
        conflict_overwrite_all,
        conflict_skip_all,
        conflict_rename_all,
        status_config_saved,
        op_type_copy_upload,
        op_type_copy_download,
        op_type_move_upload,
        op_type_move_download,
        op_type_rename,
        op_type_command,
        op_type_scanning,
        modal_confirm_title,
        modal_input_title,
        ui_filter_label,
        command_palette_no_commands,
        fm_searching,
        editor_untitled,
        modal_error_title,
        fm_archive_read_only,
        fm_cut_local_only,
        help_desc_pack,
        op_type_pack,
        modal_pack_title,
        fm_pack_local_only,
        help_desc_unpack,
        op_type_unpack,
        op_type_trash,
        modal_unpack_title,
        fm_unpack_local_only,
        fm_search_local_only,
        fm_unpack_no_archive,
        help_desc_select_group,
        help_desc_unselect_group,
        help_desc_invert_selection,
        modal_select_group_title,
        modal_unselect_group_title,
        fm_select_mask_prompt,
        op_error_password_required,
        op_error_wrong_password,
        op_error_no_space,
        op_error_permission_denied,
        op_error_not_found,
        op_error_already_exists,
        op_error_archive,
        path_field_recent,
        path_field_mount,
        pack_format_label,
        pack_compression_label,
        pack_level_store,
        pack_level_fast,
        pack_level_normal,
        pack_level_best,
        modal_archive_password_title,
        settings_vault_lock_after,
        vault_password_title,
        vault_save_checkbox,
        vault_unlock_title,
        vault_unlock_prompt,
        vault_unlock_wrong,
        vault_create_title,
        vault_create_prompt,
        vault_create_repeat,
        vault_create_mismatch,
        vault_saved,
        vault_locked,
        vault_target_ssh_key,
        palette_lock_vault,
        vault_move_bookmark_password,
        vault_api_key_saved,
        vault_api_key_removed,
        status_vfs_resolving_link,
        status_resolving_destination,
        status_vfs_loading,
        status_vfs_connected,
        status_vfs_cancelled,
        git_no_repo,
        git_branch_detached,
        git_refreshed,
        git_status_loading,
        git_staged_header,
        git_unstaged_header,
        git_stage_all_btn,
        git_unstage_all_btn,
        git_revert_all_btn,
        git_log_btn,
        git_log_loading,
        git_checkout_btn,
        git_revert_all_confirm,
        git_no_remote_url,
        git_diff_staged_marker,
        git_diff_stale,
        git_diff_nothing_chosen,
        git_diff_nothing_to_undo,
        git_diff_edited_by_both,
        git_diff_reject_all_confirm,
        git_pushing,
        busy_committing,
        busy_stashing,
        busy_applying_stash,
        busy_dropping_stash,
        busy_renaming_stash,
        busy_listing_stashes,
        busy_staging,
        busy_unstaging,
        busy_reverting,
        busy_switching_branch,
        busy_preparing_debug,
        busy_discarding,
        busy_restoring,
        busy_keeping,
        busy_rejecting,
        busy_reading_commit,
        busy_reading_file,
        busy_listing_sessions,
        busy_replacing,
        busy_stopping_plugins,
        busy_opening_vault,
        git_pulling,
        git_commit_author,
        git_commit_date,
        git_commit_message,
        git_commit_files,
        git_commit_files_modified,
        git_commit_files_added,
        git_commit_files_deleted,
        git_commit_lines,
        outline_title,
        outline_no_symbols,
        diagnostics_title,
        diagnostics_no_items,
        diagnostics_filter_all,
        diagnostics_filter_errors,
        diagnostics_filter_ew,
        terminal_kill_confirm,
        operation_cancel_confirm,
        replace_done_title,
        replace_no_files_selected,
        replace_already_running,
        panel_image,
        resource_cpu_top_title,
        resource_ram_top_title,
        resource_disk_title,
        resource_loading,
        resource_disk_free,
        resource_disk_used,
        resource_disk_total,
        resource_disk_type,
        resource_count,
        resource_net_title,        help_desc_new_project,
        help_desc_save,
        help_desc_undo,
        help_desc_redo,
        help_desc_search,
        help_desc_search_content,
        help_desc_search_replace,
        help_desc_toggle_hex,
        help_desc_select_all,
        help_desc_refresh,
        help_desc_go_parent,
        help_desc_go_home_dir,
        help_desc_switch_directory,
        help_desc_go_to_path,
        help_desc_edit_copy,
        help_desc_edit_cut,
        help_desc_edit_paste,
        help_desc_view_diff,
        help_desc_revert,
        help_desc_scroll_half_down,
        help_desc_toggle_stage,
        help_desc_discard_hunk,
        help_desc_undo_discard,
        help_desc_select_lines,
        help_desc_prev_hunk,
        help_desc_next_hunk,
        help_desc_keep_all,
        help_desc_reject_all,
        settings_tab_general,
        settings_tab_editor,
        settings_tab_file_manager,
        settings_tab_terminal,
        settings_tab_lsp,
        settings_tab_debug,
        settings_header_debuggers,
        settings_header_debugger,
        settings_debug_native,
        settings_debug_console,
        settings_debug_console_terminal,
        settings_debug_console_panel,
        settings_debugger_command,
        settings_debugger_args,
        settings_debugger_reset,
        settings_global_only,
        settings_tab_plugins,
        settings_header_plugins,
        settings_plugin_mode_on,
        settings_plugin_mode_opt_in,
        settings_plugin_mode_off,
        settings_plugin_follow,
        settings_plugin_on,
        settings_plugin_off,
        settings_plugin_blocked,
        settings_debugger_no_defaults,
        settings_debugger_bad_args,
        settings_tab_logging,
        settings_tab_vfs,
        settings_btn_reset,
        settings_storage_global,
        settings_storage_project,
        settings_btn_reset_to_global,
        settings_btn_close,
        settings_btn_discard,
        settings_btn_move_to_global,
        settings_confirm_reset_global,
        settings_confirm_reset_project,
        settings_confirm_leave_project,
        settings_general_vim_mode,
        settings_general_theme,
        settings_general_language,
        settings_general_icon_mode,
        settings_general_auto_stack_threshold,
        settings_general_min_panel_width,
        settings_general_bell,
        settings_editor_tab_size,
        settings_editor_word_wrap,
        settings_editor_auto_indent,
        settings_editor_auto_close_brackets,
        settings_editor_show_git_diff,
        settings_editor_show_blame,
        settings_fm_extended_view_width,
        settings_lsp_enabled,
        settings_lsp_auto_completion,
        settings_lsp_completion_delay,
        settings_lsp_hover_delay,
        settings_logging_file_path,
        calendar_mon,
        calendar_tue,
        calendar_wed,
        calendar_thu,
        calendar_fri,
        calendar_sat,
        calendar_sun,
        calendar_january,
        calendar_february,
        calendar_march,
        calendar_april,
        calendar_may,
        calendar_june,
        calendar_july,
        calendar_august,
        calendar_september,
        calendar_october,
        calendar_november,
        calendar_december,
        db_connecting,
        db_loading,
        db_no_tables,
        db_no_table,
        db_no_database,
        db_select_table,
        db_select_database,
        db_rows_empty,
        db_total_unknown,
        db_copied,
        db_copied_cell,
        db_edit_needs_primary_key,
        db_edit_save,
        db_edit_null_checkbox,
        db_edit_null_value,
        db_edit_saved,
        db_edit_row_gone,
        db_copied_row,
        db_copy_tsv,
        db_copy_json,
        db_copy_insert,
        csv_loading,
        csv_sorting,
        csv_copied_cell,
        csv_copied_row,
        csv_menu_copy_row,
        csv_menu_change_delimiter,
        csv_menu_toggle_header,
        db_filter_title,
        db_filter_apply,
        db_filter_clear,
        db_filter_cancel,
        status_view,
        status_view_text,
        status_view_rendered,
        status_view_table,
        status_edit,
        status_highlight,
        status_tab,
        status_eol,
        status_encoding,
        status_pos,
        status_offset,
        status_sel,
        status_line,
        status_type,
        status_delimiter,
        status_header,
        status_row,
        status_zoom,
        status_zoom_fit,
        find_bar_title_find,
        find_bar_title_search,
        find_bar_title_replace,
        find_bar_label_mask,
        find_bar_label_find,
        find_bar_label_replace,
        find_bar_label_text,
        find_bar_replace,
        find_bar_replace_all,
        find_bar_prev,
        find_bar_next,
        find_bar_select_all,
        find_bar_files,
        rename_pattern_new_name,
        rename_pattern_title,
        editor_goto_line_title,
        op_cancelled_title,
        op_delete_copied,
        op_keep_copied,
        op_upload_cancelled_title,
        bookmarks_delete_group_confirm,
        bookmarks_delete_confirm,
        bookmarks_error_title,
        bookmarks_path_empty,
        editor_save_before_preview,
        editor_save_before_hex,
        editor_nothing_to_cut,
        binary_search_too_large,
        image_no_graphics_reply,
        image_loading,
        op_cancelled,
        op_file_uploaded,
        op_partial_deleted,
        op_directory_deleted,
        lsp_code_action_no_changes,
        git_file_staged,
        git_file_unstaged,
        git_file_reverted,
        git_stash_created_msg,
        git_stash_renamed,
        layout_cannot_toggle_stacking,
        layout_cannot_move_panel,
        fv_no_active_panel,
        fv_no_fm_for_remote,
        op_activity_copying,
        op_activity_moving,
        op_activity_deleting,
        op_activity_trashing,
        op_activity_downloading,
        op_activity_uploading,
        op_activity_packing,
        op_activity_unpacking,
        op_activity_renaming,
        op_worker_panicked,
        fm_trash_local_only,
        remote_no_connection,
    }

    fn agent_permission_run_fmt(&self, tool: &str) -> String {
        self.format("agent_permission_run_fmt", &[("tool", tool)])
    }

    fn agent_open_artifact_fmt(&self, kind: &str) -> String {
        self.format("agent_open_artifact_fmt", &[("kind", kind)])
    }

    fn agent_delete_confirm_fmt(&self, label: &str) -> String {
        self.format("agent_delete_confirm_fmt", &[("label", label)])
    }

    fn agent_fork_confirm_fmt(&self, label: &str) -> String {
        self.format("agent_fork_confirm_fmt", &[("label", label)])
    }

    fn agent_notice_cannot_fork_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_fork_fmt", &[("error", error)])
    }

    fn agent_undo_confirm_fmt(&self, changed: &str) -> String {
        self.format("agent_undo_confirm_fmt", &[("changed", changed)])
    }

    fn agent_hop_limit_question_fmt(&self, count: usize) -> String {
        self.format(
            "agent_hop_limit_question_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_hop_limit_allow_fmt(&self, count: usize) -> String {
        self.format(
            "agent_hop_limit_allow_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_undo_changed_files_fmt(&self, count: usize, files: &str) -> String {
        self.format(
            "agent_undo_changed_files_fmt",
            &[("count", &count.to_string()), ("files", files)],
        )
    }

    fn agent_command_run_title_fmt(&self, name: &str, path: &str) -> String {
        self.format(
            "agent_command_run_title_fmt",
            &[("name", name), ("path", path)],
        )
    }

    fn agent_notice_cannot_continue_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_continue_fmt", &[("error", error)])
    }

    fn agent_failure_wait_until_fmt(&self, time: &str) -> String {
        self.format("agent_failure_wait_until_fmt", &[("time", time)])
    }

    fn agent_failure_resets_fmt(&self, time: &str, left: &str) -> String {
        self.format(
            "agent_failure_resets_fmt",
            &[("time", time), ("left", left)],
        )
    }

    fn agent_failure_reset_passed_fmt(&self, time: &str) -> String {
        self.format("agent_failure_reset_passed_fmt", &[("time", time)])
    }

    fn agent_parked_given_up_fmt(&self, agent: &str) -> String {
        self.format("agent_parked_given_up_fmt", &[("agent", agent)])
    }

    fn agent_failure_auto_retry_fmt(&self, time: &str, left: &str) -> String {
        self.format(
            "agent_failure_auto_retry_fmt",
            &[("time", time), ("left", left)],
        )
    }

    fn agent_notice_retry_waiting_fmt(&self, time: &str) -> String {
        self.format("agent_notice_retry_waiting_fmt", &[("time", time)])
    }

    fn agent_notice_cannot_retry_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_retry_fmt", &[("error", error)])
    }

    fn agent_state_retry_at_fmt(&self, reason: &str, time: &str, left: &str) -> String {
        self.format(
            "agent_state_retry_at_fmt",
            &[("reason", reason), ("time", time), ("left", left)],
        )
    }

    fn agent_notice_cannot_start_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_start_fmt", &[("error", error)])
    }

    fn agent_input_placeholder_delegate_fmt(&self, agent: &str, task: &str) -> String {
        self.format(
            "agent_input_placeholder_delegate_fmt",
            &[("agent", agent), ("task", task)],
        )
    }

    fn agent_notice_taken_over_fmt(&self, agent: &str) -> String {
        self.format("agent_notice_taken_over_fmt", &[("agent", agent)])
    }

    fn agent_stop_task_confirm_fmt(&self, agent: &str) -> String {
        self.format("agent_stop_task_confirm_fmt", &[("agent", agent)])
    }

    fn agent_stop_command_confirm_fmt(&self, command: &str) -> String {
        self.format("agent_stop_command_confirm_fmt", &[("command", command)])
    }

    fn agent_close_terminal_confirm_fmt(&self, name: &str) -> String {
        self.format("agent_close_terminal_confirm_fmt", &[("name", name)])
    }

    fn agent_notice_delegates_running_fmt(&self, count: usize) -> String {
        self.format(
            "agent_notice_delegates_running_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_close_confirm_delegates_fmt(&self, count: usize) -> String {
        self.format(
            "agent_close_confirm_delegates_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_take_over_confirm_fmt(&self, agent: &str) -> String {
        self.format("agent_take_over_confirm_fmt", &[("agent", agent)])
    }

    fn agent_peer_from_panel_fmt(&self, agent: &str, panel: &str) -> String {
        self.format(
            "agent_peer_from_panel_fmt",
            &[("agent", agent), ("panel", panel)],
        )
    }

    fn agent_notice_cannot_check_goal_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_check_goal_fmt", &[("error", error)])
    }

    fn agent_notice_cannot_handoff_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_handoff_fmt", &[("error", error)])
    }

    fn agent_notice_cannot_write_handoff_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_write_handoff_fmt", &[("error", error)])
    }

    fn agent_notice_compaction_failed_fmt(&self, error: &str) -> String {
        self.format("agent_notice_compaction_failed_fmt", &[("error", error)])
    }

    fn agent_notice_goal_check_retry_fmt(&self, error: &str, wait: &str) -> String {
        self.format(
            "agent_notice_goal_check_retry_fmt",
            &[("error", error), ("wait", wait)],
        )
    }

    fn agent_notice_goal_check_paused_fmt(&self, error: &str) -> String {
        self.format("agent_notice_goal_check_paused_fmt", &[("error", error)])
    }

    fn agent_notice_handoff_failed_fmt(&self, error: &str) -> String {
        self.format("agent_notice_handoff_failed_fmt", &[("error", error)])
    }

    fn agent_notice_thinking_loop_retry_fmt(&self, count: usize) -> String {
        self.format(
            "agent_notice_thinking_loop_retry_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_notice_thinking_loop_stopped_fmt(&self, thoughts: &str) -> String {
        self.format(
            "agent_notice_thinking_loop_stopped_fmt",
            &[("thoughts", thoughts)],
        )
    }

    fn agent_notice_model_list_unavailable_fmt(&self, error: &str) -> String {
        self.format(
            "agent_notice_model_list_unavailable_fmt",
            &[("error", error)],
        )
    }

    fn agent_notice_mcp_error_fmt(&self, source: &str, error: &str) -> String {
        self.format(
            "agent_notice_mcp_error_fmt",
            &[("source", source), ("error", error)],
        )
    }

    fn agent_notice_connection_fmt(&self, name: &str) -> String {
        self.format("agent_notice_connection_fmt", &[("name", name)])
    }
    fn agent_notice_connection_next_step_fmt(&self, name: &str) -> String {
        self.format("agent_notice_connection_next_step_fmt", &[("name", name)])
    }
    fn agent_notice_connection_after_run_fmt(&self, name: &str) -> String {
        self.format("agent_notice_connection_after_run_fmt", &[("name", name)])
    }
    fn agent_failure_auth_cli_fmt(&self, agent: &str, command: &str) -> String {
        self.format(
            "agent_failure_auth_cli_fmt",
            &[("agent", agent), ("command", command)],
        )
    }

    fn agent_connection_when_title_fmt(&self, name: &str) -> String {
        self.format("agent_connection_when_title_fmt", &[("name", name)])
    }

    fn agent_cache_loss_fmt(&self, name: &str) -> String {
        self.format("agent_cache_loss_fmt", &[("name", name)])
    }

    fn agent_cache_loss_resend_tokens_fmt(&self, tokens: &str) -> String {
        self.format("agent_cache_loss_resend_tokens_fmt", &[("tokens", tokens)])
    }

    fn agent_queued_ahead_fmt(&self, ahead: usize) -> String {
        self.format("agent_queued_ahead_fmt", &[("ahead", &ahead.to_string())])
    }

    fn agent_notice_no_connection_fmt(&self, name: &str) -> String {
        self.format("agent_notice_no_connection_fmt", &[("name", name)])
    }

    fn agent_toolset_mcp_fmt(&self, server: &str) -> String {
        self.format("agent_toolset_mcp_fmt", &[("server", server)])
    }

    fn agent_notice_mcp_reconnected_fmt(&self, source: &str, count: usize) -> String {
        self.format(
            "agent_notice_mcp_reconnected_fmt",
            &[("source", source), ("count", &count.to_string())],
        )
    }

    fn agent_notice_mcp_tools_on_fmt(&self, source: &str, on: usize, count: usize) -> String {
        self.format(
            "agent_notice_mcp_tools_on_fmt",
            &[
                ("source", source),
                ("on", &on.to_string()),
                ("count", &count.to_string()),
            ],
        )
    }

    fn agent_notice_toolset_changed_fmt(&self, off: &str, on: &str) -> String {
        self.format(
            "agent_notice_toolset_changed_fmt",
            &[("off", off), ("on", on)],
        )
    }

    fn agent_notice_mcp_connected_fmt(&self, source: &str, count: usize) -> String {
        self.format(
            "agent_notice_mcp_connected_fmt",
            &[("source", source), ("count", &count.to_string())],
        )
    }

    fn agent_mcp_status_ready_fmt(&self, count: usize) -> String {
        self.format(
            "agent_mcp_status_ready_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_mcp_status_failed_fmt(&self, error: &str) -> String {
        self.format("agent_mcp_status_failed_fmt", &[("error", error)])
    }

    fn agent_notice_mcp_status_fmt(&self, source: &str, status: &str) -> String {
        self.format(
            "agent_notice_mcp_status_fmt",
            &[("source", source), ("status", status)],
        )
    }

    fn agent_notice_mcp_reload_fmt(&self, started: &str, removed: &str, kept: &str) -> String {
        self.format(
            "agent_notice_mcp_reload_fmt",
            &[("started", started), ("removed", removed), ("kept", kept)],
        )
    }

    fn agent_notice_mcp_needs_login_fmt(&self, source: &str) -> String {
        self.format("agent_notice_mcp_needs_login_fmt", &[("source", source)])
    }

    fn agent_notice_mcp_login_started_fmt(&self, source: &str, url: &str) -> String {
        self.format(
            "agent_notice_mcp_login_started_fmt",
            &[("source", source), ("url", url)],
        )
    }

    fn palette_plugins_restart_fmt(&self, name: &str) -> String {
        self.format("palette_plugins_restart_fmt", &[("name", name)])
    }

    fn plugins_reloaded_fmt(&self, count: usize) -> String {
        self.format("plugins_reloaded_fmt", &[("count", &count.to_string())])
    }

    fn command_confirm_project_fmt(&self, name: &str, command: &str) -> String {
        self.format(
            "command_confirm_project_fmt",
            &[("name", name), ("command", command)],
        )
    }

    fn lsp_trust_fmt(&self, server: &str, root: &str) -> String {
        self.format("lsp_trust_fmt", &[("server", server), ("root", root)])
    }

    fn agent_notice_trusted_fmt(&self, name: &str) -> String {
        self.format("agent_notice_trusted_fmt", &[("name", name)])
    }

    fn agent_notice_trust_unknown_fmt(&self, name: &str) -> String {
        self.format("agent_notice_trust_unknown_fmt", &[("name", name)])
    }

    fn agent_notice_mcp_needs_approval_fmt(&self, source: &str, launch: &str) -> String {
        self.format(
            "agent_notice_mcp_needs_approval_fmt",
            &[("source", source), ("launch", launch)],
        )
    }

    fn agent_notice_hook_needs_approval_fmt(&self, name: &str, launch: &str) -> String {
        self.format(
            "agent_notice_hook_needs_approval_fmt",
            &[("name", name), ("launch", launch)],
        )
    }

    fn agent_notice_mcp_gone_fmt(&self, source: &str) -> String {
        self.format("agent_notice_mcp_gone_fmt", &[("source", source)])
    }

    fn agent_notice_mcp_updated_fmt(&self, source: &str, count: usize) -> String {
        self.format(
            "agent_notice_mcp_updated_fmt",
            &[("source", source), ("count", &count.to_string())],
        )
    }

    fn agent_notice_mcp_logout_fmt(&self, source: &str) -> String {
        self.format("agent_notice_mcp_logout_fmt", &[("source", source)])
    }

    fn agent_notice_mcp_no_login_fmt(&self, source: &str) -> String {
        self.format("agent_notice_mcp_no_login_fmt", &[("source", source)])
    }

    fn agent_notice_no_agent_fmt(&self, name: &str) -> String {
        self.format("agent_notice_no_agent_fmt", &[("name", name)])
    }

    fn agent_notice_agent_fmt(&self, name: &str) -> String {
        self.format("agent_notice_agent_fmt", &[("name", name)])
    }

    fn agent_notice_agent_next_step_fmt(&self, name: &str) -> String {
        self.format("agent_notice_agent_next_step_fmt", &[("name", name)])
    }

    fn agent_notice_agent_after_run_fmt(&self, name: &str) -> String {
        self.format("agent_notice_agent_after_run_fmt", &[("name", name)])
    }

    fn agent_plan_clean_mode_fmt(&self, mode: &str) -> String {
        self.format("agent_plan_clean_mode_fmt", &[("mode", mode)])
    }

    fn agent_plan_mode_fmt(&self, mode: &str) -> String {
        self.format("agent_plan_mode_fmt", &[("mode", mode)])
    }

    fn agent_notice_cannot_switch_agent_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_switch_agent_fmt", &[("error", error)])
    }

    fn agent_notice_cannot_switch_model_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_switch_model_fmt", &[("error", error)])
    }

    fn agent_notice_cannot_change_reasoning_fmt(&self, error: &str) -> String {
        self.format(
            "agent_notice_cannot_change_reasoning_fmt",
            &[("error", error)],
        )
    }

    fn agent_notice_reasoning_fmt(&self, level: &str) -> String {
        self.format("agent_notice_reasoning_fmt", &[("level", level)])
    }

    fn agent_notice_option_fmt(&self, name: &str, value: &str) -> String {
        self.format(
            "agent_notice_option_fmt",
            &[("name", name), ("value", value)],
        )
    }

    fn agent_notice_cannot_set_option_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_set_option_fmt", &[("error", error)])
    }

    fn agent_notice_model_fmt(&self, id: &str) -> String {
        self.format("agent_notice_model_fmt", &[("id", id)])
    }

    fn agent_notice_model_next_step_fmt(&self, id: &str) -> String {
        self.format("agent_notice_model_next_step_fmt", &[("id", id)])
    }

    fn agent_notice_reasoning_next_step_fmt(&self, level: &str) -> String {
        self.format("agent_notice_reasoning_next_step_fmt", &[("level", level)])
    }

    fn agent_notice_cannot_open_session_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_open_session_fmt", &[("error", error)])
    }

    fn agent_notice_cannot_open_block_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_open_block_fmt", &[("error", error)])
    }

    fn agent_notice_cannot_undo_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_undo_fmt", &[("error", error)])
    }

    fn agent_notice_cannot_write_prompt_fmt(&self, error: &str) -> String {
        self.format("agent_notice_cannot_write_prompt_fmt", &[("error", error)])
    }

    fn agent_notice_retry_fmt(
        &self,
        attempt: usize,
        max: usize,
        delay_ms: u64,
        error: &str,
    ) -> String {
        self.format(
            "agent_notice_retry_fmt",
            &[
                ("attempt", &attempt.to_string()),
                ("max", &max.to_string()),
                ("delay_ms", &delay_ms.to_string()),
                ("error", error),
            ],
        )
    }

    fn agent_notice_compacted_fmt(&self, tokens: u64, kept: usize) -> String {
        self.format(
            "agent_notice_compacted_fmt",
            &[("tokens", &tokens.to_string()), ("kept", &kept.to_string())],
        )
    }

    fn agent_notice_compacted_summary_fmt(&self, tokens: u64) -> String {
        self.format(
            "agent_notice_compacted_summary_fmt",
            &[("tokens", &tokens.to_string())],
        )
    }

    fn agent_notice_fitted_fmt(&self, before: u64, after: u64) -> String {
        self.format(
            "agent_notice_fitted_fmt",
            &[
                ("before", &before.to_string()),
                ("after", &after.to_string()),
            ],
        )
    }

    fn agent_notice_handoff_written_fmt(&self, path: &str) -> String {
        self.format("agent_notice_handoff_written_fmt", &[("path", path)])
    }

    fn agent_notice_no_command_fmt(&self, name: &str, available: &str) -> String {
        self.format(
            "agent_notice_no_command_fmt",
            &[("name", name), ("available", available)],
        )
    }

    fn agent_notice_slash_shadowed_fmt(&self, name: &str, runs: &str, hidden: &str) -> String {
        self.format(
            "agent_notice_slash_shadowed_fmt",
            &[("name", name), ("runs", runs), ("hidden", hidden)],
        )
    }

    fn agent_notice_slash_skill_hint_fmt(&self, name: &str) -> String {
        self.format("agent_notice_slash_skill_hint_fmt", &[("name", name)])
    }

    fn agent_notice_unknown_key_fmt(&self, file: &str, key: &str) -> String {
        self.format(
            "agent_notice_unknown_key_fmt",
            &[("file", file), ("key", key)],
        )
    }

    fn agent_notice_unknown_tool_text_fmt(&self, file: &str) -> String {
        self.format("agent_notice_unknown_tool_text_fmt", &[("file", file)])
    }
    fn agent_notice_unknown_tool_name_fmt(&self, file: &str, name: &str) -> String {
        self.format(
            "agent_notice_unknown_tool_name_fmt",
            &[("file", file), ("name", name)],
        )
    }

    fn agent_notice_empty_tool_text_fmt(&self, file: &str) -> String {
        self.format("agent_notice_empty_tool_text_fmt", &[("file", file)])
    }

    fn agent_notice_loop_stopped_max_fmt(&self, count: usize) -> String {
        self.format(
            "agent_notice_loop_stopped_max_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_notice_goal_idle_paused_fmt(&self, count: usize) -> String {
        self.format(
            "agent_notice_goal_idle_paused_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_notice_session_held_fmt(&self, pid: &str) -> String {
        self.format("agent_notice_session_held_fmt", &[("pid", pid)])
    }

    fn agent_notice_goal_waiting_fmt(&self, reason: &str) -> String {
        self.format("agent_notice_goal_waiting_fmt", &[("reason", reason)])
    }

    fn agent_notice_looping_every_fmt(&self, interval: &str) -> String {
        self.format("agent_notice_looping_every_fmt", &[("interval", interval)])
    }

    fn agent_unfinished_run_cut_fmt(&self, age: &str) -> String {
        self.format("agent_unfinished_run_cut_fmt", &[("age", age)])
    }

    fn agent_unfinished_run_paused_fmt(&self, age: &str) -> String {
        self.format("agent_unfinished_run_paused_fmt", &[("age", age)])
    }

    fn agent_unfinished_goal_fmt(&self, goal: &str, turn: usize) -> String {
        self.format(
            "agent_unfinished_goal_fmt",
            &[("goal", goal), ("turn", &turn.to_string())],
        )
    }

    fn agent_unfinished_loop_fmt(
        &self,
        interval: &str,
        prompt: &str,
        turn: usize,
        max: usize,
    ) -> String {
        self.format(
            "agent_unfinished_loop_fmt",
            &[
                ("interval", interval),
                ("prompt", prompt),
                ("turn", &turn.to_string()),
                ("max", &max.to_string()),
            ],
        )
    }

    fn agent_restored_report_fmt(&self, agent: &str, text: &str) -> String {
        self.format(
            "agent_restored_report_fmt",
            &[("agent", agent), ("text", text)],
        )
    }

    fn agent_restored_failed_fmt(&self, agent: &str, text: &str) -> String {
        self.format(
            "agent_restored_failed_fmt",
            &[("agent", agent), ("text", text)],
        )
    }

    fn agent_carry_failed_fmt(&self, agents: &str) -> String {
        self.format("agent_carry_failed_fmt", &[("agents", agents)])
    }

    fn agent_unfinished_delegate_fmt(&self, agent: &str, task: &str) -> String {
        self.format(
            "agent_unfinished_delegate_fmt",
            &[("agent", agent), ("task", task)],
        )
    }

    fn agent_notice_held_messages_fmt(&self, count: usize) -> String {
        self.format(
            "agent_notice_held_messages_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_strip_pause_held_fmt(&self, count: usize) -> String {
        self.format(
            "agent_strip_pause_held_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn agent_strip_retry_at_fmt(&self, time: &str, left: &str) -> String {
        self.format(
            "agent_strip_retry_at_fmt",
            &[("time", time), ("left", left)],
        )
    }

    fn agent_strip_next_fmt(&self, wait: &str) -> String {
        self.format("agent_strip_next_fmt", &[("wait", wait)])
    }

    fn agent_unfinished_loop_due_fmt(&self, wait: &str) -> String {
        self.format("agent_unfinished_loop_due_fmt", &[("wait", wait)])
    }

    fn agent_unfinished_loop_until_fmt(&self, condition: &str) -> String {
        self.format(
            "agent_unfinished_loop_until_fmt",
            &[("condition", condition)],
        )
    }

    fn agent_notice_loop_met_reason_fmt(&self, reason: &str) -> String {
        self.format("agent_notice_loop_met_reason_fmt", &[("reason", reason)])
    }

    fn agent_notice_loop_unreachable_reason_fmt(&self, reason: &str) -> String {
        self.format(
            "agent_notice_loop_unreachable_reason_fmt",
            &[("reason", reason)],
        )
    }

    fn agent_notice_loop_check_failed_fmt(&self, error: &str) -> String {
        self.format("agent_notice_loop_check_failed_fmt", &[("error", error)])
    }

    fn agent_notice_goal_reached_reason_fmt(&self, reason: &str) -> String {
        self.format(
            "agent_notice_goal_reached_reason_fmt",
            &[("reason", reason)],
        )
    }

    fn agent_autorun_loop_every_fmt(&self, interval: &str) -> String {
        self.format("agent_autorun_loop_every_fmt", &[("interval", interval)])
    }

    fn agent_notice_goal_impossible_reason_fmt(&self, reason: &str) -> String {
        self.format(
            "agent_notice_goal_impossible_reason_fmt",
            &[("reason", reason)],
        )
    }

    fn agent_notice_command_denied_fmt(&self, name: &str) -> String {
        self.format("agent_notice_command_denied_fmt", &[("name", name)])
    }

    fn agent_notice_rolled_back_fmt(&self, count: usize, plural: &str) -> String {
        self.format(
            "agent_notice_rolled_back_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn agent_notice_files_restored_fmt(&self, count: usize, plural: &str) -> String {
        self.format(
            "agent_notice_files_restored_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn agent_rewind_confirm_fmt(&self, message: &str, changed: &str) -> String {
        self.format(
            "agent_rewind_confirm_fmt",
            &[("message", message), ("changed", changed)],
        )
    }

    fn agent_notice_undid_fmt(&self, count: usize, plural: &str) -> String {
        self.format(
            "agent_notice_undid_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn db_status_connecting_fmt(&self, label: &str) -> String {
        self.format("db_status_connecting_fmt", &[("label", label)])
    }

    fn db_status_failed_fmt(&self, label: &str, error: &str) -> String {
        self.format(
            "db_status_failed_fmt",
            &[("label", label), ("error", error)],
        )
    }

    fn db_rows_range_fmt(&self, start: u64, end: u64) -> String {
        self.format(
            "db_rows_range_fmt",
            &[("start", &start.to_string()), ("end", &end.to_string())],
        )
    }

    fn db_total_fmt(&self, total: i64) -> String {
        self.format("db_total_fmt", &[("total", &total.to_string())])
    }

    fn db_edit_failed_fmt(&self, error: &str) -> String {
        self.format("db_edit_failed_fmt", &[("error", error)])
    }

    fn db_sort_fmt(&self, column: &str, arrow: &str) -> String {
        self.format("db_sort_fmt", &[("column", column), ("arrow", arrow)])
    }

    fn db_filter_count_fmt(&self, count: usize) -> String {
        self.format("db_filter_count_fmt", &[("count", &count.to_string())])
    }

    fn db_connection_failed_fmt(&self, error: &str) -> String {
        self.format("db_connection_failed_fmt", &[("error", error)])
    }

    fn db_auth_failed_fmt(&self, error: &str) -> String {
        self.format("db_auth_failed_fmt", &[("error", error)])
    }

    fn command_run_label_fmt(&self, name: &str) -> String {
        self.format("command_run_label_fmt", &[("name", name)])
    }

    fn db_row_title_fmt(&self, table: &str) -> String {
        self.format("db_row_title_fmt", &[("table", table)])
    }

    fn fm_paste_confirm(&self, count: usize, names: &str, dest: &str) -> String {
        self.format_paste("fm_paste_confirm", count, names, dest)
    }

    fn fm_paste_move_confirm(&self, count: usize, names: &str, dest: &str) -> String {
        self.format_paste("fm_paste_move_confirm", count, names, dest)
    }

    fn fm_copy_into_itself(&self, name: &str) -> String {
        self.format("fm_copy_into_itself", &[("name", name)])
    }

    fn editor_file_opened(&self, filename: &str) -> String {
        self.format("editor_file_opened", &[("filename", filename)])
    }

    fn editor_modified_on_disk_fmt(&self, reload: &str, save_as: &str) -> String {
        self.format(
            "editor_modified_on_disk_fmt",
            &[("reload", reload), ("save_as", save_as)],
        )
    }

    fn editor_search_match_info(&self, current: usize, total: usize) -> String {
        self.format(
            "editor_search_match_info",
            &[
                ("current", &current.to_string()),
                ("total", &total.to_string()),
            ],
        )
    }

    fn editor_deletion_marker(&self, count: usize) -> String {
        let plural = self.pluralize(count, "line");
        self.format(
            "editor_deletion_marker",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    // LSP help descriptions
    fn lsp_rename_result(&self, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "lsp_rename_result_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    // Navigation help descriptions (static keys)
    // Git Diff help descriptions (static keys)
    // Git Log help descriptions (static keys)
    // Additional help descriptions (missing entries audit)
    fn status_file_created(&self, name: &str) -> String {
        self.format("status_file_created", &[("name", name)])
    }

    fn status_dir_created(&self, name: &str) -> String {
        self.format("status_dir_created", &[("name", name)])
    }

    fn directory_picker_exists(&self, name: &str) -> String {
        self.format("directory_picker_exists", &[("name", name)])
    }

    fn fm_pack_prompt(&self, name: &str) -> String {
        self.format("fm_pack_prompt", &[("name", name)])
    }

    fn fm_pack_prompt_multiple(&self, count: usize) -> String {
        self.format("fm_pack_prompt_multiple", &[("count", &count.to_string())])
    }

    fn fm_pack_unknown_format(&self, name: &str) -> String {
        self.format("fm_pack_unknown_format", &[("name", name)])
    }

    fn fm_pack_exists(&self, name: &str) -> String {
        self.format("fm_pack_exists", &[("name", name)])
    }

    fn fm_unpack_prompt(&self, name: &str) -> String {
        self.format("fm_unpack_prompt", &[("name", name)])
    }

    fn fm_unpack_prompt_multiple(&self, count: usize) -> String {
        self.format(
            "fm_unpack_prompt_multiple",
            &[("count", &count.to_string())],
        )
    }

    fn fm_unpack_not_empty(&self, dir: &str) -> String {
        self.format("fm_unpack_not_empty", &[("dir", dir)])
    }

    fn op_unpack_failed(&self, name: &str, error: &str) -> String {
        self.format("op_unpack_failed", &[("name", name), ("error", error)])
    }

    fn op_pack_failed(&self, name: &str, error: &str) -> String {
        self.format("op_pack_failed", &[("name", name), ("error", error)])
    }

    fn vfs_host_key_unknown(&self, host: &str) -> String {
        self.format("vfs_host_key_unknown", &[("host", host)])
    }

    fn vfs_host_key_changed(&self, host: &str, location: &str) -> String {
        self.format(
            "vfs_host_key_changed",
            &[("host", host), ("location", location)],
        )
    }

    fn vfs_host_key_changed_session(&self, host: &str) -> String {
        self.format("vfs_host_key_changed_session", &[("host", host)])
    }

    fn vfs_host_key_revoked(&self, host: &str, location: &str) -> String {
        self.format(
            "vfs_host_key_revoked",
            &[("host", host), ("location", location)],
        )
    }

    fn vfs_host_key_strict(&self, host: &str, fingerprint: &str) -> String {
        self.format(
            "vfs_host_key_strict",
            &[("host", host), ("fingerprint", fingerprint)],
        )
    }

    fn fm_archive_password_prompt(&self, name: &str) -> String {
        self.format("fm_archive_password_prompt", &[("name", name)])
    }

    fn fm_archive_password_wrong(&self, name: &str) -> String {
        self.format("fm_archive_password_wrong", &[("name", name)])
    }

    fn vault_password_prompt(&self, target: &str) -> String {
        self.format("vault_password_prompt", &[("target", target)])
    }

    fn vault_stored_refused(&self, target: &str) -> String {
        self.format("vault_stored_refused", &[("target", target)])
    }

    fn vault_password_refused(&self, target: &str) -> String {
        self.format("vault_password_refused", &[("target", target)])
    }

    fn vault_error(&self, error: &str) -> String {
        self.format("vault_error", &[("error", error)])
    }

    fn vault_api_key_not_moved(&self, from: &str, to: &str) -> String {
        self.format("vault_api_key_not_moved", &[("from", from), ("to", to)])
    }

    fn git_username_prompt(&self, target: &str) -> String {
        self.format("git_username_prompt", &[("target", target)])
    }

    fn status_vfs_connecting(&self, host: &str) -> String {
        self.format("status_vfs_connecting", &[("host", host)])
    }

    fn status_vfs_opening(&self, name: &str) -> String {
        self.format("status_vfs_opening", &[("name", name)])
    }

    fn status_item_count(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "status_item_count",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn status_file_saved(&self, name: &str) -> String {
        self.format("status_file_saved", &[("name", name)])
    }

    fn status_diagram_copied(&self, lines: usize) -> String {
        self.format("status_diagram_copied", &[("lines", &lines.to_string())])
    }

    fn terminal_command_output_copied(&self, lines: usize) -> String {
        self.format(
            "terminal_command_output_copied",
            &[("lines", &lines.to_string())],
        )
    }

    fn editor_folded_lines(&self, lines: usize) -> String {
        let plural = self.pluralize(lines, "line");
        self.format(
            "editor_folded_lines",
            &[("lines", &lines.to_string()), ("plural", plural)],
        )
    }

    fn status_error_save(&self, error: &str) -> String {
        self.format("status_error_save", &[("error", error)])
    }

    fn binary_open_failed_fmt(&self, error: &str) -> String {
        self.format("binary_open_failed_fmt", &[("error", error)])
    }

    fn open_failed_fmt(&self, error: &str) -> String {
        self.format("open_failed_fmt", &[("error", error)])
    }

    fn editor_force_save_failed_fmt(&self, error: &str) -> String {
        self.format("editor_force_save_failed_fmt", &[("error", error)])
    }

    fn editor_clipboard_error_fmt(&self, error: &str) -> String {
        self.format("editor_clipboard_error_fmt", &[("error", error)])
    }

    fn editor_replace_failed_fmt(&self, error: &str) -> String {
        self.format("editor_replace_failed_fmt", &[("error", error)])
    }

    fn status_copied_fmt(&self, text: &str) -> String {
        self.format("status_copied_fmt", &[("text", text)])
    }

    fn editor_copied_fmt(&self, preview: &str, count: usize) -> String {
        let plural = self.pluralize(count, "char");
        self.format(
            "editor_copied_fmt",
            &[
                ("preview", preview),
                ("count", &count.to_string()),
                ("plural", plural),
            ],
        )
    }

    fn status_error_reload(&self, error: &str) -> String {
        self.format("status_error_reload", &[("error", error)])
    }

    fn status_error_open_file(&self, name: &str, error: &str) -> String {
        self.format(
            "status_error_open_file",
            &[("name", name), ("error", error)],
        )
    }

    fn status_opening_external(&self, name: &str) -> String {
        self.format("status_opening_external", &[("name", name)])
    }

    fn modal_copy_single_title(&self, name: &str) -> String {
        self.format("modal_copy_single_title", &[("name", name)])
    }

    fn modal_copy_multiple_title(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "modal_copy_multiple_title",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn modal_move_single_title(&self, name: &str) -> String {
        self.format("modal_move_single_title", &[("name", name)])
    }

    fn modal_move_multiple_title(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "modal_move_multiple_title",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn modal_delete_single_title(&self, name: &str) -> String {
        self.format("modal_delete_single_title", &[("name", name)])
    }

    fn modal_delete_multiple_title(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "modal_delete_multiple_title",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn modal_trash_single_title(&self, name: &str) -> String {
        self.format("modal_trash_single_title", &[("name", name)])
    }

    fn modal_trash_multiple_title(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "modal_trash_multiple_title",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn batch_result_skipped_fmt(&self, count: usize) -> String {
        self.format("batch_result_skipped_fmt", &[("count", &count.to_string())])
    }

    fn batch_result_errors_fmt(&self, count: usize) -> String {
        self.format("batch_result_errors_fmt", &[("count", &count.to_string())])
    }

    fn git_init_success(&self, path: &str) -> String {
        self.format("git_init_success", &[("path", path)])
    }

    fn agent_more_lines_above(&self, count: usize) -> String {
        self.format("agent_more_lines_above", &[("count", &count.to_string())])
    }

    fn agent_more_lines(&self, count: usize) -> String {
        self.format("agent_more_lines", &[("count", &count.to_string())])
    }

    fn agent_state_queued_more(&self, count: usize) -> String {
        self.format("agent_state_queued_more", &[("count", &count.to_string())])
    }

    fn agent_paste_placeholder_fmt(&self, n: usize, what: &str) -> String {
        self.format(
            "agent_paste_placeholder_fmt",
            &[("n", &n.to_string()), ("what", what)],
        )
    }

    fn agent_paste_lines_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "line");
        self.format(
            "agent_paste_lines_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn agent_paste_chars_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "char");
        self.format(
            "agent_paste_chars_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn agent_snippet_selection_fmt(&self, place: &str) -> String {
        self.format("agent_snippet_selection_fmt", &[("where", place)])
    }

    fn agent_snippet_terminal_fmt(&self, title: &str, lines: &str) -> String {
        self.format(
            "agent_snippet_terminal_fmt",
            &[("title", title), ("lines", lines)],
        )
    }

    fn agent_paste_image_fmt(&self, width: u32, height: u32) -> String {
        self.format(
            "agent_paste_image_fmt",
            &[
                ("width", &width.to_string()),
                ("height", &height.to_string()),
            ],
        )
    }

    fn agent_project_command_fmt(&self, description: &str) -> String {
        self.format("agent_project_command_fmt", &[("description", description)])
    }

    fn agent_user_skill_fmt(&self, description: &str) -> String {
        self.format("agent_user_skill_fmt", &[("description", description)])
    }

    fn agent_running_command_fmt(&self, name: &str) -> String {
        self.format("agent_running_command_fmt", &[("name", name)])
    }

    fn agent_notice_bang_running_cmd_fmt(&self, command: &str) -> String {
        self.format("agent_notice_bang_running_cmd_fmt", &[("command", command)])
    }

    fn agent_suggest_why_fmt(&self, why: &str) -> String {
        self.format("agent_suggest_why_fmt", &[("why", why)])
    }

    fn agent_suggest_cwd_fmt(&self, cwd: &str) -> String {
        self.format("agent_suggest_cwd_fmt", &[("cwd", cwd)])
    }

    fn agent_suggest_loop_every_fmt(&self, interval: &str) -> String {
        self.format("agent_suggest_loop_every_fmt", &[("interval", interval)])
    }

    fn agent_suggest_replaces_goal_fmt(&self, goal: &str) -> String {
        self.format("agent_suggest_replaces_goal_fmt", &[("goal", goal)])
    }

    fn agent_suggest_replaces_loop_fmt(&self, prompt: &str) -> String {
        self.format("agent_suggest_replaces_loop_fmt", &[("prompt", prompt)])
    }

    fn agent_notice_external_failed_fmt(&self, error: &str) -> String {
        self.format("agent_notice_external_failed_fmt", &[("error", error)])
    }

    fn agent_perm_note_reviewer_allowed_fmt(&self, reason: &str) -> String {
        self.format(
            "agent_perm_note_reviewer_allowed_fmt",
            &[("reason", reason)],
        )
    }

    fn agent_perm_note_reviewer_blocked_fmt(&self, reason: &str) -> String {
        self.format(
            "agent_perm_note_reviewer_blocked_fmt",
            &[("reason", reason)],
        )
    }

    fn agent_perm_note_user_denied_reason_fmt(&self, reason: &str) -> String {
        self.format(
            "agent_perm_note_user_denied_reason_fmt",
            &[("reason", reason)],
        )
    }

    fn agent_queued_fmt(&self, count: usize) -> String {
        self.format("agent_queued_fmt", &[("count", &count.to_string())])
    }

    fn agent_terminals_open_fmt(&self, count: usize) -> String {
        self.format("agent_terminals_open_fmt", &[("count", &count.to_string())])
    }

    fn settings_value_default_fmt(&self, value: &str) -> String {
        self.format("settings_value_default_fmt", &[("value", value)])
    }

    fn settings_ai_connection_context_limit_min_fmt(&self, value: &str) -> String {
        self.format(
            "settings_ai_connection_context_limit_min_fmt",
            &[("value", value)],
        )
    }

    fn projects_delete_failed_fmt(&self, error: &str) -> String {
        self.format("projects_delete_failed_fmt", &[("error", error)])
    }

    fn command_edit_title_fmt(&self, name: &str) -> String {
        self.format("command_edit_title_fmt", &[("name", name)])
    }

    fn command_run_failed_fmt(&self, error: &str) -> String {
        self.format("command_run_failed_fmt", &[("error", error)])
    }

    fn terminal_control_chars_refused_fmt(&self, shell: &str) -> String {
        self.format("terminal_control_chars_refused_fmt", &[("shell", shell)])
    }

    fn command_needs_context_fmt(&self, placeholder: &str) -> String {
        self.format("command_needs_context_fmt", &[("placeholder", placeholder)])
    }

    fn command_needs_editor_fmt(&self, placeholder: &str) -> String {
        self.format("command_needs_editor_fmt", &[("placeholder", placeholder)])
    }

    fn debug_current_file_fmt(&self, file: &str, debugger: &str) -> String {
        self.format(
            "debug_current_file_fmt",
            &[("file", file), ("debugger", debugger)],
        )
    }

    fn debug_unknown_debugger_fmt(&self, name: &str) -> String {
        self.format("debug_unknown_debugger_fmt", &[("name", name)])
    }

    fn debug_cargo_failed_fmt(&self, error: &str) -> String {
        self.format("debug_cargo_failed_fmt", &[("error", error)])
    }

    fn debug_setup_default_name_fmt(&self, name: &str) -> String {
        self.format("debug_setup_default_name_fmt", &[("name", name)])
    }

    fn settings_debugger_default_fmt(&self, args: &str) -> String {
        self.format("settings_debugger_default_fmt", &[("args", args)])
    }

    fn debug_setup_bad_args_fmt(&self, text: &str) -> String {
        self.format("debug_setup_bad_args_fmt", &[("text", text)])
    }

    fn debug_status_stopped_fmt(&self, reason: &str) -> String {
        self.format("debug_status_stopped_fmt", &[("reason", reason)])
    }

    fn debug_status_exited_fmt(&self, code: &str) -> String {
        self.format("debug_status_exited_fmt", &[("code", code)])
    }

    fn debug_status_failed_fmt(&self, error: &str) -> String {
        self.format("debug_status_failed_fmt", &[("error", error)])
    }

    fn command_name_taken_fmt(&self, name: &str) -> String {
        self.format("command_name_taken_fmt", &[("name", name)])
    }

    fn git_commit_title(&self, count: usize, repo: &str, branch: &str) -> String {
        self.format(
            "git_commit_title",
            &[
                ("count", &count.to_string()),
                ("repo", repo),
                ("branch", branch),
            ],
        )
    }

    fn git_status_added(&self) -> String {
        self.get_string("git_status_added").to_string()
    }

    fn git_status_deleted(&self) -> String {
        self.get_string("git_status_deleted").to_string()
    }

    fn git_status_modified(&self) -> String {
        self.get_string("git_status_modified").to_string()
    }

    fn git_status_renamed(&self) -> String {
        self.get_string("git_status_renamed").to_string()
    }

    fn git_status_untracked(&self) -> String {
        self.get_string("git_status_untracked").to_string()
    }

    fn git_push_in_progress(&self) -> String {
        self.get_string("git_push_in_progress").to_string()
    }

    fn git_pull_in_progress(&self) -> String {
        self.get_string("git_pull_in_progress").to_string()
    }

    fn git_fetch_in_progress(&self) -> String {
        self.get_string("git_fetch_in_progress").to_string()
    }

    fn git_push_success(&self) -> String {
        self.get_string("git_push_success").to_string()
    }

    fn git_push_failed(&self) -> String {
        self.get_string("git_push_failed").to_string()
    }

    fn git_pull_success(&self) -> String {
        self.get_string("git_pull_success").to_string()
    }

    fn git_pull_failed(&self) -> String {
        self.get_string("git_pull_failed").to_string()
    }

    fn git_completed(&self) -> String {
        self.get_string("git_completed").to_string()
    }

    fn theme_changed(&self, name: &str) -> String {
        self.format("theme_changed", &[("name", name)])
    }

    fn language_changed(&self, name: &str) -> String {
        self.format("language_changed", &[("name", name)])
    }

    // Settings modal — tabs
    // Settings modal — buttons
    // Settings modal — General fields
    // Settings modal — Editor fields
    // Settings modal — File Manager fields
    // Settings modal — Terminal fields
    // Settings modal — LSP fields
    // Settings modal — Logging fields
    // Settings modal — VFS fields
    // Settings modal — Keybindings hints
    fn settings_kb_key_taken_fmt(&self, key: &str) -> String {
        self.format("settings_kb_key_taken_fmt", &[("key", key)])
    }

    fn settings_kb_conflict_fmt(&self, key: &str, held: &str) -> String {
        self.format("settings_kb_conflict_fmt", &[("key", key), ("held", held)])
    }

    fn usage_counting_fmt(&self, done: usize, total: usize) -> String {
        self.format(
            "usage_counting_fmt",
            &[("done", &done.to_string()), ("total", &total.to_string())],
        )
    }

    fn time_minutes_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "minute");
        self.format(
            "time_minutes_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_hours_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "hour");
        self.format(
            "time_hours_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_days_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "day");
        self.format(
            "time_days_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_weeks_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "week");
        self.format(
            "time_weeks_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_months_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "month");
        self.format(
            "time_months_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn time_years_ago(&self, count: usize) -> String {
        let plural = self.pluralize(count, "year");
        self.format(
            "time_years_ago",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn file_info_title_file(&self, name: &str) -> String {
        self.format("file_info_title_file", &[("name", name)])
    }

    fn file_info_title_directory(&self, name: &str) -> String {
        self.format("file_info_title_directory", &[("name", name)])
    }

    fn file_info_title_symlink(&self, name: &str) -> String {
        self.format("file_info_title_symlink", &[("name", name)])
    }

    fn file_info_items(&self, count: usize) -> String {
        self.format("file_info_items", &[("count", &count.to_string())])
    }

    fn file_info_git_uncommitted(&self, count: usize) -> String {
        self.format(
            "file_info_git_uncommitted",
            &[("count", &count.to_string())],
        )
    }

    fn file_info_git_ahead(&self, count: usize) -> String {
        self.format("file_info_git_ahead", &[("count", &count.to_string())])
    }

    fn file_info_git_behind(&self, count: usize) -> String {
        self.format("file_info_git_behind", &[("count", &count.to_string())])
    }

    fn conflict_already_exists(&self, item_type: &str, name: &str) -> String {
        self.format(
            "conflict_already_exists",
            &[("type", item_type), ("name", name)],
        )
    }

    fn status_delete_failed(&self, error: &str) -> String {
        self.format("status_delete_failed", &[("error", error)])
    }

    fn op_found_count(&self, count: usize) -> String {
        self.format("op_found_count", &[("count", &count.to_string())])
    }

    fn op_files_progress(&self, current: usize, total: usize) -> String {
        self.format(
            "op_files_progress",
            &[
                ("current", &current.to_string()),
                ("total", &total.to_string()),
            ],
        )
    }

    fn op_data_progress(&self, current: &str, total: &str) -> String {
        self.format(
            "op_data_progress",
            &[("current", current), ("total", total)],
        )
    }

    fn op_speed_rate(&self, speed: &str) -> String {
        self.format("op_speed_rate", &[("speed", speed)])
    }

    fn git_action_files_fmt(&self, action: &str, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "git_action_files_fmt",
            &[
                ("action", action),
                ("count", &count.to_string()),
                ("plural", plural),
            ],
        )
    }

    fn git_action_error_fmt(&self, action: &str, error: &str) -> String {
        self.format(
            "git_action_error_fmt",
            &[("action", action), ("error", error)],
        )
    }

    fn git_switched_to_fmt(&self, branch: &str) -> String {
        self.format("git_switched_to_fmt", &[("branch", branch)])
    }

    fn git_checkout_error_fmt(&self, error: &str) -> String {
        self.format("git_checkout_error_fmt", &[("error", error)])
    }

    fn git_branch_not_checked_out_fmt(&self, ahead: usize, behind: usize, base: &str) -> String {
        self.format(
            "git_branch_not_checked_out_fmt",
            &[
                ("ahead", &ahead.to_string()),
                ("behind", &behind.to_string()),
                ("base", base),
            ],
        )
    }

    fn git_init_failed_fmt(&self, error: &str) -> String {
        self.format("git_init_failed_fmt", &[("error", error)])
    }

    fn git_log_title_fmt(&self, repo: &str, branch: &str) -> String {
        self.format("git_log_title_fmt", &[("repo", repo), ("branch", branch)])
    }

    fn git_log_search_found_fmt(&self, found: usize) -> String {
        self.format("git_log_search_found_fmt", &[("found", &found.to_string())])
    }

    fn git_log_search_progress_fmt(&self, found: usize, scanned: usize, total: usize) -> String {
        self.format(
            "git_log_search_progress_fmt",
            &[
                ("found", &found.to_string()),
                ("scanned", &scanned.to_string()),
                ("total", &total.to_string()),
            ],
        )
    }

    fn git_diff_title_commit_fmt(
        &self,
        repo: &str,
        branch: &str,
        hash: &str,
        files: &str,
    ) -> String {
        self.format(
            "git_diff_title_commit_fmt",
            &[
                ("repo", repo),
                ("branch", branch),
                ("hash", hash),
                ("files", files),
            ],
        )
    }

    fn git_diff_title_fmt(&self, repo: &str, branch: &str, files: &str) -> String {
        self.format(
            "git_diff_title_fmt",
            &[("repo", repo), ("branch", branch), ("files", files)],
        )
    }

    fn git_diff_files_count_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "git_diff_files_count_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn git_diff_stash_title_fmt(&self, message: &str, files: &str) -> String {
        self.format(
            "git_diff_stash_title_fmt",
            &[("message", message), ("files", files)],
        )
    }

    fn references_title_fmt(&self, count: usize) -> String {
        self.format("references_title_fmt", &[("count", &count.to_string())])
    }

    fn references_symbol_title_fmt(&self, symbol: &str, count: usize) -> String {
        self.format(
            "references_symbol_title_fmt",
            &[("symbol", symbol), ("count", &count.to_string())],
        )
    }

    fn git_diff_discard_confirm_fmt(&self, path: &str) -> String {
        self.format("git_diff_discard_confirm_fmt", &[("path", path)])
    }

    fn git_diff_delete_untracked_fmt(&self, path: &str) -> String {
        self.format("git_diff_delete_untracked_fmt", &[("path", path)])
    }

    fn git_diff_restored_fmt(&self, path: &str) -> String {
        self.format("git_diff_restored_fmt", &[("path", path)])
    }

    fn git_diff_review_title_fmt(&self, repo: &str, files: &str) -> String {
        self.format(
            "git_diff_review_title_fmt",
            &[("repo", repo), ("files", files)],
        )
    }

    fn git_diff_reject_both_confirm_fmt(&self, path: &str) -> String {
        self.format("git_diff_reject_both_confirm_fmt", &[("path", path)])
    }

    fn editor_stage_failed_fmt(&self, error: &str) -> String {
        self.format("editor_stage_failed_fmt", &[("error", error)])
    }

    fn editor_unstage_failed_fmt(&self, error: &str) -> String {
        self.format("editor_unstage_failed_fmt", &[("error", error)])
    }

    fn editor_revert_failed_fmt(&self, error: &str) -> String {
        self.format("editor_revert_failed_fmt", &[("error", error)])
    }

    fn git_diff_reject_all_skipped_fmt(&self, count: usize) -> String {
        self.format(
            "git_diff_reject_all_skipped_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn git_commit_info_title(&self, hash: &str) -> String {
        self.format("git_commit_info_title", &[("hash", hash)])
    }

    fn diagnostics_title_fmt(&self, errors: usize, warnings: usize) -> String {
        self.format(
            "diagnostics_title_fmt",
            &[
                ("errors", &errors.to_string()),
                ("warnings", &warnings.to_string()),
            ],
        )
    }

    fn diagnostics_filter_fmt(&self, filter: &str, count: usize) -> String {
        self.format(
            "diagnostics_filter_fmt",
            &[("filter", filter), ("count", &count.to_string())],
        )
    }

    fn image_error_fmt(&self, error: &str) -> String {
        self.format("image_error_fmt", &[("error", error)])
    }

    fn projects_delete_fmt(&self, path: &str) -> String {
        self.format("projects_delete_fmt", &[("path", path)])
    }

    fn projects_transfer_exists_fmt(&self, path: &str) -> String {
        self.format("projects_transfer_exists_fmt", &[("path", path)])
    }

    fn save_as_replace_fmt(&self, path: &str) -> String {
        self.format("save_as_replace_fmt", &[("path", path)])
    }

    fn op_name_not_utf8_fmt(&self, path: &str) -> String {
        self.format("op_name_not_utf8_fmt", &[("path", path)])
    }

    fn projects_move_nested_open_fmt(&self, path: &str) -> String {
        self.format("projects_move_nested_open_fmt", &[("path", path)])
    }

    fn project_moved_to_fmt(&self, path: &str) -> String {
        self.format("project_moved_to_fmt", &[("path", path)])
    }

    fn projects_relink_title_fmt(&self, name: &str) -> String {
        self.format("projects_relink_title_fmt", &[("name", name)])
    }

    fn projects_relink_has_state_fmt(&self, path: &str) -> String {
        self.format("projects_relink_has_state_fmt", &[("path", path)])
    }

    fn project_relinked_fmt(&self, path: &str) -> String {
        self.format("project_relinked_fmt", &[("path", path)])
    }

    fn ai_delete_location_fmt(&self, count: usize, path: &str) -> String {
        self.format(
            "ai_delete_location_fmt",
            &[("count", &count.to_string()), ("path", path)],
        )
    }

    fn ai_sessions_kept_open_fmt(&self, count: usize) -> String {
        self.format(
            "ai_sessions_kept_open_fmt",
            &[("count", &count.to_string())],
        )
    }

    fn ai_sessions_relinked_fmt(&self, path: &str) -> String {
        self.format("ai_sessions_relinked_fmt", &[("path", path)])
    }

    fn project_copied_to_fmt(&self, path: &str) -> String {
        self.format("project_copied_to_fmt", &[("path", path)])
    }

    fn projects_move_failed_fmt(&self, path: &str, error: &str) -> String {
        self.format(
            "projects_move_failed_fmt",
            &[("path", path), ("error", error)],
        )
    }

    fn projects_copy_failed_fmt(&self, path: &str, error: &str) -> String {
        self.format(
            "projects_copy_failed_fmt",
            &[("path", path), ("error", error)],
        )
    }

    fn projects_open_elsewhere_fmt(&self, path: &str, pid: &str) -> String {
        self.format(
            "projects_open_elsewhere_fmt",
            &[("path", path), ("pid", pid)],
        )
    }

    fn projects_open_in_instance_fmt(&self, path: &str, id: &str) -> String {
        self.format(
            "projects_open_in_instance_fmt",
            &[("path", path), ("id", id)],
        )
    }

    fn app_quit_background_fmt(&self, projects: &str) -> String {
        self.format("app_quit_background_fmt", &[("projects", projects)])
    }

    fn projects_reopen_fmt(&self, count: usize) -> String {
        self.format("projects_reopen_fmt", &[("count", &count.to_string())])
    }

    fn replace_done_fmt(&self, count: usize, files: usize) -> String {
        self.format(
            "replace_done_fmt",
            &[("count", &count.to_string()), ("files", &files.to_string())],
        )
    }

    fn replace_confirm_fmt(&self, count: usize, files: usize) -> String {
        self.format(
            "replace_confirm_fmt",
            &[("count", &count.to_string()), ("files", &files.to_string())],
        )
    }

    fn replace_failed_fmt(&self, failed: usize, path: &str, error: &str) -> String {
        self.format(
            "replace_failed_fmt",
            &[
                ("failed", &failed.to_string()),
                ("path", path),
                ("error", error),
            ],
        )
    }

    fn replace_selection_fmt(&self, selected: usize, total: usize, matches: usize) -> String {
        self.format(
            "replace_selection_fmt",
            &[
                ("selected", &selected.to_string()),
                ("total", &total.to_string()),
                ("matches", &matches.to_string()),
            ],
        )
    }

    fn op_delete_partial_upload_fmt(&self, name: &str) -> String {
        self.format("op_delete_partial_upload_fmt", &[("name", name)])
    }

    fn op_files_uploaded_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "op_files_uploaded_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn op_file_opened_fmt(&self, name: &str) -> String {
        self.format("op_file_opened_fmt", &[("name", name)])
    }

    fn op_completed_fmt(&self, done: usize, skipped: usize, failed: usize) -> String {
        self.format(
            "op_completed_fmt",
            &[
                ("done", &done.to_string()),
                ("skipped", &skipped.to_string()),
                ("failed", &failed.to_string()),
            ],
        )
    }

    fn op_upload_failed_fmt(&self, error: &str) -> String {
        self.format("op_upload_failed_fmt", &[("error", error)])
    }

    fn op_deleted_items_fmt(&self, count: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "op_deleted_items_fmt",
            &[("count", &count.to_string()), ("element", element)],
        )
    }

    fn op_deleted_items_errors_fmt(&self, count: usize, errors: usize) -> String {
        let element = self.pluralize(count, "element");
        self.format(
            "op_deleted_items_errors_fmt",
            &[
                ("count", &count.to_string()),
                ("errors", &errors.to_string()),
                ("element", element),
            ],
        )
    }

    fn bookmarks_save_failed_fmt(&self, error: &str) -> String {
        self.format("bookmarks_save_failed_fmt", &[("error", error)])
    }

    fn bookmarks_save_project_failed_fmt(&self, error: &str) -> String {
        self.format("bookmarks_save_project_failed_fmt", &[("error", error)])
    }

    fn bookmarks_create_dir_failed_fmt(&self, error: &str) -> String {
        self.format("bookmarks_create_dir_failed_fmt", &[("error", error)])
    }

    fn create_file_failed_fmt(&self, name: &str, error: &str) -> String {
        self.format(
            "create_file_failed_fmt",
            &[("name", name), ("error", error)],
        )
    }

    fn create_dir_failed_fmt(&self, name: &str, error: &str) -> String {
        self.format("create_dir_failed_fmt", &[("name", name), ("error", error)])
    }

    fn symlinks_created_fmt(&self, count: usize) -> String {
        self.format("symlinks_created_fmt", &[("count", &count.to_string())])
    }

    fn symlinks_failed_fmt(&self, created: usize, errors: usize) -> String {
        self.format(
            "symlinks_failed_fmt",
            &[
                ("created", &created.to_string()),
                ("errors", &errors.to_string()),
            ],
        )
    }

    fn lsp_rename_prompt_fmt(&self, name: &str) -> String {
        self.format("lsp_rename_prompt_fmt", &[("name", name)])
    }

    fn lsp_code_action_applied_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "file");
        self.format(
            "lsp_code_action_applied_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn lsp_code_action_failed_fmt(&self, error: &str) -> String {
        self.format("lsp_code_action_failed_fmt", &[("error", error)])
    }

    fn lsp_rename_failed_fmt(&self, error: &str) -> String {
        self.format("lsp_rename_failed_fmt", &[("error", error)])
    }

    fn editor_replaced_fmt(&self, count: usize) -> String {
        let plural = self.pluralize(count, "occurrence");
        self.format(
            "editor_replaced_fmt",
            &[("count", &count.to_string()), ("plural", plural)],
        )
    }

    fn editor_cut_fmt(&self, preview: &str, count: usize) -> String {
        let plural = self.pluralize(count, "char");
        self.format(
            "editor_cut_fmt",
            &[
                ("preview", preview),
                ("count", &count.to_string()),
                ("plural", plural),
            ],
        )
    }

    fn editor_file_too_large_fmt(&self, size: &str, max: &str) -> String {
        self.format("editor_file_too_large_fmt", &[("size", size), ("max", max)])
    }

    fn git_stash_dropped_fmt(&self, stash: &str) -> String {
        self.format("git_stash_dropped_fmt", &[("stash", stash)])
    }

    fn git_stash_popped_fmt(&self, stash: &str) -> String {
        self.format("git_stash_popped_fmt", &[("stash", stash)])
    }

    fn git_stash_applied_fmt(&self, stash: &str) -> String {
        self.format("git_stash_applied_fmt", &[("stash", stash)])
    }

    fn git_stash_failed_fmt(&self, error: &str) -> String {
        self.format("git_stash_failed_fmt", &[("error", error)])
    }

    fn git_revert_failed_fmt(&self, error: &str) -> String {
        self.format("git_revert_failed_fmt", &[("error", error)])
    }

    fn git_committed_fmt(&self, hash: &str) -> String {
        self.format("git_committed_fmt", &[("hash", hash)])
    }

    fn git_commit_failed_fmt(&self, error: &str) -> String {
        self.format("git_commit_failed_fmt", &[("error", error)])
    }

    fn status_switched_to_fmt(&self, path: &str) -> String {
        self.format("status_switched_to_fmt", &[("path", path)])
    }

    fn terminal_create_failed_fmt(&self, error: &str) -> String {
        self.format("terminal_create_failed_fmt", &[("error", error)])
    }

    fn fv_invalid_remote_url_fmt(&self, error: &str) -> String {
        self.format("fv_invalid_remote_url_fmt", &[("error", error)])
    }

    fn fv_temp_dir_failed_fmt(&self, error: &str) -> String {
        self.format("fv_temp_dir_failed_fmt", &[("error", error)])
    }

    fn fv_download_failed_fmt(&self, error: &str) -> String {
        self.format("fv_download_failed_fmt", &[("error", error)])
    }

    fn nav_no_such_path_fmt(&self, path: &str) -> String {
        self.format("nav_no_such_path_fmt", &[("path", path)])
    }

    fn plugin_stopped_fmt(&self, name: &str) -> String {
        self.format("plugin_stopped_fmt", &[("name", name)])
    }

    fn plugin_gave_up_fmt(&self, name: &str, reason: &str) -> String {
        self.format("plugin_gave_up_fmt", &[("name", name), ("reason", reason)])
    }

    fn plugin_not_running_fmt(&self, name: &str) -> String {
        self.format("plugin_not_running_fmt", &[("name", name)])
    }

    fn plugins_state_cannot_start_fmt(&self, reason: &str) -> String {
        self.format("plugins_state_cannot_start_fmt", &[("reason", reason)])
    }

    fn plugin_command_failed_fmt(&self, name: &str, command: &str, error: &str) -> String {
        self.format(
            "plugin_command_failed_fmt",
            &[("name", name), ("command", command), ("error", error)],
        )
    }

    fn p4_login_question_fmt(&self, error: &str) -> String {
        self.format("p4_login_question_fmt", &[("error", error)])
    }

    fn p4_not_in_workspace_fmt(&self, path: &str) -> String {
        self.format("p4_not_in_workspace_fmt", &[("path", path)])
    }

    fn p4_stop_editing_unsaved_fmt(&self, name: &str) -> String {
        self.format("p4_stop_editing_unsaved_fmt", &[("name", name)])
    }

    fn p4_stop_editing_fmt(&self, name: &str) -> String {
        self.format("p4_stop_editing_fmt", &[("name", name)])
    }

    fn p4_save_then_stop_fmt(&self, action: &str) -> String {
        self.format("p4_save_then_stop_fmt", &[("action", action)])
    }

    fn p4_discard_then_stop_fmt(&self, action: &str) -> String {
        self.format("p4_discard_then_stop_fmt", &[("action", action)])
    }

    fn p4_only_stop_fmt(&self, action: &str) -> String {
        self.format("p4_only_stop_fmt", &[("action", action)])
    }

    fn p4_add_question_fmt(&self, name: &str) -> String {
        self.format("p4_add_question_fmt", &[("name", name)])
    }

    fn p4_already_opened_fmt(&self, name: &str, action: &str) -> String {
        self.format(
            "p4_already_opened_fmt",
            &[("name", name), ("action", action)],
        )
    }

    fn p4_locked_by_fmt(&self, name: &str, user: &str) -> String {
        self.format("p4_locked_by_fmt", &[("name", name), ("user", user)])
    }

    fn p4_also_opened_question_fmt(&self, name: &str, user: &str) -> String {
        self.format(
            "p4_also_opened_question_fmt",
            &[("name", name), ("user", user)],
        )
    }

    fn p4_not_opened_fmt(&self, name: &str) -> String {
        self.format("p4_not_opened_fmt", &[("name", name)])
    }

    fn p4_revert_question_fmt(&self, name: &str) -> String {
        self.format("p4_revert_question_fmt", &[("name", name)])
    }

    fn p4_diff_title_fmt(&self, name: &str) -> String {
        self.format("p4_diff_title_fmt", &[("name", name)])
    }

    fn p4_change_fmt(&self, change: &str) -> String {
        self.format("p4_change_fmt", &[("change", change)])
    }

    fn p4_submit_change_question_fmt(&self, change: &str) -> String {
        self.format("p4_submit_change_question_fmt", &[("change", change)])
    }

    fn p4_status_out_of_date_fmt(&self, rev: &str) -> String {
        self.format("p4_status_out_of_date_fmt", &[("rev", rev)])
    }

    fn p4_status_change_fmt(&self, change: &str) -> String {
        self.format("p4_status_change_fmt", &[("change", change)])
    }

    fn p4_status_locked_by_fmt(&self, user: &str) -> String {
        self.format("p4_status_locked_by_fmt", &[("user", user)])
    }

    fn p4_status_also_opened_fmt(&self, user: &str, more: &str) -> String {
        self.format(
            "p4_status_also_opened_fmt",
            &[("user", user), ("more", more)],
        )
    }

    fn settings_save_failed_fmt(&self, error: &str) -> String {
        self.format("settings_save_failed_fmt", &[("error", error)])
    }

    fn settings_language_failed_fmt(&self, error: &str) -> String {
        self.format("settings_language_failed_fmt", &[("error", error)])
    }

    fn op_status_activity_fmt(&self, activity: &str, percent: usize) -> String {
        self.format(
            "op_status_activity_fmt",
            &[("activity", activity), ("percent", &percent.to_string())],
        )
    }

    fn op_status_generic_fmt(&self, percent: usize) -> String {
        self.format(
            "op_status_generic_fmt",
            &[("percent", &percent.to_string())],
        )
    }

    fn op_status_queued_fmt(&self, count: usize) -> String {
        self.format("op_status_queued_fmt", &[("count", &count.to_string())])
    }

    fn op_status_activity_queued_fmt(
        &self,
        activity: &str,
        percent: usize,
        count: usize,
    ) -> String {
        self.format(
            "op_status_activity_queued_fmt",
            &[
                ("activity", activity),
                ("percent", &percent.to_string()),
                ("count", &count.to_string()),
            ],
        )
    }

    fn op_status_active_queued_fmt(&self, active: usize, percent: usize, count: usize) -> String {
        self.format(
            "op_status_active_queued_fmt",
            &[
                ("active", &active.to_string()),
                ("percent", &percent.to_string()),
                ("count", &count.to_string()),
            ],
        )
    }

    fn op_status_ops_fmt(&self, count: usize, percent: usize) -> String {
        self.format(
            "op_status_ops_fmt",
            &[
                ("count", &count.to_string()),
                ("percent", &percent.to_string()),
            ],
        )
    }

    fn op_move_source_not_deleted_fmt(&self, error: &str) -> String {
        self.format("op_move_source_not_deleted_fmt", &[("error", error)])
    }

    fn op_temp_dir_failed_fmt(&self, error: &str) -> String {
        self.format("op_temp_dir_failed_fmt", &[("error", error)])
    }

    fn op_failed_fmt(&self, error: &str) -> String {
        self.format("op_failed_fmt", &[("error", error)])
    }

    fn remote_copy_failed_fmt(&self, error: &str) -> String {
        self.format("remote_copy_failed_fmt", &[("error", error)])
    }

    fn status_saved_backup_fmt(&self, name: &str) -> String {
        self.format("status_saved_backup_fmt", &[("name", name)])
    }

    fn ssh_open_failed_fmt(&self, error: &str) -> String {
        self.format("ssh_open_failed_fmt", &[("error", error)])
    }

    fn git_askpass_failed_fmt(&self, error: &str) -> String {
        self.format("git_askpass_failed_fmt", &[("error", error)])
    }

    fn git_spawn_failed_fmt(&self, error: &str) -> String {
        self.format("git_spawn_failed_fmt", &[("error", error)])
    }

    fn image_cache_failed_fmt(&self, error: &str) -> String {
        self.format("image_cache_failed_fmt", &[("error", error)])
    }

    fn fetch_unsupported_type_fmt(&self, content_type: &str) -> String {
        self.format("fetch_unsupported_type_fmt", &[("type", content_type)])
    }
    // Calendar
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keys this file reads through `get_string` and `format`, taken
    /// from its own source (the part above the tests).
    fn keys_read_by_source() -> (Vec<String>, Vec<String>) {
        let source = include_str!("runtime.rs");
        let source = &source[..source.find("#[cfg(test)]").unwrap()];
        let literals_after = |call: &str| -> Vec<String> {
            source
                .match_indices(call)
                .filter_map(|(at, _)| {
                    let rest = source[at + call.len()..].trim_start().strip_prefix('"')?;
                    Some(rest[..rest.find('"')?].to_string())
                })
                .collect()
        };
        let mut strings = literals_after("self.get_string(");
        let generated = source
            .split_once("i18n_get_string_methods! {")
            .and_then(|(_, rest)| rest.split_once('}'))
            .unwrap()
            .0;
        strings.extend(
            generated
                .lines()
                .map(|line| line.split("//").next().unwrap())
                .flat_map(|line| line.split(','))
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string),
        );
        (strings, literals_after("self.format("))
    }

    /// A key read with `get_string` but kept in `[formats]` (or the other
    /// way round) comes out empty in every language.
    #[test]
    fn every_key_read_is_in_the_section_it_is_read_from() {
        let en = loader::load_language("en").unwrap();
        let (strings, formats) = keys_read_by_source();
        assert!(strings.len() > 300 && formats.len() > 100);
        let misplaced: Vec<_> = strings
            .iter()
            .filter(|key| !en.strings.contains_key(*key))
            .chain(formats.iter().filter(|key| !en.formats.contains_key(*key)))
            .collect();
        assert!(misplaced.is_empty(), "not in their section: {misplaced:?}");
    }

    /// The `{name}`s of a template.
    fn placeholders(template: &str) -> std::collections::BTreeSet<&str> {
        template
            .split('{')
            .skip(1)
            .filter_map(|part| part.split_once('}').map(|(name, _)| name))
            .collect()
    }

    /// A translation may leave out a placeholder (`{plural}` in a language
    /// without inflection) but not name one the code never fills.
    #[test]
    fn translations_use_only_the_placeholders_english_has() {
        let en = loader::load_language("en").unwrap();
        for (lang, _) in crate::SUPPORTED_LANGUAGES {
            let data = loader::load_language(lang).unwrap();
            for (key, template) in data.formats.iter().chain(&data.strings) {
                let Some(english) = en.formats.get(key).or_else(|| en.strings.get(key)) else {
                    panic!("{lang}: {key} is not in en.toml");
                };
                let extra: Vec<_> = placeholders(template)
                    .difference(&placeholders(english))
                    .copied()
                    .collect();
                assert!(extra.is_empty(), "{lang}: {key} has {extra:?}");
            }
        }
    }

    /// A Latin letter inside a word of a non-Latin script is a slip — a
    /// transliteration mark typed into Bengali (`অপেকṣা`), a key pressed
    /// in the wrong layout — that shows as a broken word. Latin Extended
    /// letters have no place in these languages at all; a run of plain
    /// Latin letters with native letters on both sides is flagged unless it
    /// is a word Japanese and Chinese write in Latin between their own.
    /// Placeholders sit between braces, never inside a word.
    #[test]
    fn no_latin_letter_hides_inside_a_native_word() {
        fn native(lang: &str, c: char) -> bool {
            let ranges: &[(u32, u32)] = match lang {
                "bn" => &[(0x0980, 0x09FF)],
                "hi" => &[(0x0900, 0x097F)],
                "th" => &[(0x0E00, 0x0E7F)],
                "ja" => &[(0x3040, 0x30FF), (0x4E00, 0x9FFF)],
                "ko" => &[(0x1100, 0x11FF), (0x3130, 0x318F), (0xAC00, 0xD7AF)],
                "zh" => &[(0x4E00, 0x9FFF)],
                _ => &[],
            };
            ranges
                .iter()
                .any(|&(from, to)| (from..=to).contains(&u32::from(c)))
        }
        fn latin_extended(c: char) -> bool {
            c.is_alphabetic() && matches!(u32::from(c), 0x00C0..=0x024F | 0x1E00..=0x1EFF)
        }
        fn latin(c: char) -> bool {
            c.is_ascii_alphabetic() || latin_extended(c)
        }
        const ALLOWED: &[&str] = &["N", "URL", "Git", "diff"];

        let mut found = Vec::new();
        for lang in ["bn", "hi", "th", "ja", "ko", "zh"] {
            let data = loader::load_language(lang).unwrap();
            for (key, text) in data.strings.iter().chain(&data.formats) {
                let chars: Vec<char> = text.chars().collect();
                let mut i = 0;
                while i < chars.len() {
                    if !latin(chars[i]) {
                        i += 1;
                        continue;
                    }
                    let start = i;
                    while i < chars.len() && latin(chars[i]) {
                        i += 1;
                    }
                    let run: String = chars[start..i].iter().collect();
                    let inside = start > 0
                        && native(lang, chars[start - 1])
                        && chars.get(i).is_some_and(|&c| native(lang, c));
                    if run.chars().any(latin_extended) || (inside && !ALLOWED.contains(&&*run)) {
                        found.push(format!("{lang}: {key}: {run:?}"));
                    }
                }
            }
        }
        assert!(found.is_empty(), "Latin inside native words: {found:#?}");
    }

    /// A key missing from a language silently shows the English text, so
    /// nothing at runtime points at it: every dictionary has exactly en's keys.
    #[test]
    fn every_language_has_every_key() {
        let en = loader::load_language("en").unwrap();
        for (lang, _) in crate::SUPPORTED_LANGUAGES {
            let data = loader::load_language(lang).unwrap();
            let mut missing: Vec<_> = en
                .strings
                .keys()
                .filter(|key| !data.strings.contains_key(*key))
                .chain(
                    en.formats
                        .keys()
                        .filter(|key| !data.formats.contains_key(*key)),
                )
                .collect();
            missing.sort();
            assert!(missing.is_empty(), "{lang} lacks {missing:?}");
            assert_eq!(
                data.strings.len(),
                en.strings.len(),
                "{lang}: extra strings"
            );
            assert_eq!(
                data.formats.len(),
                en.formats.len(),
                "{lang}: extra formats"
            );
        }
    }

    #[test]
    fn every_language_has_the_same_plural_words() {
        let en = loader::load_language("en").unwrap();
        let mut words: Vec<_> = en.plurals.keys().collect();
        words.sort();
        for (lang, _) in crate::SUPPORTED_LANGUAGES {
            let data = loader::load_language(lang).unwrap();
            let mut theirs: Vec<_> = data.plurals.keys().collect();
            theirs.sort();
            assert_eq!(theirs, words, "{lang}");
        }
    }

    #[test]
    fn russian_paste_placeholder_reads_as_a_phrase() {
        let t = RuntimeTranslation::new("ru").unwrap();
        let lines = |n| t.agent_paste_placeholder_fmt(1, &t.agent_paste_lines_fmt(n));
        assert_eq!(lines(2), "[#1 вставлено 2 строки]");
        assert_eq!(lines(6), "[#1 вставлено 6 строк]");
        assert_eq!(lines(21), "[#1 вставлено 21 строка]");
        assert_eq!(t.agent_paste_chars_fmt(1500), "1500 символов");
        assert_eq!(t.agent_paste_chars_fmt(42), "42 символа");
    }

    /// One pasted line or one copied character reads as singular, not as
    /// "1 Zeilen" or "(1 caracteres)".
    #[test]
    fn line_and_char_counts_agree_with_one() {
        let cases = [
            ("de", "1 Zeile", "2 Zeilen"),
            ("es", "1 línea", "2 líneas"),
            ("fr", "1 ligne", "2 lignes"),
            ("pt", "1 linha", "2 linhas"),
        ];
        for (lang, one, two) in cases {
            let t = RuntimeTranslation::new(lang).unwrap();
            assert_eq!(t.agent_paste_lines_fmt(1), one, "{lang}");
            assert_eq!(t.agent_paste_lines_fmt(2), two, "{lang}");
        }
        let es = RuntimeTranslation::new("es").unwrap();
        assert_eq!(es.agent_paste_chars_fmt(1), "1 carácter");
        assert_eq!(es.agent_paste_chars_fmt(5), "5 caracteres");
        assert!(es.editor_copied_fmt("\"a\"", 1).ends_with("(1 carácter)"));
        let pt = RuntimeTranslation::new("pt").unwrap();
        assert_eq!(pt.agent_paste_chars_fmt(1), "1 caractere");
        assert!(pt.editor_cut_fmt("\"ab\"", 2).ends_with("(2 caracteres)"));
        let ru = RuntimeTranslation::new("ru").unwrap();
        assert_eq!(ru.editor_replaced_fmt(1), "Заменено 1 вхождение");
        assert_eq!(ru.editor_replaced_fmt(3), "Заменено 3 вхождения");
        let en = RuntimeTranslation::new("en").unwrap();
        assert_eq!(en.editor_replaced_fmt(1), "Replaced 1 occurrence");
        assert_eq!(en.editor_replaced_fmt(4), "Replaced 4 occurrences");
    }

    #[test]
    fn russian_counts_take_the_form_their_last_digits_ask_for() {
        let t = RuntimeTranslation::new("ru").unwrap();
        let file = |n| format!("{n} файл{}", t.pluralize(n, "file"));
        assert_eq!(file(1), "1 файл");
        assert_eq!(file(3), "3 файла");
        assert_eq!(file(5), "5 файлов");
        assert_eq!(file(11), "11 файлов");
        assert_eq!(file(13), "13 файлов");
        assert_eq!(file(21), "21 файл");
        assert_eq!(file(22), "22 файла");
        assert_eq!(file(111), "111 файлов");
        assert_eq!(file(0), "0 файлов");
    }

    #[test]
    fn item_counts_are_pluralized() {
        let ru = RuntimeTranslation::new("ru").unwrap();
        assert_eq!(ru.status_item_count(3), "3 элемента");
        assert_eq!(ru.status_item_count(5), "5 элементов");
        assert_eq!(ru.status_item_count(21), "21 элемент");
        let en = RuntimeTranslation::new("en").unwrap();
        assert_eq!(en.status_item_count(2), "2 elements");
    }

    #[test]
    fn deleted_lines_are_counted_as_lines() {
        let de = RuntimeTranslation::new("de").unwrap();
        assert_eq!(de.editor_deletion_marker(1), "1 Zeile gelöscht");
        assert_eq!(de.editor_deletion_marker(3), "3 Zeilen gelöscht");
        let en = RuntimeTranslation::new("en").unwrap();
        assert_eq!(en.editor_deletion_marker(2), "2 lines deleted");
    }

    /// Format keys must live in the TOML `[formats]` section (not `[strings]`),
    /// otherwise `format()` can't find them and returns an empty string. Guard
    /// the content-replace formats against that regression in every language.
    #[test]
    fn replace_format_keys_resolve_in_all_languages() {
        for lang in ["en", "ru", "zh"] {
            let t = RuntimeTranslation::new(lang).unwrap();

            let confirm = t.replace_confirm_fmt(2, 3);
            assert!(
                confirm.contains('2') && confirm.contains('3'),
                "{lang}: {confirm:?}"
            );

            let done = t.replace_done_fmt(2, 3);
            assert!(done.contains('2') && done.contains('3'), "{lang}: {done:?}");

            let sel = t.replace_selection_fmt(1, 4, 9);
            assert!(
                sel.contains('1') && sel.contains('4') && sel.contains('9'),
                "{lang}: {sel:?}"
            );

            // Directory item count — a format key with a `{count}` placeholder,
            // so it must also resolve from `[formats]` in every language.
            let items = t.file_info_items(42);
            assert!(items.contains("42"), "{lang}: {items:?}");
        }
    }

    /// Every language must carry its own duration units — a missing key
    /// silently falls back to English, which is the bug these replaced.
    #[test]
    fn duration_units_are_translated_everywhere() {
        let units = |t: &RuntimeTranslation| {
            [
                t.time_unit_days().to_string(),
                t.time_unit_hours().to_string(),
                t.time_unit_mins().to_string(),
                t.time_unit_secs().to_string(),
            ]
        };
        let english = units(&RuntimeTranslation::new("en").unwrap());
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            let own = units(&RuntimeTranslation::new(code).unwrap());
            assert!(
                own.iter().all(|unit| !unit.is_empty()),
                "{code}: missing a duration unit"
            );
            // Latin-script languages legitimately share some units with
            // English; the ones with their own script must not.
            if ["ru", "zh", "ja", "ko", "th", "hi", "bn"].contains(code) {
                assert_ne!(
                    own, english,
                    "{code}: duration units left as the English fallback"
                );
            }
        }
    }

    /// The banner's field labels were literals, so every language showed the
    /// English keys. A dictionary that copies them over instead of translating
    /// them looks right to the key test above, so check the words themselves.
    #[test]
    fn banner_labels_are_translated_everywhere() {
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            let t = RuntimeTranslation::new(code).unwrap();
            for label in [
                t.agent_banner_connection(),
                t.agent_banner_model(),
                t.agent_banner_tools(),
                t.agent_banner_cwd(),
                t.agent_banner_sessions(),
            ] {
                assert!(!label.is_empty(), "{code}: a banner label is empty");
            }
            // Latin-script languages legitimately share a word with English;
            // the ones with their own script must not. `cwd` is a path, so it
            // stays as is wherever the script allows.
            if ["ru", "zh", "ja", "ko", "th", "hi", "bn"].contains(code) {
                assert_ne!(t.agent_banner_connection(), "connection", "{code}");
                assert_ne!(t.agent_banner_model(), "model", "{code}");
                assert_ne!(t.agent_banner_tools(), "tools", "{code}");
                assert_ne!(t.agent_banner_sessions(), "sessions", "{code}");
            }
        }
    }

    /// The background-operations indicator and the git progress notices
    /// were English in every language; none may fall back to it again.
    #[test]
    fn operation_and_git_progress_texts_are_translated_everywhere() {
        let en = RuntimeTranslation::new("en").unwrap();
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            if *code == "en" {
                continue;
            }
            let t = RuntimeTranslation::new(code).unwrap();
            let texts = |t: &RuntimeTranslation| {
                [
                    t.op_activity_copying().to_string(),
                    t.op_activity_trashing().to_string(),
                    t.git_push_in_progress(),
                    t.busy_committing().to_string(),
                    t.git_pull_in_progress(),
                    t.git_fetch_in_progress(),
                    t.op_status_queued_fmt(3),
                    t.op_status_ops_fmt(2, 40),
                ]
            };
            let pairs = texts(&t).into_iter().zip(texts(&en));
            for (local, english) in pairs {
                assert!(!local.is_empty(), "{code}: empty");
                assert_ne!(local, english, "{code}: left in English");
            }
        }
    }

    /// The paste confirmation carries its verb inside each locale's own
    /// string. It used to take `{mode}` filled with a hardcoded `"Copy"`, so
    /// every non-English dictionary rendered the English word — and a verb
    /// slot cannot be filled grammatically where the verb goes last (de, ja,
    /// ko, tr, bn, hi). This guards both halves, and that the names block
    /// lands: the confirmation has to say *which* files, not only how many.
    #[test]
    fn paste_confirmation_carries_its_verb_in_every_language() {
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            let t = RuntimeTranslation::new(code).unwrap();
            let msg = t.fm_paste_confirm(3, "a.txt\nb.txt", "/tmp/target");

            assert!(!msg.is_empty(), "{code}: empty paste confirmation");
            assert!(
                !msg.contains('{') && !msg.contains('}'),
                "{code}: unfilled placeholder in {msg:?}"
            );
            assert!(msg.contains("/tmp/target"), "{code}: lost the destination");
            assert!(msg.contains("a.txt"), "{code}: lost the names");

            // The verb must be localized, not the literal "Copy" the old call
            // site passed in. Latin-script languages legitimately share the
            // English word; scripted ones must not.
            if ["ru", "zh", "ja", "ko", "th", "hi", "bn"].contains(code) {
                assert!(
                    !msg.contains("Copy"),
                    "{code}: untranslated verb in {msg:?}"
                );
            }
        }
    }

    /// A paste of a cut deletes the sources, so its confirmation cannot read
    /// like a copy. Each move string swaps the verb in the locale's copy
    /// string, which is exactly the risk this guards: a swap that silently
    /// left the copy text in place would render "Copy" over a destructive Yes.
    #[test]
    fn the_move_confirmation_differs_from_the_copy_in_every_language() {
        for (code, _) in crate::SUPPORTED_LANGUAGES {
            let t = RuntimeTranslation::new(code).unwrap();
            let copy = t.fm_paste_confirm(3, "a.txt\nb.txt", "/tmp/target");
            let move_ = t.fm_paste_move_confirm(3, "a.txt\nb.txt", "/tmp/target");

            assert!(!move_.is_empty(), "{code}: empty move confirmation");
            assert!(
                !move_.contains('{') && !move_.contains('}'),
                "{code}: unfilled placeholder in {move_:?}"
            );
            assert!(
                move_.contains("/tmp/target"),
                "{code}: lost the destination"
            );
            assert!(move_.contains("a.txt"), "{code}: lost the names");
            assert_ne!(
                copy, move_,
                "{code}: a cut must not be confirmed with the copy wording"
            );

            if ["ru", "zh", "ja", "ko", "th", "hi", "bn"].contains(code) {
                assert!(
                    !move_.contains("Move") && !move_.contains("Copy"),
                    "{code}: untranslated verb in {move_:?}"
                );
            }
        }
    }

    /// A counted paste confirmation pluralizes where the language inflects:
    /// Russian asks for "файл / файла / файлов" by the last digits.
    #[test]
    fn paste_confirmation_pluralizes_per_language() {
        let ru = RuntimeTranslation::new("ru").unwrap();
        assert!(ru.fm_paste_confirm(1, "a", "/d").contains("файл"), "1");
        assert!(ru.fm_paste_confirm(3, "a", "/d").contains("файла"), "3");
        assert!(ru.fm_paste_confirm(7, "a", "/d").contains("файлов"), "7");

        let en = RuntimeTranslation::new("en").unwrap();
        assert!(
            en.fm_paste_confirm(1, "a", "/d").contains("file to"),
            "one: no plural"
        );
        assert!(
            en.fm_paste_confirm(2, "a", "/d").contains("files to"),
            "two: plural"
        );
    }
}
