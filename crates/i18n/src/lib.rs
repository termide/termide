//! Internationalization support for termide.
//!
//! Provides translation loading and language detection.

use std::sync::RwLock;

mod detect;
pub mod loader;
pub mod runtime;
mod thread_language;

pub use detect::detect_language;
pub use loader::{Metadata, PluralRules, TranslationData};
pub use thread_language::{use_language_on_this_thread, ThreadLanguage};

/// Supported languages with their native names (code, native_name).
/// Sorted alphabetically by language code.
pub const SUPPORTED_LANGUAGES: &[(&str, &str)] = &[
    ("bn", "বাংলা"),
    ("de", "Deutsch"),
    ("en", "English"),
    ("es", "Español"),
    ("fr", "Français"),
    ("hi", "हिन्दी"),
    ("id", "Bahasa Indonesia"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("pt", "Português"),
    ("ru", "Русский"),
    ("th", "ไทย"),
    ("tr", "Türkçe"),
    ("vi", "Tiếng Việt"),
    ("zh", "中文"),
];

/// Global translation instance (RwLock for runtime switching).
///
/// Stores a leaked `&'static` reference so that `t()` can return `&'static dyn Translation`
/// without unsafe pointer casts. Old translations are intentionally leaked on language switch
/// (a few KB each, happens rarely).
static TRANSLATION: RwLock<Option<&'static dyn Translation>> = RwLock::new(None);

/// Current language code (RwLock for runtime switching).
static CURRENT_LANGUAGE: RwLock<String> = RwLock::new(String::new());

/// Bumped on every successful language change so cheap, hot-path caches of
/// translated strings (e.g. the menu bar) can detect a switch with a single
/// atomic load instead of allocating to read [`current_language`].
static LANGUAGE_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Translation trait for all user-facing strings.
pub trait Translation: Send + Sync {
    /// The plural suffix (or form) for `count` under `key`'s rules in the
    /// active language; empty when no rule matches and `count == 1`.
    fn pluralize(&self, count: usize, key: &str) -> &str;

    // File Manager operations
    /// "Copy N files to: <dest>" — the verb is part of each locale's own
    /// string, not a slot: German, Japanese, Korean, Turkish, Bengali and
    /// Hindi put it at the end, so a `{mode}` placeholder cannot be filled
    /// grammatically. `names` is a trailing block of the actual file names,
    /// so the confirmation says what lands and not only how many; it sits on
    /// its own lines, which is why one key serves every word order.
    fn fm_paste_confirm(&self, count: usize, names: &str, dest: &str) -> String;
    /// "Move N files to: <dest>" — the same shape as [`Self::fm_paste_confirm`]
    /// with the verb swapped, used when the clipboard carries a cut rather
    /// than a copy. A paste deletes the sources in that case, so the
    /// confirmation has to say which operation Yes commits to.
    fn fm_paste_move_confirm(&self, count: usize, names: &str, dest: &str) -> String;
    /// "Cut works only for local files" — why `Ctrl+X` refuses a remote or
    /// in-archive panel. A cut that cannot move anything must say so rather
    /// than paste a copy in silence.
    fn fm_cut_local_only(&self) -> &str;
    /// Why a directory cannot be copied or moved into its own subtree.
    fn fm_copy_into_itself(&self, name: &str) -> String;
    fn git_operation_cancelled(&self) -> &str;

    // Modal buttons
    fn modal_ok(&self) -> &str;
    // Panel titles
    fn panel_help(&self) -> &str;
    fn panel_journal(&self) -> &str;
    fn panel_operations(&self) -> &str;

    // Operations panel
    fn no_active_operations(&self) -> &str;

    // Editor
    fn editor_close_unsaved(&self) -> &str;
    fn editor_close_unsaved_question(&self) -> &str;
    fn editor_save_and_close(&self) -> &str;
    fn editor_close_without_saving(&self) -> &str;
    fn editor_stop_editing(&self) -> &str;
    fn editor_save_and_view(&self) -> &str;
    fn editor_view_without_saving(&self) -> &str;
    fn editor_cancel(&self) -> &str;
    fn editor_close_external(&self) -> &str;
    fn editor_close_external_question(&self) -> &str;
    /// Suffix of an editor tab's title while its file changed on disk.
    fn editor_title_changed_on_disk(&self) -> &str;
    fn editor_remote_changed_question(&self) -> &str;
    fn editor_overwrite_disk(&self) -> &str;
    fn editor_keep_disk_close(&self) -> &str;
    fn editor_reload_into_editor(&self) -> &str;
    fn editor_close_conflict(&self) -> &str;
    fn editor_close_conflict_question(&self) -> &str;
    fn editor_reload_from_disk(&self) -> &str;
    fn editor_file_opened(&self, filename: &str) -> String;
    fn editor_search_match_info(&self, current: usize, total: usize) -> String;
    fn editor_search_no_matches(&self) -> &str;
    fn editor_deletion_marker(&self, count: usize) -> String;

    // File manager
    fn fm_goto_title(&self) -> &str;
    fn fm_goto_prompt(&self) -> &str;
    fn connection_cancelled_title(&self) -> &str;
    fn connection_error_title(&self) -> &str;
    fn vfs_reconnect(&self) -> &str;
    fn vfs_open_local(&self) -> &str;
    fn vfs_close_panel(&self) -> &str;
    /// SSH server key verification: the unknown-key question and the
    /// refusals of a changed or revoked key. `host` is `host` or
    /// `[host]:port`, the form `known_hosts` records.
    fn vfs_host_key_title(&self) -> &str;
    fn vfs_host_key_unknown(&self, host: &str) -> String;
    fn vfs_host_key_host(&self) -> &str;
    fn vfs_host_key_type(&self) -> &str;
    fn vfs_host_key_fingerprint(&self) -> &str;
    fn vfs_host_key_remember(&self) -> &str;
    fn vfs_host_key_once(&self) -> &str;
    fn vfs_host_key_changed_title(&self) -> &str;
    fn vfs_host_key_changed(&self, host: &str, location: &str) -> String;
    fn vfs_host_key_changed_session(&self, host: &str) -> String;
    fn vfs_host_key_revoked(&self, host: &str, location: &str) -> String;
    fn vfs_host_key_strict(&self, host: &str, fingerprint: &str) -> String;
    fn db_reconnect(&self) -> &str;
    fn db_close_panel(&self) -> &str;
    fn connection_timeout_title(&self) -> &str;
    fn connection_timeout_message(&self) -> &str;

    // Terminal
    // Git status
    // Application quit
    fn app_quit_confirm(&self) -> &str;
    fn app_quit_title(&self) -> &str;

    // Errors
    // Help modal
    fn help_global_keys(&self) -> &str;
    fn help_file_manager_keys(&self) -> &str;
    fn help_editor_keys(&self) -> &str;
    fn help_terminal_keys(&self) -> &str;
    // Help key descriptions
    fn help_desc_menu(&self) -> &str;
    fn help_desc_quit(&self) -> &str;
    fn help_desc_help(&self) -> &str;
    fn help_desc_close_panel(&self) -> &str;
    fn help_desc_escape_close(&self) -> &str;
    fn help_desc_select(&self) -> &str;
    fn help_desc_new_terminal(&self) -> &str;
    fn help_desc_home(&self) -> &str;
    fn help_desc_end(&self) -> &str;
    fn help_desc_page_scroll(&self) -> &str;
    fn help_desc_create_file(&self) -> &str;
    fn help_desc_create_dir(&self) -> &str;
    fn help_desc_copy(&self) -> &str;
    fn help_desc_move(&self) -> &str;
    fn help_desc_rename(&self) -> &str;
    // Help section headers
    fn help_section_panels(&self) -> &str;
    fn help_section_git_status(&self) -> &str;
    fn help_section_navigation(&self) -> &str;
    fn help_section_git_diff(&self) -> &str;
    fn help_section_git_log(&self) -> &str;

    // Additional help key descriptions
    fn help_desc_new_file_manager(&self) -> &str;
    fn help_desc_new_editor(&self) -> &str;
    fn help_desc_new_journal(&self) -> &str;
    fn help_desc_open_preferences(&self) -> &str;
    fn help_desc_open_projects(&self) -> &str;
    fn help_desc_open_git_status(&self) -> &str;
    fn help_desc_open_outline(&self) -> &str;
    fn help_desc_open_agent(&self) -> &str;
    fn help_desc_open_diagnostics(&self) -> &str;
    fn help_desc_open_git_log(&self) -> &str;
    fn help_desc_toggle_stack(&self) -> &str;
    fn help_desc_swap_left(&self) -> &str;
    fn help_desc_swap_right(&self) -> &str;
    fn help_desc_panel_action_menu(&self) -> &str;
    // Panel action context menu (short labels)
    fn panel_action_close(&self) -> &str;
    fn panel_action_split(&self) -> &str;
    fn panel_action_merge(&self) -> &str;
    fn panel_action_move_left(&self) -> &str;
    fn panel_action_move_right(&self) -> &str;
    fn panel_action_move_up(&self) -> &str;
    fn panel_action_move_down(&self) -> &str;
    fn help_desc_move_first(&self) -> &str;
    fn help_desc_move_last(&self) -> &str;
    fn help_desc_resize_smaller(&self) -> &str;
    fn help_desc_resize_larger(&self) -> &str;
    fn help_desc_toggle_fullscreen_panel(&self) -> &str;
    fn help_desc_panel_grow_vertical(&self) -> &str;
    fn help_desc_panel_shrink_vertical(&self) -> &str;
    fn help_desc_prev_group(&self) -> &str;
    fn help_desc_next_group(&self) -> &str;
    fn help_desc_prev_panel(&self) -> &str;
    fn help_desc_next_panel(&self) -> &str;
    fn help_desc_goto_panel(&self) -> &str;
    fn help_desc_cycle_project(&self) -> &str;
    fn help_desc_goto_project(&self) -> &str;
    fn help_desc_save_as(&self) -> &str;
    fn help_desc_reload(&self) -> &str;
    fn help_desc_duplicate_line(&self) -> &str;
    fn help_desc_delete_line(&self) -> &str;
    fn help_desc_toggle_comment(&self) -> &str;
    fn help_desc_search_next(&self) -> &str;
    fn help_desc_search_prev(&self) -> &str;
    fn help_desc_replace(&self) -> &str;
    fn help_desc_replace_current(&self) -> &str;
    fn help_desc_replace_all(&self) -> &str;
    // LSP help descriptions
    fn help_desc_trigger_completion(&self) -> &str;
    fn help_desc_show_hover(&self) -> &str;
    fn help_desc_goto_definition(&self) -> &str;
    fn help_desc_find_references(&self) -> &str;
    fn help_desc_rename_symbol(&self) -> &str;
    fn help_desc_code_action(&self) -> &str;
    // Debugging
    fn help_desc_toggle_breakpoint(&self) -> &str;
    fn help_desc_start_debug(&self) -> &str;
    fn help_desc_clear_breakpoints(&self) -> &str;
    fn help_desc_configure_debug(&self) -> &str;
    // Git changes in the editor's gutter
    fn help_desc_next_change(&self) -> &str;
    fn help_desc_prev_change(&self) -> &str;
    fn help_desc_stage_change(&self) -> &str;
    fn help_desc_unstage_change(&self) -> &str;
    fn help_desc_revert_change(&self) -> &str;
    // Editor and terminal text handed to the agent
    fn help_desc_send_to_agent(&self) -> &str;
    // Terminal shell integration: commands the shell marks
    fn help_desc_prev_prompt(&self) -> &str;
    fn help_desc_next_prompt(&self) -> &str;
    fn help_desc_copy_command_output(&self) -> &str;
    fn help_desc_fold(&self) -> &str;
    fn help_desc_unfold(&self) -> &str;
    fn help_desc_fold_all(&self) -> &str;
    fn help_desc_unfold_all(&self) -> &str;
    fn vim_hint_first_line(&self) -> &str;
    fn vim_hint_screen_lines(&self) -> &str;
    fn vim_hint_toggle_fold(&self) -> &str;
    fn vim_hint_panels(&self) -> &str;
    fn vim_hint_whole_line(&self) -> &str;
    fn vim_hint_words(&self) -> &str;
    fn vim_hint_line_ends(&self) -> &str;
    fn vim_hint_chars(&self) -> &str;
    fn vim_hint_lines(&self) -> &str;
    fn vim_hint_file_lines(&self) -> &str;
    fn terminal_no_command_output(&self) -> &str;
    fn terminal_command_output_copied(&self, lines: usize) -> String;
    fn editor_folded_lines(&self, lines: usize) -> String;
    fn agent_mention_selection(&self) -> &str;
    fn agent_mention_term(&self) -> &str;
    fn agent_snippet_no_selection(&self) -> &str;
    fn agent_snippet_no_editor(&self) -> &str;
    fn agent_snippet_no_terminal(&self) -> &str;
    fn agent_snippet_empty_terminal(&self) -> &str;
    fn editor_no_change_here(&self) -> &str;
    fn editor_no_changes(&self) -> &str;
    fn editor_stage_failed_fmt(&self, error: &str) -> String;
    fn editor_unstage_failed_fmt(&self, error: &str) -> String;
    fn editor_revert_failed_fmt(&self, error: &str) -> String;
    fn debug_select_title(&self) -> &str;
    fn debug_no_native_debugger(&self) -> &str;
    fn debug_no_delve(&self) -> &str;
    fn debug_setup_title(&self) -> &str;
    fn debug_setup_name(&self) -> &str;
    fn debug_setup_program(&self) -> &str;
    fn debug_setup_build(&self) -> &str;
    fn debug_setup_debugger(&self) -> &str;
    fn debug_setup_debugger_args(&self) -> &str;
    fn debug_setup_no_program(&self) -> &str;
    fn debug_breakpoints_cleared(&self) -> &str;
    fn debug_session_running(&self) -> &str;
    fn debug_panel_title(&self) -> &str;
    fn debug_section_stack(&self) -> &str;
    fn debug_section_variables(&self) -> &str;
    fn debug_section_output(&self) -> &str;
    fn debug_status_building(&self) -> &str;
    fn debug_status_starting(&self) -> &str;
    fn debug_status_running(&self) -> &str;
    fn debug_status_ended(&self) -> &str;
    fn debug_no_session(&self) -> &str;
    fn debug_no_frames(&self) -> &str;
    fn debug_hints(&self) -> &str;
    fn debug_evaluate_prompt(&self) -> &str;

    // LSP rename flow status messages
    fn lsp_rename_no_identifier(&self) -> &str;
    fn lsp_rename_unsaved_file(&self) -> &str;
    fn lsp_rename_no_changes(&self) -> &str;
    fn lsp_restart_server(&self) -> &str;
    fn lsp_restart_no_server(&self) -> &str;
    fn lsp_rename_result(&self, count: usize) -> String;

    fn help_desc_word_nav(&self) -> &str;
    fn help_desc_paragraph_nav(&self) -> &str;
    fn help_desc_view_file(&self) -> &str;
    fn help_desc_edit_file(&self) -> &str;
    fn help_desc_toggle_hidden(&self) -> &str;
    fn help_desc_open_external(&self) -> &str;
    fn help_desc_delete_generic(&self) -> &str;
    fn help_desc_trash(&self) -> &str;
    fn help_desc_delete_permanently(&self) -> &str;
    fn help_desc_open_bookmark_add(&self) -> &str;
    fn help_desc_command_palette(&self) -> &str;
    fn help_desc_open_path(&self) -> &str;
    fn help_desc_stage_file(&self) -> &str;
    fn help_desc_unstage_file(&self) -> &str;
    fn help_desc_scroll_up(&self) -> &str;
    fn help_desc_scroll_down(&self) -> &str;
    fn help_desc_scroll_top(&self) -> &str;
    fn help_desc_scroll_bottom(&self) -> &str;

    // Navigation help descriptions (static keys)
    fn help_desc_move_up(&self) -> &str;
    fn help_desc_move_down(&self) -> &str;
    fn help_desc_scroll_half_up(&self) -> &str;

    // Git Diff help descriptions (static keys)
    fn help_desc_toggle_collapse(&self) -> &str;
    fn help_desc_toggle_all_folds(&self) -> &str;
    fn help_desc_open_file_editor(&self) -> &str;

    // Git Log help descriptions (static keys)
    fn help_desc_view_commit_diff(&self) -> &str;

    // Additional help descriptions (missing entries audit)
    fn help_desc_new_project(&self) -> &str;
    fn help_desc_save(&self) -> &str;
    fn help_desc_undo(&self) -> &str;
    fn help_desc_redo(&self) -> &str;
    fn help_desc_search(&self) -> &str;
    fn help_desc_search_content(&self) -> &str;
    fn help_desc_search_replace(&self) -> &str;
    fn help_desc_toggle_hex(&self) -> &str;
    fn help_desc_select_all(&self) -> &str;
    fn help_desc_refresh(&self) -> &str;
    fn help_desc_go_parent(&self) -> &str;
    fn help_desc_go_home_dir(&self) -> &str;
    fn help_desc_switch_directory(&self) -> &str;
    fn help_desc_go_to_path(&self) -> &str;
    fn help_desc_edit_copy(&self) -> &str;
    fn help_desc_edit_cut(&self) -> &str;
    fn help_desc_edit_paste(&self) -> &str;
    fn help_desc_view_diff(&self) -> &str;
    fn help_desc_revert(&self) -> &str;
    fn help_desc_scroll_half_down(&self) -> &str;
    fn help_desc_toggle_stage(&self) -> &str;
    fn help_desc_discard_hunk(&self) -> &str;
    fn help_desc_undo_discard(&self) -> &str;
    fn help_desc_select_lines(&self) -> &str;
    fn help_desc_prev_hunk(&self) -> &str;
    fn help_desc_next_hunk(&self) -> &str;
    fn help_desc_keep_all(&self) -> &str;
    fn help_desc_reject_all(&self) -> &str;
    fn help_desc_tree_search(&self) -> &str;
    fn help_desc_expand_dir(&self) -> &str;
    fn help_desc_collapse_dir(&self) -> &str;
    fn help_desc_word_select(&self) -> &str;
    fn help_desc_paragraph_select(&self) -> &str;
    fn help_desc_switch_focus(&self) -> &str;
    fn help_desc_open_in_browser(&self) -> &str;

    // Help sections for additional panels
    fn help_section_diagnostics(&self) -> &str;
    fn help_section_operations(&self) -> &str;
    fn help_section_outline(&self) -> &str;
    fn help_section_references(&self) -> &str;
    fn help_section_image(&self) -> &str;
    fn help_section_database(&self) -> &str;
    fn help_desc_db_sort(&self) -> &str;
    fn help_desc_db_filter(&self) -> &str;
    fn help_desc_db_clear_filter(&self) -> &str;
    fn help_desc_db_detail(&self) -> &str;
    fn help_desc_db_copy_row(&self) -> &str;
    fn help_desc_toggle_filter(&self) -> &str;
    fn help_desc_pause_resume(&self) -> &str;
    fn help_desc_cancel_operation(&self) -> &str;
    fn help_desc_navigate(&self) -> &str;
    fn help_desc_copy_name(&self) -> &str;
    fn help_desc_close_image(&self) -> &str;
    fn help_desc_image_zoom(&self) -> &str;
    fn help_desc_image_fit(&self) -> &str;
    fn help_desc_image_pan(&self) -> &str;
    fn help_desc_vim_panel_nav(&self) -> &str;
    fn help_section_agent(&self) -> &str;
    fn help_desc_agent_send(&self) -> &str;
    fn help_desc_agent_newline(&self) -> &str;
    fn help_desc_agent_esc(&self) -> &str;
    fn help_desc_agent_tab(&self) -> &str;
    fn help_desc_agent_mode(&self) -> &str;
    fn help_desc_agent_fold_all(&self) -> &str;
    fn help_desc_agent_history(&self) -> &str;
    fn help_desc_agent_shell(&self) -> &str;
    fn help_desc_agent_scroll(&self) -> &str;
    fn help_desc_agent_jump(&self) -> &str;
    fn help_desc_agent_copy(&self) -> &str;
    fn help_desc_agent_save(&self) -> &str;
    fn help_desc_agent_chat_fold(&self) -> &str;
    fn help_desc_agent_chat_open(&self) -> &str;
    fn help_desc_agent_chat_open_external(&self) -> &str;
    fn help_desc_agent_rename(&self) -> &str;
    fn help_desc_agent_info(&self) -> &str;
    fn help_desc_agent_rewind(&self) -> &str;
    fn help_desc_agent_fork(&self) -> &str;
    fn help_desc_agent_switch(&self) -> &str;
    fn help_desc_agent_search_sessions(&self) -> &str;
    fn help_desc_agent_new(&self) -> &str;
    fn help_desc_agent_delete(&self) -> &str;
    fn help_section_viewers(&self) -> &str;
    fn help_desc_viewer_toggle(&self) -> &str;
    fn help_desc_viewer_search(&self) -> &str;
    fn help_desc_viewer_reload(&self) -> &str;
    fn help_desc_viewer_copy(&self) -> &str;
    fn help_desc_viewer_follow(&self) -> &str;
    fn help_desc_viewer_external(&self) -> &str;
    fn help_desc_viewer_history(&self) -> &str;

    // File operation status
    fn status_file_created(&self, name: &str) -> String;
    fn status_dir_created(&self, name: &str) -> String;
    fn fm_pack_prompt(&self, name: &str) -> String;
    fn fm_pack_prompt_multiple(&self, count: usize) -> String;
    fn fm_pack_unknown_format(&self, name: &str) -> String;
    fn fm_pack_exists(&self, name: &str) -> String;
    fn fm_unpack_prompt(&self, name: &str) -> String;
    fn fm_unpack_prompt_multiple(&self, count: usize) -> String;
    /// Confirms unpacking into a directory that already holds files.
    fn fm_unpack_not_empty(&self, dir: &str) -> String;
    /// Operations panel: an unpack failed; `error` is already localized.
    fn op_unpack_failed(&self, name: &str, error: &str) -> String;
    /// Operations panel: a pack failed; `error` is already localized.
    fn op_pack_failed(&self, name: &str, error: &str) -> String;
    fn fm_archive_password_prompt(&self, name: &str) -> String;
    /// Re-asks after the archive rejected the password.
    fn fm_archive_password_wrong(&self, name: &str) -> String;
    fn vault_password_prompt(&self, target: &str) -> String;
    fn vault_stored_refused(&self, target: &str) -> String;
    fn vault_password_refused(&self, target: &str) -> String;
    fn vault_error(&self, error: &str) -> String;
    /// A renamed connection's API key could not follow it: the vault was
    /// not unlocked.
    fn vault_api_key_not_moved(&self, from: &str, to: &str) -> String;
    fn git_username_prompt(&self, target: &str) -> String;
    fn status_vfs_connecting(&self, host: &str) -> String;
    /// Status while an archive's table of contents is read.
    fn status_vfs_opening(&self, name: &str) -> String;
    /// "3 items": the source of an operation over several entries.
    fn status_item_count(&self, count: usize) -> String;
    fn status_file_saved(&self, name: &str) -> String;
    fn status_error_save(&self, error: &str) -> String;
    fn status_file_reloaded(&self) -> &str;
    fn status_error_reload(&self, error: &str) -> String;
    fn binary_save_before_text_view(&self) -> &str;
    fn panel_close_unsaved_question(&self) -> &str;
    fn editor_force_saved(&self) -> &str;
    fn editor_nothing_to_copy(&self) -> &str;
    fn editor_not_utf8(&self) -> &str;
    fn editor_encoding_not_utf8(&self) -> &str;
    fn mermaid_flowchart_not_laid_out(&self) -> &str;
    fn mermaid_kind_not_rendered(&self) -> &str;
    fn mermaid_not_recognized(&self) -> &str;
    fn references_none(&self) -> &str;
    fn fm_search_no_matches(&self) -> &str;
    fn binary_open_failed_fmt(&self, error: &str) -> String;
    /// A viewer that could not open its file or page.
    fn open_failed_fmt(&self, error: &str) -> String;
    fn editor_force_save_failed_fmt(&self, error: &str) -> String;
    fn editor_clipboard_error_fmt(&self, error: &str) -> String;
    fn editor_replace_failed_fmt(&self, error: &str) -> String;
    fn status_copied_fmt(&self, text: &str) -> String;
    /// The editor's note after a copy: the text's start and its length.
    fn editor_copied_fmt(&self, preview: &str, count: usize) -> String;
    fn status_error_open_file(&self, name: &str, error: &str) -> String;
    fn status_opening_external(&self, name: &str) -> String;

    // Action words
    // Modal titles
    fn modal_copy_single_title(&self, name: &str) -> String;
    fn modal_copy_multiple_title(&self, count: usize) -> String;
    fn modal_move_single_title(&self, name: &str) -> String;
    fn modal_move_multiple_title(&self, count: usize) -> String;
    fn modal_create_file_title(&self) -> &str;
    fn modal_create_dir_title(&self) -> &str;
    fn modal_delete_single_title(&self, name: &str) -> String;
    fn modal_delete_multiple_title(&self, count: usize) -> String;
    fn modal_trash_single_title(&self, name: &str) -> String;
    fn modal_trash_multiple_title(&self, count: usize) -> String;
    fn modal_save_as_title(&self) -> &str;

    // Batch results
    fn batch_result_file_copied(&self) -> &str;
    fn batch_result_file_moved(&self) -> &str;
    fn batch_result_error_copy(&self) -> &str;
    fn batch_result_error_move(&self) -> &str;
    fn batch_result_copied(&self) -> &str;
    fn batch_result_moved(&self) -> &str;
    fn batch_result_skipped_fmt(&self, count: usize) -> String;
    fn batch_result_errors_fmt(&self, count: usize) -> String;

    // Menu
    fn menu_projects(&self) -> &str;
    fn menu_windows(&self) -> &str;
    fn menu_commands(&self) -> &str;
    fn menu_commands_add(&self) -> &str;

    // Command parameters modal
    fn command_params_title(&self) -> &str;
    fn command_params_run(&self) -> &str;
    fn command_params_cancel(&self) -> &str;
    fn command_run_label_fmt(&self, name: &str) -> String;
    fn command_confirm_project_title(&self) -> &str;
    fn command_confirm_project_fmt(&self, name: &str, command: &str) -> String;
    fn lsp_trust_title(&self) -> &str;
    fn lsp_trust_fmt(&self, server: &str, root: &str) -> String;

    // Command config modal (create/edit)
    fn command_config_label_command(&self) -> &str;
    fn command_config_label_group(&self) -> &str;
    fn command_config_label_display_name(&self) -> &str;
    fn command_config_label_mode(&self) -> &str;
    fn command_config_label_hotkey(&self) -> &str;
    fn command_config_project_checkbox(&self) -> &str;
    /// Where the command runs: checked is the project root, unchecked the
    /// focused panel's folder.
    fn command_config_cwd_checkbox(&self) -> &str;
    fn command_config_hotkey_invalid(&self) -> &str;
    fn command_config_hotkey_conflict(&self) -> &str;
    fn command_config_button_create(&self) -> &str;
    fn command_config_button_save(&self) -> &str;
    fn command_config_button_cancel(&self) -> &str;
    fn command_config_mode_terminal(&self) -> &str;
    fn command_config_mode_background(&self) -> &str;
    fn command_config_mode_report(&self) -> &str;

    fn menu_options(&self) -> &str;
    fn menu_quit(&self) -> &str;
    fn menu_bookmarks(&self) -> &str;

    // AI menu (agents / sessions / skills / prompts, with CRUD)
    fn menu_ai(&self) -> &str;
    fn menu_ai_agents(&self) -> &str;
    fn menu_ai_sessions(&self) -> &str;
    fn menu_ai_skills(&self) -> &str;
    fn menu_ai_prompts(&self) -> &str;
    fn menu_ai_new_project(&self) -> &str;
    fn menu_ai_new_global(&self) -> &str;
    fn ai_create_agent_title(&self) -> &str;
    fn ai_create_skill_title(&self) -> &str;
    fn ai_create_prompt_title(&self) -> &str;
    fn ai_rename_title(&self) -> &str;
    fn ai_delete_title(&self) -> &str;
    fn ai_name_hint(&self) -> &str;
    fn ai_name_invalid(&self) -> &str;
    fn ai_name_exists(&self) -> &str;
    fn ai_empty(&self) -> &str;
    fn ai_delete_location_title(&self) -> &str;
    fn ai_sessions_open(&self) -> &str;
    fn ai_session_untitled(&self) -> &str;

    // Diagram (Mermaid / editor "view as diagram") menu + status
    fn menu_copy_diagram(&self) -> &str;
    fn menu_save_diagram_as(&self) -> &str;
    fn menu_view_as_diagram(&self) -> &str;
    fn status_no_diagram_symbols(&self) -> &str;
    fn status_diagram_copied(&self, lines: usize) -> String;

    // HTML viewer menu
    fn menu_save_page_as_markdown(&self) -> &str;
    fn viewer_loading(&self) -> &str;

    // Bookmarks submenu
    fn bookmarks_add_bookmark(&self) -> &str;
    fn bookmarks_no_bookmarks(&self) -> &str;
    fn bookmarks_add_title(&self) -> &str;
    fn bookmarks_add_path(&self) -> &str;
    fn bookmarks_add_description(&self) -> &str;
    fn bookmarks_add_group(&self) -> &str;
    fn bookmarks_add_project(&self) -> &str;
    // Tools submenu
    fn tools_files(&self) -> &str;
    fn tools_terminal(&self) -> &str;
    fn tools_editor(&self) -> &str;
    fn tools_git_status(&self) -> &str;
    fn tools_git_log(&self) -> &str;
    fn stash_new(&self) -> &str;
    fn stash_include_untracked(&self) -> &str;
    fn stash_created(&self) -> &str;
    fn stash_changes(&self) -> &str;
    fn stash_files(&self) -> &str;
    fn stash_more(&self) -> &str;
    fn stash_pop(&self) -> &str;
    fn stash_apply(&self) -> &str;
    fn stash_drop(&self) -> &str;
    fn stash_diff(&self) -> &str;
    fn git_stash_button(&self) -> &str;
    fn tools_journal(&self) -> &str;
    fn tools_diagnostics(&self) -> &str;
    fn tools_operations(&self) -> &str;
    fn tools_outline(&self) -> &str;
    /// Tools menu: coding agent panel
    fn tools_agent(&self) -> &str;
    /// Agent panel title prefix
    fn panel_agent(&self) -> &str;
    /// Agent panel context menu: rename the conversation
    fn agent_rename(&self) -> &str;
    fn agent_delete_session(&self) -> &str;
    /// Prompt shown when renaming an agent conversation
    fn agent_rename_prompt(&self) -> &str;
    /// Agent panel context menu: open an earlier session
    fn agent_resume(&self) -> &str;
    /// Status message when the project has no saved agent sessions
    fn agent_no_sessions(&self) -> &str;
    /// Status message when the agent panel has no model configured
    fn agent_not_configured(&self) -> &str;
    /// Agent panel: open the model picker
    fn agent_change_model(&self) -> &str;
    /// Agent panel: open the permission-mode picker
    fn agent_change_mode(&self) -> &str;
    fn agent_change_reasoning(&self) -> &str;
    fn agent_change_option(&self) -> &str;
    /// Prompt asking for a model id by hand
    fn agent_model_prompt(&self) -> &str;
    /// Model picker: last entry, type an id instead
    fn agent_model_other(&self) -> &str;
    /// Status message while the model list is fetched
    fn agent_models_loading(&self) -> &str;
    /// Permission-mode picker: ask
    fn agent_mode_ask(&self) -> &str;
    /// Permission-mode picker: plan (read only and the web, plan first)
    fn agent_mode_plan(&self) -> &str;
    /// Permission-mode picker: edit
    fn agent_mode_edit(&self) -> &str;
    /// Permission-mode picker: configured
    fn agent_mode_configured(&self) -> &str;
    /// Permission-mode picker: auto (a reviewer model decides)
    fn agent_mode_auto(&self) -> &str;
    /// Permission-mode picker: all
    fn agent_mode_all(&self) -> &str;
    /// Transcript: who decided a tool call (rules denied)
    fn agent_perm_note_rules_denied(&self) -> &str;
    /// Transcript: who decided a tool call (plan)
    fn agent_perm_note_plan(&self) -> &str;
    /// Transcript: who decided a tool call (hook allowed)
    fn agent_perm_note_hook_allowed(&self) -> &str;
    /// Transcript: who decided a tool call (hook denied)
    fn agent_perm_note_hook_denied(&self) -> &str;
    /// Transcript: who decided a tool call (reviewer allowed)
    fn agent_perm_note_reviewer_allowed_fmt(&self, reason: &str) -> String;
    /// Transcript: who decided a tool call (reviewer blocked)
    fn agent_perm_note_reviewer_blocked_fmt(&self, reason: &str) -> String;
    /// Transcript: who decided a tool call (unattended)
    fn agent_perm_note_unattended(&self) -> &str;
    /// Transcript: who decided a tool call (user once)
    fn agent_perm_note_user_once(&self) -> &str;
    fn agent_perm_note_user_ran(&self) -> &str;
    /// Transcript: who decided a tool call (user session)
    fn agent_perm_note_user_session(&self) -> &str;
    /// Transcript: who decided a tool call (user project)
    fn agent_perm_note_user_project(&self) -> &str;
    /// Transcript: who decided a tool call (user global)
    fn agent_perm_note_user_global(&self) -> &str;
    /// Transcript: who decided a tool call (user denied)
    fn agent_perm_note_user_denied(&self) -> &str;
    /// Transcript: who decided a tool call (user denied session)
    fn agent_perm_note_user_denied_session(&self) -> &str;
    /// Transcript: who decided a tool call (user denied reason)
    fn agent_perm_note_user_denied_reason_fmt(&self, reason: &str) -> String;
    /// Agent panel context menu and `/usage`: the session-info modal title
    fn agent_session_info(&self) -> &str;
    /// Buttons under the view of a delegate shown over the layout.
    fn agent_view_dock(&self) -> &str;
    fn agent_view_take_over(&self) -> &str;
    fn agent_view_stop(&self) -> &str;

    // Agent panel — permission card
    /// The permission card's title: what the agent wants to run (`{tool}`)
    fn agent_permission_run_fmt(&self, tool: &str) -> String;
    /// Permission answer: allow this one call
    fn agent_perm_allow_once(&self) -> &str;
    /// Permission answer: allow it for the rest of the session
    fn agent_perm_allow_session(&self) -> &str;
    /// Permission answer: allow it always (a rule is saved)
    fn agent_perm_allow_always(&self) -> &str;
    /// Permission card: allow always, recorded in the global configuration.
    fn agent_perm_allow_always_global(&self) -> &str;
    /// Permission answer: refuse this call
    fn agent_perm_deny(&self) -> &str;
    /// Permission card: deny for the rest of this session.
    fn agent_perm_deny_session(&self) -> &str;
    /// Permission card, second step: title of the list of how far a
    /// lasting rule reaches.
    fn agent_perm_scope_title(&self) -> &str;
    /// Permission card, second step: what `./**` stands for.
    fn agent_perm_scope_project(&self) -> &str;
    /// Permission card: a part of a command answered for this call only,
    /// since no rule can stand for it.
    fn agent_perm_part_once(&self) -> &str;
    /// Permission card: refuse and give the agent a reason
    fn agent_perm_deny_reason(&self) -> &str;
    /// Permission card: cancel and stop the run
    fn agent_perm_stop(&self) -> &str;

    // Agent panel — the model's question card
    /// Question card title: the agent asks the user something
    fn agent_question_title(&self) -> &str;
    /// Question card: the row for an answer typed by the user
    fn agent_question_own_answer(&self) -> &str;
    /// Question card: decline to answer and stop the run
    fn agent_question_decline(&self) -> &str;
    /// Question card: confirm the choices of a multi-select question
    fn agent_question_submit(&self) -> &str;

    // Agent panel — delete-session confirmation
    /// The delete-session card's question (`{label}` is the session)
    fn agent_delete_confirm_fmt(&self, label: &str) -> String;
    /// The card under a write of an HTML, Markdown or Mermaid file
    /// (`{kind}` is the viewer: `HTML`, `Markdown`, `Mermaid`)
    fn agent_open_artifact_fmt(&self, kind: &str) -> String;
    /// Agent delete confirmation: how an unnamed session is named in it.
    fn agent_delete_this_session(&self) -> &str;

    // Agent panel — fork-session confirmation
    /// The `[≡]` menu's Fork session entry (also `F5` and `/fork`).
    fn agent_fork_session(&self) -> &str;
    /// The fork-session card's question (`{label}` is the session)
    fn agent_fork_confirm_fmt(&self, label: &str) -> String;
    /// Fork confirmation: how an unnamed session is named in it.
    fn agent_fork_this_session(&self) -> &str;
    /// Why `/fork` did nothing: the panel has no session log.
    fn agent_notice_fork_no_session(&self) -> &str;
    /// The fork could not be made (`{error}` says why).
    fn agent_notice_cannot_fork_fmt(&self, error: &str) -> String;

    // Agent panel — undo confirmation
    /// The undo card's question (`{changed}` names the changed files)
    fn agent_undo_confirm_fmt(&self, changed: &str) -> String;
    /// The undo card's summary of several changed files (`{count}`, `{files}`)
    fn agent_undo_changed_files_fmt(&self, count: usize, files: &str) -> String;
    /// Undo card: confirm restoring the files and rewinding
    fn agent_undo_restore(&self) -> &str;
    /// Undo card: cancel, keeping everything
    fn agent_undo_keep(&self) -> &str;
    fn agent_rewind_conversation_only(&self) -> &str;
    fn agent_rewind_files_only(&self) -> &str;

    // Agent panel — plan-mode carry-out card
    /// The plan card's question when the plan is ready
    fn agent_plan_carry_title(&self) -> &str;
    /// Plan card: carry it out in the mode it was planned from, with the
    /// exploration cleared from the context
    fn agent_plan_clean_mode_fmt(&self, mode: &str) -> String;
    /// Plan card: carry it out in the mode it was planned from
    fn agent_plan_mode_fmt(&self, mode: &str) -> String;
    /// Plan card: carry it out, accepting edits
    fn agent_plan_accept_edits(&self) -> &str;
    /// Plan card: cancel and keep planning
    fn agent_plan_keep(&self) -> &str;

    // Agent panel — handoff-ready card
    /// The handoff card's title once the brief is ready
    fn agent_handoff_ready_title(&self) -> &str;
    /// Handoff card: save the brief to HANDOFF.md and stop
    fn agent_handoff_save(&self) -> &str;
    /// Handoff card: start a new session from the brief
    fn agent_handoff_new_session(&self) -> &str;
    /// Handoff card: dismiss without saving
    fn agent_handoff_dismiss(&self) -> &str;

    // Agent panel — project command confirmation
    /// The card's question before running a project command (`{name}`, `{path}`)
    fn agent_command_run_title_fmt(&self, name: &str, path: &str) -> String;
    /// Command card: run this one time
    fn agent_cmd_run_once(&self) -> &str;
    /// Command card: run for the rest of the session
    fn agent_cmd_run_session(&self) -> &str;
    /// Command card: run always (a rule is saved)
    fn agent_cmd_run_always(&self) -> &str;
    /// Command card: do not run
    fn agent_cmd_dont_run(&self) -> &str;

    // Agent panel — `/`-command completion descriptions
    fn agent_cmd_desc_compact(&self) -> &str;
    fn agent_cmd_desc_undo(&self) -> &str;
    fn agent_cmd_desc_changes(&self) -> &str;
    /// Agent panel menu: open the review of the agent's changes
    fn agent_review_changes(&self) -> &str;
    fn agent_cmd_desc_new(&self) -> &str;
    fn agent_cmd_desc_fork(&self) -> &str;
    fn agent_cmd_desc_clear(&self) -> &str;
    fn agent_cmd_desc_rename(&self) -> &str;
    fn agent_cmd_desc_pause(&self) -> &str;
    fn agent_cmd_desc_continue(&self) -> &str;
    fn agent_cmd_desc_loop(&self) -> &str;
    fn agent_cmd_desc_goal(&self) -> &str;
    fn agent_cmd_desc_handoff(&self) -> &str;
    fn agent_cmd_desc_usage(&self) -> &str;
    fn agent_cmd_desc_mcp(&self) -> &str;
    fn agent_save_chat(&self) -> &str;
    fn agent_export_you(&self) -> &str;
    fn agent_export_title(&self) -> &str;
    fn agent_notice_chat_empty(&self) -> &str;
    fn agent_toolset_buttons_hint(&self) -> &str;
    fn agent_hint_mcp(&self) -> &str;
    fn agent_notice_mcp_none(&self) -> &str;
    fn agent_notice_mcp_usage(&self) -> &str;
    fn agent_mcp_status_connecting(&self) -> &str;
    fn agent_mcp_status_needs_login(&self) -> &str;
    fn agent_cmd_desc_trust(&self) -> &str;
    fn agent_hint_trust(&self) -> &str;
    fn agent_mcp_status_needs_approval(&self) -> &str;
    fn agent_notice_trust_none(&self) -> &str;
    fn agent_mcp_status_signing_in(&self) -> &str;
    fn agent_cmd_desc_prompt(&self) -> &str;

    // Agent panel — transient notices (static)
    fn agent_notice_busy(&self) -> &str;
    fn agent_error_busy(&self) -> &str;
    fn agent_error_stopped(&self) -> &str;
    fn agent_error_unsupported(&self) -> &str;
    fn agent_cache_loss_switch(&self) -> &str;
    fn agent_cache_loss_resend(&self) -> &str;
    fn agent_cache_loss_cancel(&self) -> &str;
    fn agent_notice_delegates_running_fmt(&self, count: usize) -> String;
    fn agent_notice_no_log_to_name(&self) -> &str;
    fn agent_notice_nothing_to_pause(&self) -> &str;
    fn agent_notice_already_running(&self) -> &str;
    fn agent_notice_nothing_to_continue(&self) -> &str;
    fn agent_unfinished_title(&self) -> &str;
    /// The carry-on card: a delegated task left unfinished in its own log.
    fn agent_unfinished_delegate_fmt(&self, agent: &str, task: &str) -> String;
    /// The card asking to carry on the delegated tasks a panel left behind.
    fn agent_unfinished_delegates_title(&self) -> &str;
    /// The panel asked to carry its delegates on, and cannot: they stay where
    /// they are, in the session lists.
    fn agent_carry_failed_fmt(&self, agents: &str) -> String;
    /// The state strip: a delegated task left unfinished when termide closed.
    fn agent_strip_left_unfinished(&self) -> &str;
    /// A delegated task carried on after termide closed, answered at last.
    fn agent_restored_report_fmt(&self, agent: &str, text: &str) -> String;
    /// A delegated task carried on after termide closed, which failed.
    fn agent_restored_failed_fmt(&self, agent: &str, text: &str) -> String;
    /// Nowhere to return a carried-on delegate's answer: no panel holds the
    /// session that delegated it.
    fn agent_notice_no_parent_panel(&self) -> &str;
    /// The question put to the user once the agents have passed
    /// `ai.max_agent_messages` messages to one another without them: its
    /// header, its choices and what they mean.
    fn agent_hop_limit_header(&self) -> &str;
    fn agent_hop_limit_allow_description(&self) -> &str;
    fn agent_hop_limit_stop(&self) -> &str;
    fn agent_hop_limit_stop_description(&self) -> &str;
    /// The question itself (`{count}`: the messages passed)
    fn agent_hop_limit_question_fmt(&self, count: usize) -> String;
    /// The choice that allows `{count}` more
    fn agent_hop_limit_allow_fmt(&self, count: usize) -> String;
    /// Agent panel notice: a session opened with messages from other agents
    /// waiting in its log for the next request.
    fn agent_notice_held_messages_fmt(&self, count: usize) -> String;
    fn agent_unfinished_continue(&self) -> &str;
    fn agent_unfinished_drop(&self) -> &str;
    fn agent_unfinished_later(&self) -> &str;
    fn agent_unfinished_back_to_back(&self) -> &str;
    fn agent_run_cut_off(&self) -> &str;
    /// Agent transcript: what an answer the user stopped shows in place of
    /// an error.
    fn agent_run_cancelled(&self) -> &str;
    fn agent_close_confirm_working(&self) -> &str;
    fn agent_notice_loop_stopped(&self) -> &str;
    /// The panel's agent stopped the loop through its `jobs` tool.
    fn agent_notice_loop_stopped_by_agent(&self) -> &str;
    /// A judge checks whether the loop's stop condition (`until:`) is met.
    fn agent_notice_loop_checking(&self) -> &str;
    /// The judge found the loop's stop condition met: the loop ends.
    fn agent_notice_loop_met(&self) -> &str;
    /// The judge found the loop's stop condition out of reach: the loop ends.
    fn agent_notice_loop_unreachable(&self) -> &str;
    fn agent_notice_loop_usage(&self) -> &str;
    fn agent_notice_goal_stopped(&self) -> &str;
    fn agent_notice_goal_usage(&self) -> &str;
    fn agent_notice_goal_working(&self) -> &str;
    /// Agent panel state strip: the label of a message queued for the next turn.
    fn agent_state_queued(&self) -> &str;
    /// Agent panel state strip: the label of a message the running turn of
    /// an external agent already holds, logged once the turn takes it in.
    fn agent_state_sent(&self) -> &str;
    /// Agent panel state strip: the label of a pause asked for, not reached yet.
    fn agent_strip_pause(&self) -> &str;
    /// Agent panel state strip: when a pause asked for takes effect.
    fn agent_strip_after_step(&self) -> &str;
    /// Agent panel state strip: a delegated task held at the panel's pause.
    fn agent_strip_paused(&self) -> &str;
    /// Agent panel state strip: an agent's terminal session.
    fn agent_strip_terminal(&self) -> &str;
    /// Agent panel state strip: a terminal running nothing.
    fn agent_strip_idle(&self) -> &str;
    /// Agent panel state strip: the title of the agent's checklist, on the
    /// strip's top rule.
    fn agent_strip_checklist(&self) -> &str;
    /// Agent panel state strip: a terminal whose shell has exited.
    fn agent_strip_ended(&self) -> &str;
    /// Agent panel state strip: the delegates held at the panel's pause.
    fn agent_strip_pause_held_fmt(&self, count: usize) -> String;
    /// Agent panel state strip: a goal's judge deciding whether it is reached.
    fn agent_strip_checking(&self) -> &str;
    /// Agent panel state strip: when a failed request is tried again; the
    /// failure is the row's label.
    fn agent_strip_retry_at_fmt(&self, time: &str, left: &str) -> String;
    /// Agent panel state strip: the wait for a loop's next run.
    fn agent_strip_next_fmt(&self, wait: &str) -> String;
    /// Agent panel state strip: queued messages beyond the ones shown.
    fn agent_state_queued_more(&self, count: usize) -> String;
    fn agent_input_placeholder(&self) -> &str;
    fn agent_input_placeholder_shell(&self) -> &str;
    fn agent_info_session(&self) -> &str;
    fn agent_info_log(&self) -> &str;
    fn agent_info_agent(&self) -> &str;
    fn agent_info_provider(&self) -> &str;
    fn agent_info_model(&self) -> &str;
    fn agent_info_mode(&self) -> &str;
    fn agent_info_directory(&self) -> &str;
    fn agent_info_created(&self) -> &str;
    fn agent_info_last_active(&self) -> &str;
    fn agent_info_compactions(&self) -> &str;
    fn agent_info_messages(&self) -> &str;
    fn agent_info_tokens(&self) -> &str;
    fn agent_info_context(&self) -> &str;
    fn agent_info_output_cleaned(&self) -> &str;
    fn agent_info_spent_by(&self) -> &str;
    fn agent_info_by_model(&self) -> &str;
    fn agent_info_cache_hits(&self) -> &str;
    fn agent_info_thinking(&self) -> &str;
    fn agent_spender_main(&self) -> &str;
    fn agent_spender_subagent(&self) -> &str;
    fn agent_spender_reviewer(&self) -> &str;
    fn agent_spender_recall(&self) -> &str;
    fn agent_spender_compaction(&self) -> &str;
    fn agent_spender_goal_judge(&self) -> &str;
    fn agent_spender_handoff(&self) -> &str;
    fn agent_spender_tool(&self) -> &str;
    fn agent_spender_internal(&self) -> &str;
    fn agent_model_unknown(&self) -> &str;
    fn agent_info_context_parts(&self) -> &str;
    fn agent_info_by_tool(&self) -> &str;
    fn menu_ai_usage(&self) -> &str;
    fn usage_title(&self) -> &str;
    fn usage_scope_session(&self) -> &str;
    fn usage_scope_project(&self) -> &str;
    fn usage_scope_all(&self) -> &str;
    fn usage_period_today(&self) -> &str;
    fn usage_period_week(&self) -> &str;
    fn usage_period_month(&self) -> &str;
    fn usage_period_all(&self) -> &str;
    fn usage_hint(&self) -> &str;
    fn help_filter_placeholder(&self) -> &str;
    fn help_hint(&self) -> &str;
    fn usage_sessions(&self) -> &str;
    fn usage_by_day(&self) -> &str;
    fn usage_by_month(&self) -> &str;
    fn usage_by_agent(&self) -> &str;
    fn usage_by_project(&self) -> &str;
    fn usage_top_sessions(&self) -> &str;
    fn usage_nothing(&self) -> &str;
    fn usage_agent_unnamed(&self) -> &str;
    fn agent_context_system(&self) -> &str;
    fn agent_context_tools(&self) -> &str;
    fn agent_context_skills(&self) -> &str;
    fn agent_context_tool_output(&self) -> &str;
    fn agent_context_conversation(&self) -> &str;
    fn agent_context_summary(&self) -> &str;
    fn agent_context_agent(&self) -> &str;
    fn agent_tools_others(&self) -> &str;
    fn agent_chip_agent(&self) -> &str;
    fn agent_chip_mode(&self) -> &str;
    fn agent_chip_reasoning(&self) -> &str;
    fn agent_chip_options(&self) -> &str;
    fn agent_chip_tools(&self) -> &str;
    fn agent_chip_connection(&self) -> &str;
    fn agent_chip_model(&self) -> &str;
    fn agent_chip_on(&self) -> &str;
    fn agent_chip_off(&self) -> &str;
    fn agent_banner_connection(&self) -> &str;
    fn agent_banner_model(&self) -> &str;
    fn agent_banner_tools(&self) -> &str;
    fn agent_banner_cwd(&self) -> &str;
    fn agent_cwd_title(&self) -> &str;
    fn agent_banner_sessions(&self) -> &str;
    /// The prompt box's border title while it searches the banner's sessions.
    fn agent_session_search_title(&self) -> &str;
    fn agent_session_search_placeholder(&self) -> &str;
    /// The banner's list when the session search matches nothing.
    fn agent_session_search_empty(&self) -> &str;
    fn agent_project_command(&self) -> &str;
    /// A skill kept to the user (`disable-model-invocation`), with no description.
    fn agent_user_skill(&self) -> &str;
    fn agent_hint_loop(&self) -> &str;
    fn agent_hint_goal(&self) -> &str;
    fn agent_model_request_dropped(&self) -> &str;
    fn settings_header_appearance(&self) -> &str;
    fn settings_header_input(&self) -> &str;
    fn settings_header_layout(&self) -> &str;
    fn settings_header_notifications(&self) -> &str;
    fn settings_header_performance(&self) -> &str;
    fn settings_header_instance(&self) -> &str;
    fn settings_header_typing(&self) -> &str;
    fn settings_header_display(&self) -> &str;
    fn settings_header_search(&self) -> &str;
    fn settings_header_general(&self) -> &str;
    fn settings_header_timing(&self) -> &str;
    fn settings_header_servers(&self) -> &str;
    /// Settings modal: the heading of an LSP server's page.
    fn settings_header_server(&self) -> &str;
    fn settings_header_model(&self) -> &str;
    fn settings_header_permissions(&self) -> &str;
    fn settings_header_transcript(&self) -> &str;
    fn settings_header_web(&self) -> &str;
    fn settings_header_connections(&self) -> &str;
    fn settings_header_connection(&self) -> &str;
    fn settings_value_auto(&self) -> &str;
    fn settings_value_none(&self) -> &str;
    fn settings_value_unset(&self) -> &str;
    fn settings_value_no_limit(&self) -> &str;
    fn palette_category_panels(&self) -> &str;
    fn palette_category_git(&self) -> &str;
    fn palette_category_navigation(&self) -> &str;
    fn palette_category_panel_management(&self) -> &str;
    fn palette_category_application(&self) -> &str;
    fn palette_category_commands(&self) -> &str;
    fn palette_category_plugins(&self) -> &str;
    fn plugins_title(&self) -> &str;
    fn palette_plugins_status(&self) -> &str;
    fn palette_plugins_reload(&self) -> &str;
    fn plugins_state_ready(&self) -> &str;
    fn plugins_state_starting(&self) -> &str;
    fn plugins_state_gave_up(&self) -> &str;
    fn plugins_state_off(&self) -> &str;
    fn plugins_none(&self) -> &str;
    fn p4_cmd_edit(&self) -> &str;
    fn p4_cmd_revert(&self) -> &str;
    fn p4_cmd_diff(&self) -> &str;
    fn p4_opened_files(&self) -> &str;
    fn p4_sync_workspace(&self) -> &str;
    fn p4_login_title(&self) -> &str;
    fn p4_open_file_first(&self) -> &str;
    fn p4_project_not_in_workspace(&self) -> &str;
    fn p4_revert_add_modified(&self) -> &str;
    fn p4_revert_add(&self) -> &str;
    fn p4_revert_modified(&self) -> &str;
    fn p4_revert_edit(&self) -> &str;
    fn p4_open_for_add_title(&self) -> &str;
    fn p4_open_for_edit_title(&self) -> &str;
    fn p4_revert_title(&self) -> &str;
    fn p4_default_changelist(&self) -> &str;
    fn p4_action_open(&self) -> &str;
    fn p4_action_diff(&self) -> &str;
    fn p4_submit(&self) -> &str;
    fn p4_no_opened_files(&self) -> &str;
    fn p4_refresh(&self) -> &str;
    fn p4_submitted(&self) -> &str;
    fn p4_done(&self) -> &str;
    fn p4_submit_default_title(&self) -> &str;
    fn p4_change_description(&self) -> &str;
    fn p4_not_submitted(&self) -> &str;
    fn p4_needs_description(&self) -> &str;
    fn p4_no_files_picked(&self) -> &str;
    fn p4_status_not_in_depot(&self) -> &str;
    fn p4_status_locked(&self) -> &str;
    fn palette_plugins_restart_fmt(&self, name: &str) -> String;
    fn plugins_reloaded_fmt(&self, count: usize) -> String;
    fn plugins_state_cannot_start_fmt(&self, reason: &str) -> String;
    fn plugin_command_failed_fmt(&self, name: &str, command: &str, error: &str) -> String;
    fn p4_login_question_fmt(&self, error: &str) -> String;
    fn p4_not_in_workspace_fmt(&self, path: &str) -> String;
    fn p4_stop_editing_unsaved_fmt(&self, name: &str) -> String;
    fn p4_stop_editing_fmt(&self, name: &str) -> String;
    fn p4_save_then_stop_fmt(&self, action: &str) -> String;
    fn p4_discard_then_stop_fmt(&self, action: &str) -> String;
    fn p4_only_stop_fmt(&self, action: &str) -> String;
    fn p4_add_question_fmt(&self, name: &str) -> String;
    fn p4_already_opened_fmt(&self, name: &str, action: &str) -> String;
    fn p4_locked_by_fmt(&self, name: &str, user: &str) -> String;
    fn p4_also_opened_question_fmt(&self, name: &str, user: &str) -> String;
    fn p4_not_opened_fmt(&self, name: &str) -> String;
    fn p4_revert_question_fmt(&self, name: &str) -> String;
    fn p4_diff_title_fmt(&self, name: &str) -> String;
    fn p4_change_fmt(&self, change: &str) -> String;
    fn p4_submit_change_question_fmt(&self, change: &str) -> String;
    fn p4_status_out_of_date_fmt(&self, rev: &str) -> String;
    fn p4_status_change_fmt(&self, change: &str) -> String;
    fn p4_status_locked_by_fmt(&self, user: &str) -> String;
    fn p4_status_also_opened_fmt(&self, user: &str, more: &str) -> String;
    fn command_report_no_output(&self) -> &str;
    fn agent_paste_placeholder_fmt(&self, n: usize, what: &str) -> String;
    fn agent_paste_lines_fmt(&self, count: usize) -> String;
    fn agent_paste_chars_fmt(&self, count: usize) -> String;
    fn agent_paste_image_fmt(&self, width: u32, height: u32) -> String;
    fn agent_snippet_selection_fmt(&self, place: &str) -> String;
    fn agent_snippet_terminal_fmt(&self, title: &str, lines: &str) -> String;
    fn agent_project_command_fmt(&self, description: &str) -> String;
    /// The description of a skill kept to the user, marked as such.
    fn agent_user_skill_fmt(&self, description: &str) -> String;
    fn agent_running_command_fmt(&self, name: &str) -> String;
    fn agent_notice_external_failed_fmt(&self, error: &str) -> String;
    fn agent_queued_fmt(&self, count: usize) -> String;
    /// Agent panel status bar: how many terminals the session has open.
    fn agent_terminals_open_fmt(&self, count: usize) -> String;
    fn settings_value_default_fmt(&self, value: &str) -> String;
    /// Settings modal: a CLI agent's context window limit below the least
    /// it takes.
    fn settings_ai_connection_context_limit_min_fmt(&self, value: &str) -> String;
    fn projects_delete_failed_fmt(&self, error: &str) -> String;
    fn command_edit_title_fmt(&self, name: &str) -> String;
    fn command_run_failed_fmt(&self, error: &str) -> String;
    /// A terminal refused to type a line holding control characters: its
    /// shell has no safe way to escape them.
    fn terminal_control_chars_refused_fmt(&self, shell: &str) -> String;
    fn command_needs_context_fmt(&self, placeholder: &str) -> String;
    fn command_needs_editor_fmt(&self, placeholder: &str) -> String;
    fn debug_current_file_fmt(&self, file: &str, debugger: &str) -> String;
    fn debug_unknown_debugger_fmt(&self, name: &str) -> String;
    fn debug_cargo_failed_fmt(&self, error: &str) -> String;
    fn debug_setup_default_name_fmt(&self, name: &str) -> String;
    fn debug_setup_bad_args_fmt(&self, text: &str) -> String;
    fn settings_debugger_default_fmt(&self, args: &str) -> String;
    fn debug_status_stopped_fmt(&self, reason: &str) -> String;
    fn debug_status_exited_fmt(&self, code: &str) -> String;
    fn debug_status_failed_fmt(&self, error: &str) -> String;
    fn command_name_taken_fmt(&self, name: &str) -> String;
    fn agent_notice_goal_checking(&self) -> &str;
    fn agent_notice_handoff_preparing(&self) -> &str;
    fn agent_notice_stopping(&self) -> &str;
    /// Agent panel: an external agent stopped before its first reply was
    /// started anew, so it cannot go on with the cancelled request.
    fn agent_notice_restarted_after_stop(&self) -> &str;
    fn agent_notice_goal_stopped_failed(&self) -> &str;
    fn agent_notice_compacting(&self) -> &str;
    /// Agent panel: the title of the card after a failed run, by kind.
    fn agent_failure_transient(&self) -> &str;
    fn agent_failure_rate_limited(&self) -> &str;
    fn agent_failure_quota(&self) -> &str;
    fn agent_failure_auth(&self) -> &str;
    fn agent_failure_bad_request(&self) -> &str;
    fn agent_failure_context(&self) -> &str;
    fn agent_failure_agent_died(&self) -> &str;
    fn agent_failure_unknown(&self) -> &str;
    fn agent_failure_retry_now(&self) -> &str;
    /// Agent failure card: pick another connection and try again there.
    fn agent_failure_other_connection(&self) -> &str;
    fn agent_failure_keep_trying(&self) -> &str;
    fn agent_failure_restart(&self) -> &str;
    fn agent_failure_compact(&self) -> &str;
    fn agent_failure_stop(&self) -> &str;
    fn agent_failure_auth_hint(&self) -> &str;
    /// Sign-in card of the built-in loop: the endpoint refused the API key.
    fn agent_failure_auth_key_hint(&self) -> &str;
    /// A delegated task stopped by a limit that passes: it waits, it does not
    /// answer. The state strip's label for one.
    fn agent_parked_strip(&self) -> &str;
    /// The card asking what to do with a delegated task parked at a limit.
    fn agent_parked_title(&self) -> &str;
    fn agent_parked_give_up(&self) -> &str;
    /// Leaving a parked delegate's card: it waits out its limit as asked.
    fn agent_parked_keep_waiting(&self) -> &str;
    /// What the delegating agent is told when a parked task is given up.
    fn agent_parked_given_up_fmt(&self, agent: &str) -> String;
    fn agent_notice_agent_restarting(&self) -> &str;
    fn agent_notice_retrying(&self) -> &str;
    /// A failure card left unanswered until its time (`on_limit = "ask_else_wait"`).
    fn agent_notice_unanswered_retry(&self) -> &str;
    fn agent_notice_retry_cancelled(&self) -> &str;
    fn agent_notice_no_model_choices(&self) -> &str;
    fn agent_notice_plan_no_request(&self) -> &str;
    fn agent_notice_nothing_to_open(&self) -> &str;
    fn agent_notice_nothing_to_undo(&self) -> &str;
    fn agent_notice_nothing_to_rollback(&self) -> &str;
    fn agent_notice_rewound(&self) -> &str;
    fn agent_notice_command_running(&self) -> &str;
    fn agent_notice_command_dropped(&self) -> &str;
    fn agent_notice_bang_unavailable(&self) -> &str;
    fn agent_notice_bang_running(&self) -> &str;
    fn agent_notice_bang_dropped(&self) -> &str;
    fn agent_notice_bang_failed(&self) -> &str;
    fn agent_notice_bang_done(&self) -> &str;
    fn agent_notice_bang_stopped(&self) -> &str;
    /// The card a `suggest_command` offer shows, and its rows.
    fn agent_suggest_title(&self) -> &str;
    fn agent_suggest_by_agent(&self) -> &str;
    fn agent_suggest_run(&self) -> &str;
    fn agent_suggest_edit(&self) -> &str;
    fn agent_suggest_copy(&self) -> &str;
    fn agent_suggest_dismiss(&self) -> &str;
    /// The card a `suggest_goal` or `suggest_loop` offer shows, and its rows.
    fn agent_suggest_goal_title(&self) -> &str;
    fn agent_suggest_loop_title(&self) -> &str;
    fn agent_suggest_start_by_agent(&self) -> &str;
    fn agent_suggest_start(&self) -> &str;
    fn agent_suggest_dont_start(&self) -> &str;
    fn agent_suggest_loop_back_to_back(&self) -> &str;
    fn agent_notice_clipboard_failed(&self) -> &str;
    fn agent_notice_goal_reached(&self) -> &str;
    fn agent_notice_goal_impossible(&self) -> &str;
    fn agent_autorun_loop(&self) -> &str;
    fn agent_notice_looping(&self) -> &str;

    // Agent panel — transient notices (with values)
    fn agent_notice_bang_running_cmd_fmt(&self, command: &str) -> String;
    fn agent_suggest_why_fmt(&self, why: &str) -> String;
    fn agent_suggest_cwd_fmt(&self, cwd: &str) -> String;
    fn agent_suggest_loop_every_fmt(&self, interval: &str) -> String;
    fn agent_suggest_replaces_goal_fmt(&self, goal: &str) -> String;
    fn agent_suggest_replaces_loop_fmt(&self, prompt: &str) -> String;
    /// Why the card withholds `[Run]`: plan mode, or one of the user's rules.
    fn agent_suggest_denied_plan(&self) -> &str;
    fn agent_suggest_denied_rule(&self) -> &str;
    fn agent_notice_cannot_continue_fmt(&self, error: &str) -> String;
    fn agent_failure_wait_until_fmt(&self, time: &str) -> String;
    fn agent_failure_resets_fmt(&self, time: &str, left: &str) -> String;
    /// The reset time has gone by while the card stood open.
    fn agent_failure_reset_passed_fmt(&self, time: &str) -> String;
    /// Failure card under `on_limit = "ask_else_wait"`: when it retries unanswered.
    fn agent_failure_auto_retry_fmt(&self, time: &str, left: &str) -> String;
    fn agent_notice_retry_waiting_fmt(&self, time: &str) -> String;
    fn agent_notice_cannot_retry_fmt(&self, error: &str) -> String;
    /// Agent panel state strip: a failed request waiting to be tried again.
    fn agent_state_retry_at_fmt(&self, reason: &str, time: &str, left: &str) -> String;
    fn agent_notice_cannot_start_fmt(&self, error: &str) -> String;
    fn agent_input_placeholder_delegate_fmt(&self, agent: &str, task: &str) -> String;
    fn agent_notice_taken_over_fmt(&self, agent: &str) -> String;
    fn agent_close_confirm_delegates_fmt(&self, count: usize) -> String;
    fn agent_stop_task_confirm_fmt(&self, agent: &str) -> String;
    fn agent_stop_command_confirm_fmt(&self, command: &str) -> String;
    /// Agent panel: closing an agent's terminal session from its strip row.
    fn agent_close_terminal_confirm_fmt(&self, name: &str) -> String;
    fn agent_take_over_confirm_fmt(&self, agent: &str) -> String;
    /// Agent transcript: who sent a message, and from which panel.
    fn agent_peer_from_panel_fmt(&self, agent: &str, panel: &str) -> String;
    fn agent_notice_cannot_check_goal_fmt(&self, error: &str) -> String;
    fn agent_notice_cannot_handoff_fmt(&self, error: &str) -> String;
    fn agent_notice_cannot_write_handoff_fmt(&self, error: &str) -> String;
    fn agent_notice_compaction_failed_fmt(&self, error: &str) -> String;
    fn agent_notice_goal_check_retry_fmt(&self, error: &str, wait: &str) -> String;
    fn agent_notice_goal_check_paused_fmt(&self, error: &str) -> String;
    fn agent_notice_handoff_failed_fmt(&self, error: &str) -> String;
    fn agent_notice_thinking_loop_retry_fmt(&self, count: usize) -> String;
    fn agent_notice_thinking_loop_stopped_fmt(&self, thoughts: &str) -> String;
    /// Agent panel: a reply ran to the output limit with nothing usable,
    /// the model asked again / the run stopped after a second one.
    fn agent_notice_empty_cut_off_retry(&self) -> &str;
    fn agent_notice_empty_cut_off_stopped(&self) -> &str;
    fn agent_notice_malformed_call_retry(&self) -> &str;
    fn agent_notice_reasoning_budget_retry(&self) -> &str;
    fn agent_notice_reasoning_budget_stopped(&self) -> &str;
    fn agent_notice_model_list_unavailable_fmt(&self, error: &str) -> String;
    fn agent_notice_mcp_error_fmt(&self, source: &str, error: &str) -> String;
    fn agent_notice_mcp_connected_fmt(&self, source: &str, count: usize) -> String;
    fn agent_notice_mcp_reconnected_fmt(&self, source: &str, count: usize) -> String;
    fn agent_notice_mcp_tools_on_fmt(&self, source: &str, on: usize, count: usize) -> String;
    fn agent_notice_toolset_changed_fmt(&self, off: &str, on: &str) -> String;
    fn agent_mcp_status_ready_fmt(&self, count: usize) -> String;
    fn agent_mcp_status_failed_fmt(&self, error: &str) -> String;
    fn agent_notice_mcp_status_fmt(&self, source: &str, status: &str) -> String;
    fn agent_notice_mcp_reload_fmt(&self, started: &str, removed: &str, kept: &str) -> String;
    fn agent_notice_mcp_needs_login_fmt(&self, source: &str) -> String;
    fn agent_notice_mcp_login_started_fmt(&self, source: &str, url: &str) -> String;
    fn agent_notice_trusted_fmt(&self, name: &str) -> String;
    fn agent_notice_trust_unknown_fmt(&self, name: &str) -> String;
    fn agent_notice_mcp_needs_approval_fmt(&self, source: &str, launch: &str) -> String;
    fn agent_notice_hook_needs_approval_fmt(&self, name: &str, launch: &str) -> String;
    fn agent_notice_mcp_gone_fmt(&self, source: &str) -> String;
    fn agent_notice_mcp_updated_fmt(&self, source: &str, count: usize) -> String;
    fn agent_notice_mcp_logout_fmt(&self, source: &str) -> String;
    fn agent_notice_mcp_no_login_fmt(&self, source: &str) -> String;
    /// Agent connection picker: its title.
    fn agent_pick_connection(&self) -> &str;
    /// Agent card asking when a connection that restarts the session
    /// takes over a run in flight: its choices.
    fn agent_connection_after_run(&self) -> &str;
    fn agent_connection_stop_run(&self) -> &str;
    /// Agent notice: switching to or from a CLI agent is refused mid-session.
    /// Agent notice: a request waits for the provider's model list, the
    /// model being left to it.
    fn agent_notice_model_pending(&self) -> &str;
    /// Agent notice: the session now runs on connection `name`.
    fn agent_notice_connection_fmt(&self, name: &str) -> String;
    fn agent_notice_connection_next_step_fmt(&self, name: &str) -> String;
    /// Agent notice: the connection the session restarts on once the run
    /// in flight is over.
    fn agent_notice_connection_after_run_fmt(&self, name: &str) -> String;
    /// Agent card asking when a connection takes over a run: its title.
    fn agent_connection_when_title_fmt(&self, name: &str) -> String;
    /// Sign-in card of a CLI agent: the command that signs it in.
    fn agent_failure_auth_cli_fmt(&self, agent: &str, command: &str) -> String;
    /// The card asking before a switch that loses the prompt cache.
    fn agent_cache_loss_fmt(&self, name: &str) -> String;
    fn agent_cache_loss_resend_tokens_fmt(&self, tokens: &str) -> String;
    /// Agent live footer: the request waits for a free slot of its
    /// connection, first in line.
    fn agent_queued(&self) -> &str;
    /// Agent live footer: the request waits for a free slot, `ahead` others
    /// before it.
    fn agent_queued_ahead_fmt(&self, ahead: usize) -> String;
    /// Agent notice: there is no connection `name`.
    fn agent_notice_no_connection_fmt(&self, name: &str) -> String;
    /// Agent toolset checklist: its title.
    fn agent_toolset_title(&self) -> &str;
    /// Agent toolset checklist: the hint under the title.
    fn agent_toolset_prompt(&self) -> &str;
    /// Agent toolset checklist: the group of built-in tools.
    fn agent_toolset_builtin(&self) -> &str;
    /// Agent toolset checklist: the group of skills.
    fn agent_toolset_skills(&self) -> &str;
    /// Agent toolset checklist: an MCP server's group of tools.
    fn agent_toolset_mcp_fmt(&self, server: &str) -> String;
    /// Agent toolset checklist: an item switched off but still in the
    /// model's context, so refused.
    fn agent_toolset_note_refused(&self) -> &str;
    /// Agent toolset checklist: an item out of the context, which cannot be
    /// switched back on in this session.
    fn agent_toolset_note_new_session(&self) -> &str;
    /// Agent toolset checklist: an item out of the context switched back on,
    /// which returns where the prompt cache is lost anyway.
    fn agent_toolset_note_returning(&self) -> &str;
    fn agent_notice_no_agent_fmt(&self, name: &str) -> String;
    fn agent_notice_agent_fmt(&self, name: &str) -> String;
    fn agent_notice_agent_next_step_fmt(&self, name: &str) -> String;
    fn agent_notice_agent_after_run_fmt(&self, name: &str) -> String;
    fn agent_notice_cannot_switch_agent_fmt(&self, error: &str) -> String;
    fn agent_notice_cannot_switch_model_fmt(&self, error: &str) -> String;
    fn agent_notice_cannot_change_reasoning_fmt(&self, error: &str) -> String;
    fn agent_notice_reasoning_fmt(&self, level: &str) -> String;
    fn agent_notice_option_fmt(&self, name: &str, value: &str) -> String;
    fn agent_notice_cannot_set_option_fmt(&self, error: &str) -> String;
    fn agent_notice_model_fmt(&self, id: &str) -> String;
    fn agent_notice_model_next_step_fmt(&self, id: &str) -> String;
    fn agent_notice_reasoning_next_step_fmt(&self, level: &str) -> String;
    fn agent_notice_cannot_open_session_fmt(&self, error: &str) -> String;
    fn agent_notice_cannot_open_block_fmt(&self, error: &str) -> String;
    fn agent_notice_cannot_undo_fmt(&self, error: &str) -> String;
    fn agent_notice_cannot_write_prompt_fmt(&self, error: &str) -> String;
    fn agent_notice_retry_fmt(
        &self,
        attempt: usize,
        max: usize,
        delay_ms: u64,
        error: &str,
    ) -> String;
    fn agent_notice_compacted_fmt(&self, tokens: u64, kept: usize) -> String;
    fn agent_notice_compacted_summary_fmt(&self, tokens: u64) -> String;
    fn agent_notice_fitted_fmt(&self, before: u64, after: u64) -> String;
    fn agent_notice_handoff_written_fmt(&self, path: &str) -> String;
    fn agent_notice_no_command_fmt(&self, name: &str, available: &str) -> String;
    /// `/name` is defined by several kinds: the one it runs and the hidden ones.
    fn agent_notice_slash_shadowed_fmt(&self, name: &str, runs: &str, hidden: &str) -> String;
    /// How to reach a skill whose `/name` another kind takes.
    fn agent_notice_slash_skill_hint_fmt(&self, name: &str) -> String;
    /// A front-matter key nothing reads, in an agent or tool definition.
    fn agent_notice_unknown_key_fmt(&self, file: &str, key: &str) -> String;
    /// A tool text named after no built-in tool.
    fn agent_notice_unknown_tool_text_fmt(&self, file: &str) -> String;
    fn agent_notice_unknown_tool_name_fmt(&self, file: &str, name: &str) -> String;
    /// A tool text with no body, passed over whole.
    fn agent_notice_empty_tool_text_fmt(&self, file: &str) -> String;
    fn agent_notice_loop_stopped_max_fmt(&self, count: usize) -> String;
    fn agent_notice_goal_idle_paused_fmt(&self, count: usize) -> String;
    /// The goal judge found the agent waiting on the user; the goal pauses.
    fn agent_notice_goal_waiting_fmt(&self, reason: &str) -> String;
    /// The panel's session is open in another termide, process `pid`.
    fn agent_notice_session_held_fmt(&self, pid: &str) -> String;
    /// The other termide let the panel's session go, and it is taken up.
    fn agent_notice_session_released(&self) -> &str;
    fn agent_notice_looping_every_fmt(&self, interval: &str) -> String;
    fn agent_unfinished_run_cut_fmt(&self, age: &str) -> String;
    fn agent_unfinished_run_paused_fmt(&self, age: &str) -> String;
    fn agent_unfinished_goal_fmt(&self, goal: &str, turn: usize) -> String;
    fn agent_unfinished_loop_fmt(
        &self,
        interval: &str,
        prompt: &str,
        turn: usize,
        max: usize,
    ) -> String;
    fn agent_unfinished_loop_due_fmt(&self, wait: &str) -> String;
    /// A loop's stop condition, after its status (`stops when: …`).
    fn agent_unfinished_loop_until_fmt(&self, condition: &str) -> String;
    fn agent_notice_loop_met_reason_fmt(&self, reason: &str) -> String;
    fn agent_notice_loop_unreachable_reason_fmt(&self, reason: &str) -> String;
    /// The check of a loop's stop condition failed; the next run goes on.
    fn agent_notice_loop_check_failed_fmt(&self, error: &str) -> String;
    fn agent_notice_goal_reached_reason_fmt(&self, reason: &str) -> String;
    fn agent_notice_goal_impossible_reason_fmt(&self, reason: &str) -> String;
    fn agent_autorun_loop_every_fmt(&self, interval: &str) -> String;
    fn agent_notice_command_denied_fmt(&self, name: &str) -> String;
    fn agent_notice_rolled_back_fmt(&self, count: usize, plural: &str) -> String;
    fn agent_notice_files_restored_fmt(&self, count: usize, plural: &str) -> String;
    fn agent_rewind_confirm_fmt(&self, message: &str, changed: &str) -> String;
    fn agent_notice_undid_fmt(&self, count: usize, plural: &str) -> String;

    /// Agent panel: open the agent picker
    fn agent_change_agent(&self) -> &str;
    /// Agent panel: open the prompt-template picker
    fn agent_prompts(&self) -> &str;
    /// Status message when no prompt templates exist
    fn agent_no_prompts(&self) -> &str;
    /// Agent transcript: the action word after a reasoning block's `@`.
    fn agent_thinking(&self) -> &str;
    /// Agent transcript: hidden lines above a folded tool's tail preview.
    fn agent_more_lines_above(&self, count: usize) -> String;
    /// Agent transcript: hidden lines below a folded message/output preview.
    fn agent_more_lines(&self, count: usize) -> String;
    /// Unit suffix for seconds in a duration (see [`duration`]), e.g. `s`.
    fn time_unit_secs(&self) -> &str;
    /// Unit suffix for minutes in a duration, e.g. `m`.
    fn time_unit_mins(&self) -> &str;
    /// Unit suffix for hours in a duration, e.g. `h`.
    fn time_unit_hours(&self) -> &str;
    /// Unit suffix for days in a duration, e.g. `d`.
    fn time_unit_days(&self) -> &str;
    /// Agent transcript: tokens-per-second unit in a block's meta line.
    fn agent_unit_tok_per_sec(&self) -> &str;
    /// Agent transcript: the action verb after a shell call's `$`.
    fn agent_tool_shell(&self) -> &str;
    /// Agent transcript: the action verb for a `read` tool call.
    fn agent_tool_read(&self) -> &str;
    /// Agent transcript: the action verb for a `write` tool call.
    fn agent_tool_write(&self) -> &str;
    /// Agent transcript: the action verb for an `edit` tool call.
    fn agent_tool_edit(&self) -> &str;
    /// Agent transcript: the note under an edit whose text matched only
    /// once whitespace differences were ignored.
    fn agent_edit_loose_match(&self) -> &str;
    /// Agent transcript: the action verb for a `fetch` tool call.
    fn agent_tool_fetch(&self) -> &str;
    /// Agent transcript: the action verb for a `web_search` tool call.
    fn agent_tool_web_search(&self) -> &str;
    fn agent_tool_recall(&self) -> &str;
    /// Agent transcript: the action words for a `skill` tool call.
    fn agent_tool_skill(&self) -> &str;
    /// Agent transcript: the action words for a `start_session` call that
    /// starts a fresh agent (a subagent), or for a legacy `task` call.
    fn agent_tool_start_session(&self) -> &str;
    /// Agent transcript: the action words for a `checklist` call, before how
    /// far the list stands and its step at hand.
    fn agent_tool_checklist(&self) -> &str;
    /// Agent transcript: the action words for a `jobs` call listing what the
    /// agent set going.
    fn agent_tool_jobs(&self) -> &str;
    /// Agent transcript: the action words for a `jobs` call stopping one of
    /// them, before its id.
    fn agent_tool_jobs_stop(&self) -> &str;
    /// Agent transcript: the action words for a `start_session` call with
    /// `context` `fork` (or a legacy `fork` call), before the first line of
    /// the part of the work it hands over.
    fn agent_tool_start_session_fork(&self) -> &str;
    /// Agent transcript: the action words for a `terminals` call listing the
    /// session's terminals.
    fn agent_tool_terminals(&self) -> &str;
    /// Agent transcript: the action words for a `terminals` call reading one,
    /// before its name.
    fn agent_tool_terminals_read(&self) -> &str;
    /// Agent transcript: the action words for a `terminals` call typing into
    /// one, before its name and what was typed.
    fn agent_tool_terminals_send(&self) -> &str;
    /// Agent transcript: the action words for a `terminals` call looking at
    /// one's screen, before its name.
    fn agent_tool_terminals_screen(&self) -> &str;
    /// Agent transcript: the action words for a `terminals` call sending one
    /// Ctrl+C, before its name.
    fn agent_tool_terminals_interrupt(&self) -> &str;
    /// Agent transcript: the action words for a `terminals` call closing one,
    /// before its name.
    fn agent_tool_terminals_close(&self) -> &str;
    /// Agent transcript: the action words for an MCP server's tool call.
    fn agent_tool_mcp(&self) -> &str;
    /// Agent transcript: the action words for a `question` call.
    fn agent_tool_question(&self) -> &str;
    /// Agent transcript: the action words for a `suggest_command` call.
    fn agent_tool_suggest(&self) -> &str;
    fn agent_tool_suggest_goal(&self) -> &str;
    fn agent_tool_suggest_loop(&self) -> &str;
    /// Agent transcript: the action words for a `send_message` call, before
    /// the panel number.
    fn agent_tool_send_message(&self) -> &str;
    /// Agent transcript: the action words for a `sessions` call.
    fn agent_tool_sessions(&self) -> &str;
    /// Agent transcript: the action words for a `send_message` question,
    /// before the panel number.
    fn agent_tool_send_question(&self) -> &str;
    /// Agent transcript: the action words for a `send_message` reply, before
    /// the panel number.
    fn agent_tool_send_reply(&self) -> &str;
    /// Agent transcript: the action words for a `send_message` note, before
    /// the panel number.
    fn agent_tool_send_info(&self) -> &str;
    /// Agent transcript: the action words for a `debug` call starting a
    /// session, before the command or file.
    fn agent_tool_debug_start(&self) -> &str;
    /// Agent transcript: `debug` setting a breakpoint, before `file:line`.
    fn agent_tool_debug_set_breakpoint(&self) -> &str;
    /// Agent transcript: `debug` removing a breakpoint, before `file:line`.
    fn agent_tool_debug_clear_breakpoint(&self) -> &str;
    /// Agent transcript: `debug` resuming the stopped program.
    fn agent_tool_debug_continue(&self) -> &str;
    /// Agent transcript: `debug` stepping over the current line.
    fn agent_tool_debug_step_over(&self) -> &str;
    /// Agent transcript: `debug` stepping into a call.
    fn agent_tool_debug_step_in(&self) -> &str;
    /// Agent transcript: `debug` stepping out of the current function.
    fn agent_tool_debug_step_out(&self) -> &str;
    /// Agent transcript: `debug` pausing the running program.
    fn agent_tool_debug_pause(&self) -> &str;
    /// Agent transcript: `debug` ending the session.
    fn agent_tool_debug_stop(&self) -> &str;
    /// Agent transcript: `debug` evaluating an expression, before it.
    fn agent_tool_debug_evaluate(&self) -> &str;
    /// Agent transcript: `debug` selecting a stack frame, before its index.
    fn agent_tool_debug_frame(&self) -> &str;
    /// Agent transcript: `debug` reading the session as it stands.
    fn agent_tool_debug_state(&self) -> &str;
    /// Agent transcript: the action words for another agent's answer, before
    /// its name.
    fn agent_peer_reply(&self) -> &str;
    /// Agent transcript: the action words for another agent's question,
    /// before its name.
    fn agent_peer_question(&self) -> &str;
    /// Agent transcript: the action words for another agent's note, before
    /// its name.
    fn agent_peer_info(&self) -> &str;
    /// Agent transcript: the action words for a task another agent gives,
    /// before its name.
    fn agent_peer_task(&self) -> &str;
    /// Agent transcript: the action words for the part of the work a fork
    /// takes over from the session it was copied from, before its name.
    fn agent_peer_fork(&self) -> &str;
    /// Agent notices: what defines a `/name` — a built-in command, a prompt
    /// template, a command script, a skill — as the object of "runs" and
    /// "hides".
    fn agent_slash_kind_builtin(&self) -> &str;
    fn agent_slash_kind_template(&self) -> &str;
    fn agent_slash_kind_script(&self) -> &str;
    fn agent_slash_kind_skill(&self) -> &str;
    /// Settings modal: the Agent tab label.
    fn settings_tab_agent(&self) -> &str;
    /// Settings modal: Agent tab field labels.
    fn settings_agent_provider(&self) -> &str;
    fn settings_agent_base_url(&self) -> &str;
    fn settings_agent_model(&self) -> &str;
    fn settings_agent_api_key_env(&self) -> &str;
    /// Settings modal: the connection's API key kept in the password vault,
    /// its state and the dropdown's actions.
    fn settings_agent_api_key(&self) -> &str;
    fn settings_api_key_stored(&self) -> &str;
    fn settings_api_key_not_stored(&self) -> &str;
    fn settings_api_key_enter(&self) -> &str;
    fn settings_api_key_replace(&self) -> &str;
    fn settings_api_key_remove(&self) -> &str;
    fn settings_api_key_move_env(&self) -> &str;
    /// Settings modal: `api_key_env` holds a key rather than a name.
    fn settings_api_key_env_misuse(&self) -> &str;
    fn settings_agent_context_window(&self) -> &str;
    fn settings_agent_max_tokens(&self) -> &str;
    fn settings_agent_reasoning(&self) -> &str;
    fn settings_agent_autofold(&self) -> &str;
    /// Settings modal: fold mode — reasoning and tool calls fold at once.
    fn settings_agent_fold_immediately(&self) -> &str;
    /// Settings modal: fold mode — they fold once they finish.
    fn settings_agent_fold_on_finish(&self) -> &str;
    /// Settings modal: fold mode — they never fold.
    fn settings_agent_fold_never(&self) -> &str;
    /// Settings modal: the row that adds a connection.
    fn settings_ai_add_connection(&self) -> &str;
    /// Settings modal: the action that deletes the open connection.
    fn settings_ai_delete_connection(&self) -> &str;
    /// Settings modal: the action that leaves a connection's page for the
    /// list.
    fn settings_ai_connection_back(&self) -> &str;
    /// Settings modal: the model choice that leaves the model to the
    /// provider (its first listed; a CLI agent's own default).
    fn settings_ai_model_auto(&self) -> &str;
    /// Settings modal: the reasoning level choice that leaves it to the CLI
    /// agent.
    fn settings_ai_reasoning_auto(&self) -> &str;
    /// Settings modal: what a Claude Code connection runs differently.
    fn settings_ai_connection_hint_claude_code(&self) -> &str;
    /// Settings modal: what a Codex connection runs differently.
    fn settings_ai_connection_hint_codex(&self) -> &str;
    /// Settings modal: what a Gemini CLI connection runs differently.
    fn settings_ai_connection_hint_gemini_cli(&self) -> &str;
    /// Settings modal: the connection's name field.
    fn settings_ai_connection_name(&self) -> &str;
    /// Settings modal: the switch that makes a connection the default, the
    /// one new sessions start on.
    fn settings_ai_connection_default(&self) -> &str;
    /// Settings modal: the connection the agents a connection's sessions
    /// delegate to with `start_session` run on.
    fn settings_ai_connection_subagents(&self) -> &str;
    /// Settings modal: subagents left on the connection itself.
    fn settings_ai_connection_subagents_own(&self) -> &str;
    /// Settings modal: the connection page's `auto` mode reviewer, which
    /// stands in for the AI tab's default one.
    fn settings_ai_connection_reviewer(&self) -> &str;
    /// Settings modal: the context window a CLI agent is limited to.
    fn settings_ai_connection_context_limit(&self) -> &str;
    /// Settings modal: how many requests a connection serves at once.
    fn settings_ai_connection_max_requests(&self) -> &str;
    fn settings_ai_connection_reasoning_budget(&self) -> &str;
    /// Settings modal: the switch that identifies termide to an endpoint that
    /// files usage by the app that sent it.
    fn settings_ai_connection_attribution(&self) -> &str;
    /// Settings modal: a connection left without a name, or with another's.
    fn settings_ai_connection_name_taken(&self) -> &str;
    /// Settings modal: the permission mode new agent sessions start in.
    fn settings_agent_permission_mode(&self) -> &str;
    /// AI settings: the connection whose model reviews calls in `auto` mode
    fn settings_agent_auto_reviewer(&self) -> &str;
    /// AI settings: the `auto` mode reviewer left to the session's model
    fn settings_agent_auto_reviewer_session(&self) -> &str;
    fn settings_agent_auto_reviewer_model(&self) -> &str;
    fn settings_agent_auto_reviewer_model_default(&self) -> &str;
    /// AI settings: where subagents run, `[ai.subagents]`, and the model of it
    fn settings_agent_subagents(&self) -> &str;
    fn settings_agent_subagents_model(&self) -> &str;
    /// AI settings: the `/goal` judge's model, `[ai.goal_judge]`
    fn settings_agent_goal_judge(&self) -> &str;
    fn settings_agent_goal_judge_model(&self) -> &str;
    /// AI settings: the `/handoff` brief's model, `[ai.handoff]`
    fn settings_agent_handoff(&self) -> &str;
    fn settings_agent_handoff_model(&self) -> &str;
    /// AI settings: what a run stopped by a limit or an outage does.
    fn settings_agent_on_limit(&self) -> &str;
    fn settings_agent_on_limit_ask(&self) -> &str;
    fn settings_agent_on_limit_ask_else_wait(&self) -> &str;
    fn settings_agent_on_limit_wait(&self) -> &str;
    fn settings_agent_on_limit_stop(&self) -> &str;
    /// AI settings: how many messages agents pass one another without the
    /// user, `ai.max_agent_messages`.
    fn settings_agent_max_agent_messages(&self) -> &str;
    fn settings_agent_bell_on_attention(&self) -> &str;
    fn settings_agent_max_terminal_sessions(&self) -> &str;
    /// Settings modal: AI tab, web tools field labels.
    fn settings_web_backend(&self) -> &str;
    /// AI menu: the row that shows or hides the agents' web browser window.
    fn menu_ai_show_browser(&self) -> &str;
    fn menu_ai_hide_browser(&self) -> &str;
    fn settings_web_engine(&self) -> &str;
    fn settings_web_display(&self) -> &str;
    fn settings_web_chrome_path(&self) -> &str;
    fn tools_open(&self) -> &str;
    fn tools_open_prompt(&self) -> &str;

    // Options submenu
    fn options_help(&self) -> &str;

    // Git action buttons
    fn git_action_diff(&self) -> &str;
    fn git_action_revert(&self) -> &str;
    fn git_action_close(&self) -> &str;
    fn git_action_init(&self) -> &str;
    fn git_init_success(&self, path: &str) -> String;
    fn git_action_commit(&self) -> &str;
    fn git_action_push(&self) -> &str;
    fn git_action_pull(&self) -> &str;
    fn git_revert_confirm(&self) -> &str;

    // Git commit modal
    fn git_commit_title(&self, count: usize, repo: &str, branch: &str) -> String;

    // Git file properties modal
    fn git_file_properties_title(&self) -> &str;
    fn git_props_path(&self) -> &str;
    fn git_props_status(&self) -> &str;
    fn git_props_size(&self) -> &str;
    fn git_props_diff(&self) -> &str;
    fn git_props_deleted(&self) -> &str;
    fn git_action_edit(&self) -> &str;
    fn git_status_added(&self) -> String;
    fn git_status_deleted(&self) -> String;
    fn git_status_modified(&self) -> String;
    fn git_status_renamed(&self) -> String;
    fn git_status_untracked(&self) -> String;

    // Git operation progress messages
    fn git_push_in_progress(&self) -> String;
    fn git_pull_in_progress(&self) -> String;
    fn git_fetch_in_progress(&self) -> String;

    // Git operation result messages
    fn git_push_success(&self) -> String;
    fn git_push_failed(&self) -> String;
    fn git_pull_success(&self) -> String;
    fn git_pull_failed(&self) -> String;
    fn git_completed(&self) -> String;
    fn git_operation_timed_out(&self) -> &str;

    // Preferences submenu
    fn preferences_themes(&self) -> &str;
    fn preferences_language(&self) -> &str;
    fn preferences_edit(&self) -> &str;
    fn theme_changed(&self, name: &str) -> String;
    fn language_changed(&self, name: &str) -> String;

    // Settings modal — window title
    fn settings_title(&self) -> &str;

    // Settings modal — tabs
    fn settings_tab_general(&self) -> &str;
    fn settings_tab_editor(&self) -> &str;
    fn settings_tab_file_manager(&self) -> &str;
    fn settings_tab_terminal(&self) -> &str;
    fn settings_tab_lsp(&self) -> &str;
    fn settings_tab_debug(&self) -> &str;
    fn settings_header_debuggers(&self) -> &str;
    fn settings_header_debugger(&self) -> &str;
    fn settings_debug_native(&self) -> &str;
    fn settings_debug_console(&self) -> &str;
    fn settings_debug_console_terminal(&self) -> &str;
    fn settings_debug_console_panel(&self) -> &str;
    fn settings_debugger_command(&self) -> &str;
    fn settings_debugger_args(&self) -> &str;
    fn settings_debugger_reset(&self) -> &str;
    fn settings_global_only(&self) -> &str;
    fn settings_tab_plugins(&self) -> &str;
    fn settings_header_plugins(&self) -> &str;
    fn settings_plugin_mode_on(&self) -> &str;
    fn settings_plugin_mode_opt_in(&self) -> &str;
    fn settings_plugin_mode_off(&self) -> &str;
    fn settings_plugin_follow(&self) -> &str;
    fn settings_plugin_on(&self) -> &str;
    fn settings_plugin_off(&self) -> &str;
    fn settings_plugin_blocked(&self) -> &str;
    fn settings_debugger_no_defaults(&self) -> &str;
    fn settings_debugger_bad_args(&self) -> &str;
    fn settings_tab_logging(&self) -> &str;
    fn settings_tab_vfs(&self) -> &str;
    fn settings_tab_keybindings(&self) -> &str;

    // Settings modal — keybindings subsections
    fn settings_kb_global(&self) -> &str;
    fn settings_kb_editor(&self) -> &str;
    fn settings_kb_file_manager(&self) -> &str;
    fn settings_kb_git_status(&self) -> &str;
    fn settings_kb_git_diff(&self) -> &str;
    fn settings_kb_git_log(&self) -> &str;
    fn settings_kb_terminal(&self) -> &str;
    fn settings_kb_database(&self) -> &str;
    fn settings_kb_viewer(&self) -> &str;

    // Settings modal — buttons
    fn settings_btn_reset(&self) -> &str;
    fn settings_btn_cancel(&self) -> &str;
    fn settings_storage_global(&self) -> &str;
    fn settings_storage_project(&self) -> &str;
    fn settings_btn_reset_to_global(&self) -> &str;
    fn settings_btn_close(&self) -> &str;
    fn settings_btn_discard(&self) -> &str;
    fn settings_btn_move_to_global(&self) -> &str;
    fn settings_confirm_reset_global(&self) -> &str;
    fn settings_confirm_reset_project(&self) -> &str;
    fn settings_confirm_leave_project(&self) -> &str;

    // Settings modal — General fields
    fn settings_general_vim_mode(&self) -> &str;
    fn settings_general_theme(&self) -> &str;
    fn settings_general_language(&self) -> &str;
    fn settings_general_icon_mode(&self) -> &str;
    fn settings_general_auto_stack_threshold(&self) -> &str;
    fn settings_general_min_panel_width(&self) -> &str;
    fn settings_general_bell(&self) -> &str;
    fn settings_general_resource_interval(&self) -> &str;

    // Settings modal — Editor fields
    fn settings_editor_tab_size(&self) -> &str;
    fn settings_editor_word_wrap(&self) -> &str;
    fn settings_editor_auto_indent(&self) -> &str;
    fn settings_editor_auto_close_brackets(&self) -> &str;
    fn settings_editor_show_git_diff(&self) -> &str;
    fn settings_editor_show_blame(&self) -> &str;
    fn settings_editor_large_file_threshold(&self) -> &str;

    // Settings modal — File Manager fields
    fn settings_fm_extended_view_width(&self) -> &str;
    fn settings_fm_content_search_max_size(&self) -> &str;
    fn settings_fm_dir_size_in_wide_view(&self) -> &str;
    fn settings_fm_dir_size_budget_ms(&self) -> &str;

    // Settings modal — Terminal fields
    fn settings_terminal_default_shell(&self) -> &str;
    fn settings_terminal_scrollback_lines(&self) -> &str;
    fn settings_terminal_shell_integration(&self) -> &str;

    // Settings modal — LSP fields
    fn settings_lsp_enabled(&self) -> &str;
    fn settings_lsp_auto_completion(&self) -> &str;
    fn settings_lsp_completion_delay(&self) -> &str;
    fn settings_lsp_hover_delay(&self) -> &str;
    fn settings_lsp_add_server(&self) -> &str;
    /// Settings modal: the action that deletes the open LSP server.
    fn settings_lsp_delete_server(&self) -> &str;
    /// Settings modal: the LSP server page's language field, its key.
    fn settings_lsp_server_language(&self) -> &str;
    /// Settings modal: the command that starts the LSP server.
    fn settings_lsp_server_command(&self) -> &str;
    /// Settings modal: the LSP server's arguments, typed comma-separated.
    fn settings_lsp_server_args(&self) -> &str;
    /// Settings modal: the files that mark a project root, comma-separated.
    fn settings_lsp_server_root_markers(&self) -> &str;
    /// Settings modal: an LSP server left without a language, or with another's.
    fn settings_lsp_server_language_taken(&self) -> &str;

    // Settings modal — Logging fields
    fn settings_logging_file_path(&self) -> &str;
    fn settings_logging_min_level(&self) -> &str;

    // Settings modal — VFS fields
    fn settings_vfs_connection_timeout(&self) -> &str;

    // Settings modal — Keybindings hints
    fn settings_kb_hint_bindings(&self) -> &str;
    fn settings_kb_hint_capturing(&self) -> &str;
    fn settings_kb_hint_capturing_replace(&self) -> &str;
    fn settings_kb_key_taken_fmt(&self, key: &str) -> String;
    fn settings_kb_conflict_fmt(&self, key: &str, held: &str) -> String;
    fn usage_counting_fmt(&self, done: usize, total: usize) -> String;

    // Sessions
    fn projects_title(&self) -> &str;
    fn projects_new(&self) -> &str;
    fn projects_delete_title(&self) -> &str;
    fn projects_delete_sessions_question(&self) -> &str;
    fn projects_delete_with_sessions(&self) -> &str;
    fn projects_delete_keep_sessions(&self) -> &str;
    fn projects_delete_fmt(&self, path: &str) -> String;
    fn projects_open_elsewhere_fmt(&self, path: &str, pid: &str) -> String;
    fn projects_open_in_instance_fmt(&self, path: &str, id: &str) -> String;
    fn app_quit_background_fmt(&self, projects: &str) -> String;
    fn project_created(&self) -> &str;
    fn projects_close_title(&self) -> &str;
    fn projects_close_warning(&self) -> &str;
    fn projects_already_current(&self) -> &str;
    fn projects_move(&self) -> &str;
    fn projects_copy(&self) -> &str;
    fn projects_switch(&self) -> &str;
    fn projects_move_title(&self) -> &str;
    fn projects_transfer_busy(&self) -> &str;
    fn projects_transfer_exists_fmt(&self, path: &str) -> String;
    /// Save As onto an existing file: asks whether to replace it.
    fn save_as_replace_fmt(&self, path: &str) -> String;
    /// A batch item bound for a server whose local name is not UTF-8.
    fn op_name_not_utf8_fmt(&self, path: &str) -> String;
    fn projects_move_nested_open_fmt(&self, path: &str) -> String;
    fn project_moved_to_fmt(&self, path: &str) -> String;
    fn projects_relink_title_fmt(&self, name: &str) -> String;
    fn projects_relink_has_state_fmt(&self, path: &str) -> String;
    fn project_relinked_fmt(&self, path: &str) -> String;
    fn ai_delete_location_fmt(&self, count: usize, path: &str) -> String;
    fn ai_sessions_kept_open_fmt(&self, count: usize) -> String;
    fn ai_sessions_relinked_fmt(&self, path: &str) -> String;
    fn project_copied_to_fmt(&self, path: &str) -> String;
    fn projects_move_failed_fmt(&self, path: &str, error: &str) -> String;
    fn projects_copy_failed_fmt(&self, path: &str, error: &str) -> String;
    fn projects_reopen_fmt(&self, count: usize) -> String;

    // Detached sessions
    fn detach_instance(&self) -> &str;
    fn detach_not_detached_instance(&self) -> &str;
    fn detach_failed(&self) -> &str;
    fn settings_general_always_detachable(&self) -> &str;
    fn settings_general_restore_projects(&self) -> &str;
    fn settings_general_report_all_keys(&self) -> &str;
    fn settings_general_unicode_git_graph(&self) -> &str;
    fn help_desc_detach_instance(&self) -> &str;

    // Directory picker
    fn directory_picker_create(&self) -> &str;
    fn directory_picker_move(&self) -> &str;
    fn directory_picker_select(&self) -> &str;
    fn directory_picker_cancel(&self) -> &str;
    fn directory_picker_new_folder(&self) -> &str;
    fn directory_picker_name_empty(&self) -> &str;
    fn directory_picker_name_invalid(&self) -> &str;
    fn directory_picker_not_empty(&self) -> &str;
    fn directory_picker_exists(&self, name: &str) -> String;

    // Directory switcher
    fn directory_switcher_title(&self) -> &str;
    fn directory_switcher_no_paths(&self) -> &str;
    fn directory_switcher_unsupported(&self) -> &str;
    fn directory_switcher_process_running(&self) -> &str;

    // Relative time
    fn time_just_now(&self) -> &str;
    fn time_minutes_ago(&self, count: usize) -> String;
    fn time_hours_ago(&self, count: usize) -> String;
    fn time_days_ago(&self, count: usize) -> String;
    fn time_weeks_ago(&self, count: usize) -> String;
    fn time_months_ago(&self, count: usize) -> String;
    fn time_years_ago(&self, count: usize) -> String;

    // Status bar
    fn status_dir(&self) -> &str;
    fn status_file(&self) -> &str;
    fn status_mod(&self) -> &str;
    fn status_owner(&self) -> &str;
    /// Status-bar label for the entry's size, e.g. "Size:".
    fn status_size(&self) -> &str;
    fn status_selected(&self) -> &str;
    fn status_tab_modal_title(&self) -> &str;
    fn status_plain_text(&self) -> &str;
    // UI elements
    fn ui_yes(&self) -> &str;
    fn ui_no(&self) -> &str;
    fn ui_ok(&self) -> &str;
    fn ui_cancel(&self) -> &str;
    fn ui_continue(&self) -> &str;
    fn ui_close(&self) -> &str;
    fn ui_hint_separator(&self) -> &str;

    // Checkboxes
    fn checkbox_executable(&self) -> &str;
    fn checkbox_create_symlink(&self) -> &str;
    fn checkbox_relative_symlink(&self) -> &str;

    // File size units
    fn size_bytes(&self) -> &str;
    fn size_kilobytes(&self) -> &str;
    fn size_megabytes(&self) -> &str;
    fn size_gigabytes(&self) -> &str;
    // File info modal
    fn file_info_title_file(&self, name: &str) -> String;
    fn file_info_title_directory(&self, name: &str) -> String;
    fn file_info_title_symlink(&self, name: &str) -> String;
    fn file_info_path(&self) -> &str;
    fn file_info_target(&self) -> &str;
    fn file_info_size(&self) -> &str;
    fn file_info_owner(&self) -> &str;
    fn file_info_group(&self) -> &str;
    fn file_info_created(&self) -> &str;
    fn file_info_modified(&self) -> &str;
    fn file_info_calculating(&self) -> &str;
    /// Immediate (non-recursive) child count of a directory, e.g. "42 items".
    fn file_info_items(&self, count: usize) -> String;
    fn file_info_git(&self) -> &str;
    fn file_info_git_uncommitted(&self, count: usize) -> String;
    fn file_info_git_ahead(&self, count: usize) -> String;
    fn file_info_git_behind(&self, count: usize) -> String;
    fn file_info_git_ignored(&self) -> &str;
    fn file_info_follow_symlink(&self) -> &str;
    fn perm_permissions(&self) -> &str;
    fn perm_owner(&self) -> &str;
    fn perm_group(&self) -> &str;
    fn perm_others(&self) -> &str;

    // File types
    fn file_type_directory(&self) -> &str;
    fn file_type_file(&self) -> &str;
    // Progress modal
    fn progress_delete_title(&self) -> &str;
    fn progress_copy_title(&self) -> &str;
    fn progress_move_title(&self) -> &str;

    // Conflict modal
    fn conflict_directory_title(&self) -> &str;
    fn conflict_file_title(&self) -> &str;
    fn conflict_overwrite(&self) -> &str;
    fn conflict_skip(&self) -> &str;
    fn conflict_rename(&self) -> &str;
    fn conflict_overwrite_all(&self) -> &str;
    fn conflict_skip_all(&self) -> &str;
    fn conflict_rename_all(&self) -> &str;
    fn conflict_already_exists(&self, item_type: &str, name: &str) -> String;

    // Operation cancellation
    // Status messages
    fn status_config_saved(&self) -> &str;
    fn status_delete_failed(&self, error: &str) -> String;

    // Operation type labels (for operation cards)
    fn op_type_copy_upload(&self) -> &str;
    fn op_type_copy_download(&self) -> &str;
    fn op_type_move_upload(&self) -> &str;
    fn op_type_move_download(&self) -> &str;
    fn op_type_rename(&self) -> &str;
    fn op_type_command(&self) -> &str;
    fn op_type_scanning(&self) -> &str;
    fn op_found_count(&self, count: usize) -> String;
    fn op_files_progress(&self, current: usize, total: usize) -> String;
    fn op_data_progress(&self, current: &str, total: &str) -> String;
    fn op_speed_rate(&self, speed: &str) -> String;

    // Modal titles
    fn modal_confirm_title(&self) -> &str;
    fn modal_input_title(&self) -> &str;
    fn ui_filter_label(&self) -> &str;
    fn command_palette_no_commands(&self) -> &str;
    fn fm_searching(&self) -> &str;
    fn editor_untitled(&self) -> &str;
    fn modal_error_title(&self) -> &str;
    /// Status shown when a command would change a browsed archive.
    fn fm_archive_read_only(&self) -> &str;
    fn help_desc_pack(&self) -> &str;
    fn op_type_pack(&self) -> &str;
    fn modal_pack_title(&self) -> &str;
    /// Shown when packing is asked for in a remote or archive panel.
    fn fm_pack_local_only(&self) -> &str;
    fn help_desc_unpack(&self) -> &str;
    fn op_type_unpack(&self) -> &str;
    fn op_type_trash(&self) -> &str;
    fn modal_unpack_title(&self) -> &str;
    /// Shown when unpacking is asked for in a remote or archive panel.
    fn fm_unpack_local_only(&self) -> &str;
    /// Shown when a file search is asked for in a remote or archive panel.
    fn fm_search_local_only(&self) -> &str;
    /// Shown when unpacking finds no archive to work on.
    fn fm_unpack_no_archive(&self) -> &str;
    fn help_desc_select_group(&self) -> &str;
    fn help_desc_unselect_group(&self) -> &str;
    fn help_desc_invert_selection(&self) -> &str;
    fn modal_select_group_title(&self) -> &str;
    fn modal_unselect_group_title(&self) -> &str;
    fn fm_select_mask_prompt(&self) -> &str;
    // Reasons an archive operation failed, shown after its name.
    fn op_error_password_required(&self) -> &str;
    fn op_error_wrong_password(&self) -> &str;
    fn op_error_no_space(&self) -> &str;
    fn op_error_permission_denied(&self) -> &str;
    fn op_error_not_found(&self) -> &str;
    fn op_error_already_exists(&self) -> &str;
    fn op_error_archive(&self) -> &str;
    /// Mark of a recent destination among the roots of a path field's tree.
    fn path_field_recent(&self) -> &str;
    /// Mark of a drive or mount point among the roots of a path field's tree.
    fn path_field_mount(&self) -> &str;
    /// Label of the pack modal's archive format row.
    fn pack_format_label(&self) -> &str;
    /// Label of the pack modal's compression level row.
    fn pack_compression_label(&self) -> &str;
    fn pack_level_store(&self) -> &str;
    fn pack_level_fast(&self) -> &str;
    fn pack_level_normal(&self) -> &str;
    fn pack_level_best(&self) -> &str;
    fn modal_archive_password_title(&self) -> &str;
    fn settings_vault_lock_after(&self) -> &str;
    fn vault_password_title(&self) -> &str;
    fn vault_save_checkbox(&self) -> &str;
    fn vault_unlock_title(&self) -> &str;
    fn vault_unlock_prompt(&self) -> &str;
    fn vault_unlock_wrong(&self) -> &str;
    fn vault_create_title(&self) -> &str;
    fn vault_create_prompt(&self) -> &str;
    fn vault_create_repeat(&self) -> &str;
    fn vault_create_mismatch(&self) -> &str;
    fn vault_saved(&self) -> &str;
    fn vault_locked(&self) -> &str;
    fn vault_target_ssh_key(&self) -> &str;
    fn palette_lock_vault(&self) -> &str;
    fn vault_move_bookmark_password(&self) -> &str;
    fn vault_api_key_saved(&self) -> &str;
    fn vault_api_key_removed(&self) -> &str;
    fn status_vfs_resolving_link(&self) -> &str;
    fn status_resolving_destination(&self) -> &str;
    fn status_vfs_loading(&self) -> &str;
    fn status_vfs_connected(&self) -> &str;
    fn status_vfs_cancelled(&self) -> &str;

    // Git panel strings
    fn git_no_repo(&self) -> &str;
    fn git_branch_detached(&self) -> &str;
    fn git_refreshed(&self) -> &str;
    fn git_status_loading(&self) -> &str;
    fn git_staged_header(&self) -> &str;
    fn git_unstaged_header(&self) -> &str;
    fn git_stage_all_btn(&self) -> &str;
    fn git_unstage_all_btn(&self) -> &str;
    fn git_revert_all_btn(&self) -> &str;
    fn git_log_btn(&self) -> &str;
    /// Git log: the row under the last commit read while more are loading
    fn git_log_loading(&self) -> &str;
    fn git_checkout_btn(&self) -> &str;
    fn git_revert_all_confirm(&self) -> &str;
    fn git_no_remote_url(&self) -> &str;
    fn git_diff_staged_marker(&self) -> &str;
    fn git_diff_stale(&self) -> &str;
    fn git_diff_nothing_chosen(&self) -> &str;
    fn git_diff_nothing_to_undo(&self) -> &str;
    /// Agent review: the mark of a file both the user and the agent edited
    fn git_diff_edited_by_both(&self) -> &str;
    fn git_diff_reject_all_confirm(&self) -> &str;
    fn git_pushing(&self) -> &str;
    fn busy_committing(&self) -> &str;
    fn busy_stashing(&self) -> &str;
    fn busy_applying_stash(&self) -> &str;
    fn busy_dropping_stash(&self) -> &str;
    fn busy_renaming_stash(&self) -> &str;
    fn busy_listing_stashes(&self) -> &str;
    fn busy_staging(&self) -> &str;
    fn busy_unstaging(&self) -> &str;
    fn busy_reverting(&self) -> &str;
    fn busy_switching_branch(&self) -> &str;
    fn busy_preparing_debug(&self) -> &str;
    fn busy_discarding(&self) -> &str;
    fn busy_restoring(&self) -> &str;
    fn busy_keeping(&self) -> &str;
    fn busy_rejecting(&self) -> &str;
    fn busy_reading_commit(&self) -> &str;
    fn busy_reading_file(&self) -> &str;
    fn busy_listing_sessions(&self) -> &str;
    fn busy_replacing(&self) -> &str;
    fn busy_stopping_plugins(&self) -> &str;
    fn busy_opening_vault(&self) -> &str;
    fn git_pulling(&self) -> &str;
    fn git_action_files_fmt(&self, action: &str, count: usize) -> String;
    fn git_action_error_fmt(&self, action: &str, error: &str) -> String;
    fn git_switched_to_fmt(&self, branch: &str) -> String;
    fn git_checkout_error_fmt(&self, error: &str) -> String;
    /// A branch checked out nowhere: how far it is from `base`, the branch
    /// checked out in the main copy.
    fn git_branch_not_checked_out_fmt(&self, ahead: usize, behind: usize, base: &str) -> String;
    fn git_init_failed_fmt(&self, error: &str) -> String;
    fn git_log_title_fmt(&self, repo: &str, branch: &str) -> String;
    /// Git log find bar: the commits a finished search found
    fn git_log_search_found_fmt(&self, found: usize) -> String;
    /// Git log find bar: a search under way, how far it got in the history
    fn git_log_search_progress_fmt(&self, found: usize, scanned: usize, total: usize) -> String;
    fn git_diff_title_commit_fmt(
        &self,
        repo: &str,
        branch: &str,
        hash: &str,
        files: &str,
    ) -> String;
    fn git_diff_title_fmt(&self, repo: &str, branch: &str, files: &str) -> String;
    fn git_diff_files_count_fmt(&self, count: usize) -> String;
    fn git_diff_stash_title_fmt(&self, message: &str, files: &str) -> String;
    fn references_title_fmt(&self, count: usize) -> String;
    fn references_symbol_title_fmt(&self, symbol: &str, count: usize) -> String;
    fn git_diff_discard_confirm_fmt(&self, path: &str) -> String;
    fn git_diff_delete_untracked_fmt(&self, path: &str) -> String;
    fn git_diff_restored_fmt(&self, path: &str) -> String;
    fn git_diff_review_title_fmt(&self, repo: &str, files: &str) -> String;
    fn git_diff_reject_both_confirm_fmt(&self, path: &str) -> String;
    fn git_diff_reject_all_skipped_fmt(&self, count: usize) -> String;

    // Git commit info modal
    fn git_commit_info_title(&self, hash: &str) -> String;
    fn git_commit_author(&self) -> &str;
    fn git_commit_date(&self) -> &str;
    fn git_commit_message(&self) -> &str;
    fn git_commit_files(&self) -> &str;
    fn git_commit_files_modified(&self) -> &str;
    fn git_commit_files_added(&self) -> &str;
    fn git_commit_files_deleted(&self) -> &str;
    fn git_commit_lines(&self) -> &str;

    // Outline panel strings
    fn outline_title(&self) -> &str;
    fn outline_no_symbols(&self) -> &str;

    // Diagnostics panel strings
    fn diagnostics_title(&self) -> &str;
    fn diagnostics_no_items(&self) -> &str;
    fn diagnostics_filter_all(&self) -> &str;
    fn diagnostics_filter_errors(&self) -> &str;
    fn diagnostics_filter_ew(&self) -> &str;
    fn diagnostics_title_fmt(&self, errors: usize, warnings: usize) -> String;
    fn diagnostics_filter_fmt(&self, filter: &str, count: usize) -> String;

    // Terminal
    fn terminal_kill_confirm(&self) -> &str;

    // Operations panel
    fn operation_cancel_confirm(&self) -> &str;

    // Content replace
    fn replace_done_title(&self) -> &str;
    fn replace_done_fmt(&self, count: usize, files: usize) -> String;
    fn replace_confirm_fmt(&self, count: usize, files: usize) -> String;
    fn replace_failed_fmt(&self, failed: usize, path: &str, error: &str) -> String;
    fn replace_no_files_selected(&self) -> &str;
    fn replace_already_running(&self) -> &str;
    fn replace_selection_fmt(&self, selected: usize, total: usize, matches: usize) -> String;

    // Image panel
    fn panel_image(&self) -> &str;
    fn image_error_fmt(&self, error: &str) -> String;

    // Resource modals
    fn resource_cpu_top_title(&self) -> &str;
    fn resource_ram_top_title(&self) -> &str;
    fn resource_disk_title(&self) -> &str;
    fn resource_loading(&self) -> &str;
    fn resource_disk_free(&self) -> &str;
    fn resource_disk_used(&self) -> &str;
    fn resource_disk_total(&self) -> &str;
    fn resource_disk_type(&self) -> &str;
    fn resource_count(&self) -> &str;
    fn resource_net_title(&self) -> &str;

    // Calendar
    fn calendar_mon(&self) -> &str;
    fn calendar_tue(&self) -> &str;
    fn calendar_wed(&self) -> &str;
    fn calendar_thu(&self) -> &str;
    fn calendar_fri(&self) -> &str;
    fn calendar_sat(&self) -> &str;
    fn calendar_sun(&self) -> &str;
    fn calendar_january(&self) -> &str;
    fn calendar_february(&self) -> &str;
    fn calendar_march(&self) -> &str;
    fn calendar_april(&self) -> &str;
    fn calendar_may(&self) -> &str;
    fn calendar_june(&self) -> &str;
    fn calendar_july(&self) -> &str;
    fn calendar_august(&self) -> &str;
    fn calendar_september(&self) -> &str;
    fn calendar_october(&self) -> &str;
    fn calendar_november(&self) -> &str;
    fn calendar_december(&self) -> &str;

    // Database viewer panel strings
    fn db_connecting(&self) -> &str;
    fn db_loading(&self) -> &str;
    fn db_no_tables(&self) -> &str;
    fn db_no_table(&self) -> &str;
    fn db_no_database(&self) -> &str;
    fn db_select_table(&self) -> &str;
    fn db_select_database(&self) -> &str;
    fn db_rows_empty(&self) -> &str;
    fn db_total_unknown(&self) -> &str;
    fn db_copied(&self) -> &str;
    fn db_copied_cell(&self) -> &str;
    fn db_copied_row(&self) -> &str;
    fn db_copy_tsv(&self) -> &str;
    fn db_copy_json(&self) -> &str;
    fn db_copy_insert(&self) -> &str;

    // CSV table viewer
    fn csv_loading(&self) -> &str;
    fn csv_sorting(&self) -> &str;
    fn csv_copied_cell(&self) -> &str;
    fn csv_copied_row(&self) -> &str;
    fn csv_menu_copy_row(&self) -> &str;
    fn csv_menu_change_delimiter(&self) -> &str;
    fn csv_menu_toggle_header(&self) -> &str;
    fn db_filter_title(&self) -> &str;
    fn db_filter_apply(&self) -> &str;
    fn db_filter_clear(&self) -> &str;
    fn db_filter_cancel(&self) -> &str;
    fn db_edit_needs_primary_key(&self) -> &str;
    fn db_edit_save(&self) -> &str;
    fn db_edit_null_checkbox(&self) -> &str;
    fn db_edit_null_value(&self) -> &str;
    fn db_edit_saved(&self) -> &str;
    fn db_edit_row_gone(&self) -> &str;
    fn db_edit_failed_fmt(&self, error: &str) -> String;
    fn db_status_connecting_fmt(&self, label: &str) -> String;
    fn db_status_failed_fmt(&self, label: &str, error: &str) -> String;
    fn db_rows_range_fmt(&self, start: u64, end: u64) -> String;
    fn db_total_fmt(&self, total: i64) -> String;
    fn db_sort_fmt(&self, column: &str, arrow: &str) -> String;
    fn db_filter_count_fmt(&self, count: usize) -> String;
    fn db_connection_failed_fmt(&self, error: &str) -> String;
    fn db_auth_failed_fmt(&self, error: &str) -> String;
    fn db_row_title_fmt(&self, table: &str) -> String;

    // VFS remote connections

    // Status bars, the find bar, modals and messages once hard-coded in English
    fn status_view(&self) -> &str;
    fn status_view_text(&self) -> &str;
    fn status_view_rendered(&self) -> &str;
    fn status_view_table(&self) -> &str;
    fn status_edit(&self) -> &str;
    fn status_highlight(&self) -> &str;
    fn status_tab(&self) -> &str;
    fn status_eol(&self) -> &str;
    fn status_encoding(&self) -> &str;
    fn status_pos(&self) -> &str;
    fn status_offset(&self) -> &str;
    fn status_sel(&self) -> &str;
    fn status_line(&self) -> &str;
    fn status_type(&self) -> &str;
    fn status_delimiter(&self) -> &str;
    fn status_header(&self) -> &str;
    fn status_row(&self) -> &str;
    fn status_zoom(&self) -> &str;
    fn status_zoom_fit(&self) -> &str;
    fn find_bar_title_find(&self) -> &str;
    fn find_bar_title_search(&self) -> &str;
    fn find_bar_title_replace(&self) -> &str;
    fn find_bar_label_mask(&self) -> &str;
    fn find_bar_label_find(&self) -> &str;
    fn find_bar_label_replace(&self) -> &str;
    fn find_bar_label_text(&self) -> &str;
    fn find_bar_replace(&self) -> &str;
    fn find_bar_replace_all(&self) -> &str;
    fn find_bar_prev(&self) -> &str;
    fn find_bar_next(&self) -> &str;
    fn find_bar_select_all(&self) -> &str;
    /// Find bar: the toggle that searches changed files' paths too (git log)
    fn find_bar_files(&self) -> &str;
    fn rename_pattern_new_name(&self) -> &str;
    fn rename_pattern_title(&self) -> &str;
    fn editor_goto_line_title(&self) -> &str;
    fn op_cancelled_title(&self) -> &str;
    fn op_delete_copied(&self) -> &str;
    fn op_keep_copied(&self) -> &str;
    fn op_upload_cancelled_title(&self) -> &str;
    fn bookmarks_delete_group_confirm(&self) -> &str;
    fn bookmarks_delete_confirm(&self) -> &str;
    fn bookmarks_error_title(&self) -> &str;
    fn bookmarks_path_empty(&self) -> &str;
    fn editor_save_before_preview(&self) -> &str;
    fn editor_save_before_hex(&self) -> &str;
    fn editor_nothing_to_cut(&self) -> &str;
    /// `reload` and `save_as` are the keys bound to those editor actions.
    fn editor_modified_on_disk_fmt(&self, reload: &str, save_as: &str) -> String;
    fn binary_search_too_large(&self) -> &str;
    fn image_no_graphics_reply(&self) -> &str;
    fn image_loading(&self) -> &str;
    fn op_cancelled(&self) -> &str;
    fn op_file_uploaded(&self) -> &str;
    fn op_partial_deleted(&self) -> &str;
    fn op_directory_deleted(&self) -> &str;
    fn lsp_code_action_no_changes(&self) -> &str;
    fn git_file_staged(&self) -> &str;
    fn git_file_unstaged(&self) -> &str;
    fn git_file_reverted(&self) -> &str;
    fn git_stash_created_msg(&self) -> &str;
    fn git_stash_renamed(&self) -> &str;
    fn layout_cannot_toggle_stacking(&self) -> &str;
    fn layout_cannot_move_panel(&self) -> &str;
    fn fv_no_active_panel(&self) -> &str;
    fn fv_no_fm_for_remote(&self) -> &str;
    fn op_delete_partial_upload_fmt(&self, name: &str) -> String;
    fn op_files_uploaded_fmt(&self, count: usize) -> String;
    fn op_file_opened_fmt(&self, name: &str) -> String;
    fn op_completed_fmt(&self, done: usize, skipped: usize, failed: usize) -> String;
    fn op_upload_failed_fmt(&self, error: &str) -> String;
    fn op_deleted_items_fmt(&self, count: usize) -> String;
    fn op_deleted_items_errors_fmt(&self, count: usize, errors: usize) -> String;
    fn bookmarks_save_failed_fmt(&self, error: &str) -> String;
    fn bookmarks_save_project_failed_fmt(&self, error: &str) -> String;
    fn bookmarks_create_dir_failed_fmt(&self, error: &str) -> String;
    fn create_file_failed_fmt(&self, name: &str, error: &str) -> String;
    fn create_dir_failed_fmt(&self, name: &str, error: &str) -> String;
    fn symlinks_created_fmt(&self, count: usize) -> String;
    fn symlinks_failed_fmt(&self, created: usize, errors: usize) -> String;
    fn lsp_rename_prompt_fmt(&self, name: &str) -> String;
    fn lsp_code_action_applied_fmt(&self, count: usize) -> String;
    fn lsp_code_action_failed_fmt(&self, error: &str) -> String;
    fn lsp_rename_failed_fmt(&self, error: &str) -> String;
    fn editor_replaced_fmt(&self, count: usize) -> String;
    fn editor_cut_fmt(&self, preview: &str, count: usize) -> String;
    fn editor_file_too_large_fmt(&self, size: &str, max: &str) -> String;
    fn git_stash_dropped_fmt(&self, stash: &str) -> String;
    fn git_stash_popped_fmt(&self, stash: &str) -> String;
    fn git_stash_applied_fmt(&self, stash: &str) -> String;
    fn git_stash_failed_fmt(&self, error: &str) -> String;
    fn git_revert_failed_fmt(&self, error: &str) -> String;
    fn git_committed_fmt(&self, hash: &str) -> String;
    fn git_commit_failed_fmt(&self, error: &str) -> String;
    fn status_switched_to_fmt(&self, path: &str) -> String;
    fn terminal_create_failed_fmt(&self, error: &str) -> String;
    fn fv_invalid_remote_url_fmt(&self, error: &str) -> String;
    fn fv_temp_dir_failed_fmt(&self, error: &str) -> String;
    fn fv_download_failed_fmt(&self, error: &str) -> String;
    fn nav_no_such_path_fmt(&self, path: &str) -> String;
    fn plugin_stopped_fmt(&self, name: &str) -> String;
    fn plugin_gave_up_fmt(&self, name: &str, reason: &str) -> String;
    fn plugin_not_running_fmt(&self, name: &str) -> String;
    fn settings_save_failed_fmt(&self, error: &str) -> String;
    fn settings_language_failed_fmt(&self, error: &str) -> String;

    // Background operations in the status bar and the operations panel
    fn op_activity_copying(&self) -> &str;
    fn op_activity_moving(&self) -> &str;
    fn op_activity_deleting(&self) -> &str;
    fn op_activity_trashing(&self) -> &str;
    fn op_activity_downloading(&self) -> &str;
    fn op_activity_uploading(&self) -> &str;
    fn op_activity_packing(&self) -> &str;
    fn op_activity_unpacking(&self) -> &str;
    fn op_activity_renaming(&self) -> &str;
    fn op_worker_panicked(&self) -> &str;
    fn fm_trash_local_only(&self) -> &str;
    fn op_status_activity_fmt(&self, activity: &str, percent: usize) -> String;
    fn op_status_generic_fmt(&self, percent: usize) -> String;
    fn op_status_queued_fmt(&self, count: usize) -> String;
    fn op_status_activity_queued_fmt(&self, activity: &str, percent: usize, count: usize)
        -> String;
    fn op_status_active_queued_fmt(&self, active: usize, percent: usize, count: usize) -> String;
    fn op_status_ops_fmt(&self, count: usize, percent: usize) -> String;
    fn op_move_source_not_deleted_fmt(&self, error: &str) -> String;
    fn op_temp_dir_failed_fmt(&self, error: &str) -> String;
    fn op_failed_fmt(&self, error: &str) -> String;
    fn remote_no_connection(&self) -> &str;
    fn remote_copy_failed_fmt(&self, error: &str) -> String;

    // Error and status messages
    fn status_saved_backup_fmt(&self, name: &str) -> String;
    fn ssh_open_failed_fmt(&self, error: &str) -> String;
    fn git_askpass_failed_fmt(&self, error: &str) -> String;
    fn git_spawn_failed_fmt(&self, error: &str) -> String;
    fn image_cache_failed_fmt(&self, error: &str) -> String;
    fn fetch_unsupported_type_fmt(&self, content_type: &str) -> String;
}

/// Initialize translation system.
///
/// Returns Ok(()) on success, Err if translation loading fails completely
/// (including fallback to English).
pub fn init() -> anyhow::Result<()> {
    init_with_language("auto")
}

/// Initialize translation system with specified language.
///
/// Returns Ok(()) on success, Err if translation loading fails completely
/// (including fallback to English).
pub fn init_with_language(lang: &str) -> anyhow::Result<()> {
    let detected = if lang == "auto" || lang.is_empty() {
        detect_language()
    } else {
        lang.to_string()
    };

    let translation = runtime::RuntimeTranslation::new(&detected).or_else(|e| {
        log::warn!(
            "Failed to load translations for '{}': {}. Falling back to English",
            detected,
            e
        );
        runtime::RuntimeTranslation::new("en")
    })?;

    let leaked: &'static dyn Translation = Box::leak(Box::new(translation));
    if let Ok(mut guard) = TRANSLATION.write() {
        *guard = Some(leaked);
    }
    if let Ok(mut guard) = CURRENT_LANGUAGE.write() {
        *guard = detected;
    }
    LANGUAGE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// Set language at runtime (for live preview and language switching).
///
/// Returns Ok(()) on success, Err if language loading fails.
pub fn set_language(lang: &str) -> anyhow::Result<()> {
    let translation = runtime::RuntimeTranslation::new(lang)?;
    let leaked: &'static dyn Translation = Box::leak(Box::new(translation));

    if let Ok(mut guard) = TRANSLATION.write() {
        *guard = Some(leaked);
    }
    if let Ok(mut guard) = CURRENT_LANGUAGE.write() {
        *guard = lang.to_string();
    }
    LANGUAGE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// Monotonic counter incremented on every language change. Cheap to read (one
/// atomic load); caches of translated strings can store the value they were
/// built at and rebuild when it differs.
pub fn language_generation() -> u64 {
    if let Some(generation) = thread_language::generation() {
        return generation;
    }
    LANGUAGE_GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

/// Localized "N units ago" for an elapsed duration in `seconds`, using the
/// current translation. Buckets scale just-now → minutes → hours → days →
/// weeks → months → years. Shared by session listings and git blame so both
/// stay translated and consistent.
#[must_use]
pub fn relative_age(seconds: u64) -> String {
    let tr = t();
    match seconds {
        0..=59 => tr.time_just_now().to_string(),
        60..=3_599 => tr.time_minutes_ago((seconds / 60) as usize),
        3_600..=86_399 => tr.time_hours_ago((seconds / 3_600) as usize),
        86_400..=604_799 => tr.time_days_ago((seconds / 86_400) as usize),
        604_800..=2_591_999 => tr.time_weeks_ago((seconds / 604_800) as usize),
        2_592_000..=31_535_999 => tr.time_months_ago((seconds / 2_592_000) as usize),
        _ => tr.time_years_ago((seconds / 31_536_000) as usize),
    }
}

/// A duration as every timer in termide shows it: whole seconds (rounded)
/// with localized units, as its two largest parts — `45s` under a minute,
/// `1m13s` under an hour, `2h5m` under a day, `3d4h` beyond — and a zero
/// smaller part left out (`5m`, `2h`).
///
/// Distinct from [`relative_age`], which says how long *ago* something
/// happened: this one counts how long something lasts or has been running.
#[must_use]
pub fn duration(elapsed: std::time::Duration) -> String {
    let tr = t();
    let total = (elapsed.as_millis() + 500) / 1000;
    let (mins, secs) = (total / 60, total % 60);
    let (hours, mins_left) = (mins / 60, mins % 60);
    let (days, hours_left) = (hours / 24, hours % 24);
    let parts = if mins == 0 {
        (secs, tr.time_unit_secs(), 0, "")
    } else if hours == 0 {
        (mins, tr.time_unit_mins(), secs, tr.time_unit_secs())
    } else if days == 0 {
        (hours, tr.time_unit_hours(), mins_left, tr.time_unit_mins())
    } else {
        (days, tr.time_unit_days(), hours_left, tr.time_unit_hours())
    };
    match parts {
        (big, big_unit, 0, _) => format!("{big}{big_unit}"),
        (big, big_unit, small, small_unit) => format!("{big}{big_unit}{small}{small_unit}"),
    }
}

/// Get the current translation.
///
/// The application calls [`init`] / [`init_with_language`] at startup to select
/// the configured language. If `t()` is reached before that (e.g. in unit
/// tests, or an early code path), it lazily falls back to English rather than
/// panicking, so callers never crash on an uninitialized translation system.
pub fn t() -> &'static dyn Translation {
    if let Some(t) = thread_language::translation() {
        return t;
    }
    if let Ok(guard) = TRANSLATION.read() {
        if let Some(t) = *guard {
            return t;
        }
    }
    // Not initialized yet — install the built-in English translation.
    let en: &'static dyn Translation = Box::leak(Box::new(
        runtime::RuntimeTranslation::new("en").expect("built-in English translations must load"),
    ));
    if let Ok(mut guard) = TRANSLATION.write() {
        if let Some(t) = *guard {
            return t; // another thread initialized it in the meantime
        }
        *guard = Some(en);
    }
    en
}

/// Get the current language code.
pub fn current_language() -> String {
    if let Some(code) = thread_language::code() {
        return code;
    }
    CURRENT_LANGUAGE
        .read()
        .map(|guard| guard.clone())
        .unwrap_or_else(|_| "en".to_string())
}

/// Get list of all supported languages with their native names.
/// Returns Vec of (code, native_name) tuples.
pub fn get_language_list() -> Vec<(&'static str, &'static str)> {
    SUPPORTED_LANGUAGES.to_vec()
}

/// Get the native name of a language by its code.
pub fn get_language_name(code: &str) -> Option<&'static str> {
    SUPPORTED_LANGUAGES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, name)| *name)
}

#[cfg(test)]
mod tests {
    use super::{duration, relative_age};
    use std::time::Duration;

    // `relative_age` falls back to the built-in English translation when no
    // language is initialized, so these assert the English bucket wording.
    #[test]
    fn relative_age_buckets() {
        assert_eq!(relative_age(30), "just now");
        assert_eq!(relative_age(300), "5 minutes ago"); // 5 min
        assert_eq!(relative_age(7_200), "2 hours ago");
        assert_eq!(relative_age(2 * 86_400), "2 days ago");
        assert_eq!(relative_age(2 * 604_800), "2 weeks ago");
        assert_eq!(relative_age(3 * 2_592_000), "3 months ago");
        // Years bucket — the case git blame previously handled but session did not.
        assert_eq!(relative_age(3 * 31_536_000), "3 years ago");
        assert_eq!(relative_age(31_536_000), "1 year ago");
    }

    /// The units come from the translation; with none initialized these
    /// assert the English fallback.
    #[test]
    fn durations_show_their_two_largest_parts() {
        let ms = |ms: u64| duration(Duration::from_millis(ms));
        assert_eq!(ms(0), "0s");
        assert_eq!(ms(1_400), "1s");
        assert_eq!(ms(45_000), "45s");
        assert_eq!(ms(60_000), "1m");
        assert_eq!(ms(73_000), "1m13s");
        assert_eq!(ms(3_600_000), "1h");
        assert_eq!(ms((2 * 3600 + 5 * 60 + 30) * 1000), "2h5m");
        assert_eq!(ms((3 * 86_400 + 4 * 3600) * 1000), "3d4h");
        assert_eq!(ms(2 * 86_400_000 + 59_000), "2d");
    }
}
