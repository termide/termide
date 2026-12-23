//! Global hotkey handling for the application.
//!
//! Uses HotkeyTable to match key events against configured global actions.

use anyhow::Result;
use crossterm::event::KeyEvent;

use super::parked_projects::ProjectStep;
use super::App;
use crate::state::{ActiveModal, PendingAction};
use crate::PanelExt;
use termide_config::GlobalKeybindings;
use termide_core::{CommandResult, HotkeyTable, PanelCommand};
use termide_i18n as i18n;

/// Build a HotkeyTable from GlobalKeybindings config.
pub(super) fn build_global_hotkey_table(kb: &GlobalKeybindings) -> HotkeyTable {
    let mut t = HotkeyTable::new();

    // Menu & UI
    t.insert("menu", &kb.toggle_menu);

    // Panel creation
    t.insert("new_file_manager", &kb.new_file_manager);
    t.insert("new_terminal", &kb.new_terminal);
    t.insert("new_editor", &kb.new_editor);
    t.insert("new_journal", &kb.new_journal);
    t.insert("open_help", &kb.open_help);
    t.insert("open_preferences", &kb.open_preferences);
    t.insert("open_projects", &kb.open_projects);
    t.insert("new_project", &kb.new_project);
    t.insert("open_git_status", &kb.open_git_status);
    t.insert("open_outline", &kb.open_outline);
    t.insert("open_agent", &kb.open_agent);
    t.insert("open_diagnostics", &kb.open_diagnostics);
    t.insert("open_git_log", &kb.open_git_log);
    t.insert("open_bookmark_add", &kb.open_bookmark_add);
    t.insert("open_command_palette", &kb.open_command_palette);
    t.insert("open_path", &kb.open_path);

    // Navigation
    t.insert("prev_group", &kb.prev_group);
    t.insert("next_group", &kb.next_group);
    t.insert("prev_panel", &kb.prev_panel);
    t.insert("next_panel", &kb.next_panel);
    t.insert("goto_panel_1", &kb.goto_panel_1);
    t.insert("goto_panel_2", &kb.goto_panel_2);
    t.insert("goto_panel_3", &kb.goto_panel_3);
    t.insert("goto_panel_4", &kb.goto_panel_4);
    t.insert("goto_panel_5", &kb.goto_panel_5);
    t.insert("goto_panel_6", &kb.goto_panel_6);
    t.insert("goto_panel_7", &kb.goto_panel_7);
    t.insert("goto_panel_8", &kb.goto_panel_8);
    t.insert("goto_panel_9", &kb.goto_panel_9);
    t.insert("prev_project", &kb.prev_project);
    t.insert("next_project", &kb.next_project);
    t.insert("goto_project_1", &kb.goto_project_1);
    t.insert("goto_project_2", &kb.goto_project_2);
    t.insert("goto_project_3", &kb.goto_project_3);
    t.insert("goto_project_4", &kb.goto_project_4);
    t.insert("goto_project_5", &kb.goto_project_5);
    t.insert("goto_project_6", &kb.goto_project_6);
    t.insert("goto_project_7", &kb.goto_project_7);
    t.insert("goto_project_8", &kb.goto_project_8);
    t.insert("goto_project_9", &kb.goto_project_9);

    // Panel management
    t.insert("close_panel", &kb.close_panel);
    t.insert("toggle_stack", &kb.toggle_stack);
    t.insert("swap_left", &kb.swap_left);
    t.insert("swap_right", &kb.swap_right);
    t.insert("move_first", &kb.move_first);
    t.insert("move_last", &kb.move_last);
    t.insert("resize_smaller", &kb.resize_smaller);
    t.insert("resize_larger", &kb.resize_larger);
    t.insert("toggle_fullscreen_panel", &kb.toggle_fullscreen_panel);
    t.insert("panel_grow_vertical", &kb.panel_grow_vertical);
    t.insert("panel_shrink_vertical", &kb.panel_shrink_vertical);
    t.insert("panel_action_menu", &kb.panel_action_menu);

    // Application
    t.insert("quit", &kb.quit);
    t.insert("detach_instance", &kb.detach_instance);

    // Clipboard (routed to the focused panel)
    t.insert("copy", &kb.copy);
    t.insert("cut", &kb.cut);
    t.insert("paste", &kb.paste);

    t
}

/// Whether the key `key_str` names may ask to approve a project's command:
/// one held with Ctrl or Alt, or an F-key, never a key text is typed with,
/// and none of `bound`, the keys termide's own actions take.
fn unapproved_may_take(key_str: &str, bound: &[termide_config::ParsedKeyBinding]) -> bool {
    use crossterm::event::{KeyCode, KeyModifiers};
    termide_config::parse_keybinding(key_str).is_ok_and(|binding| {
        (binding
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            || matches!(binding.key, KeyCode::F(_)))
            && !bound.contains(&binding)
    })
}

impl App {
    /// Build the hotkey table when the cache holds none.
    pub(super) fn ensure_hotkey_table(&mut self) {
        if self.state.cache.hotkey_table.is_some() {
            return;
        }
        let mut table = build_global_hotkey_table(&self.state.config.general.keybindings);
        if let Some(registry) = self.commands_registry() {
            let bound: Vec<_> = termide_config::enumerate_bindings(&self.state.config)
                .into_iter()
                .map(|(_, parsed, _)| parsed)
                .collect();
            for (command, key_str) in registry.commands_with_hotkeys() {
                // A project's command not yet approved takes only a key no
                // text is typed with — one with Ctrl or Alt, or an F-key —
                // and no key termide binds, and pressing it asks first, as
                // the menu does: a repository could bind any key, a letter
                // typed in the editor or the editor's save included, and
                // every press would ask.
                if command.is_project
                    && !unapproved_may_take(key_str, &bound)
                    && !self.project_command_approved(command)
                {
                    continue;
                }
                let command_key = termide_config::commands::encode_command_menu_key(
                    termide_config::commands::CommandMenuKeyKind::Command,
                    &command.name,
                    command.is_project,
                );
                table.insert_raw(format!("run_command:{command_key}"), key_str);
            }
        }
        for (action, key) in self.plugin_command_keys() {
            table.insert_raw(action, &key);
        }
        self.state.cache.hotkey_table = Some(table);
    }

    /// The move `key` asks of a selected open project in a menu: the keys
    /// that move a panel between groups move it the same way.
    pub(super) fn project_step_of(&mut self, key: &KeyEvent) -> Option<ProjectStep> {
        self.ensure_hotkey_table();
        let table = self.state.cache.hotkey_table.as_ref()?;
        [
            ("swap_left", ProjectStep::Back),
            ("swap_right", ProjectStep::Forward),
            ("move_first", ProjectStep::First),
            ("move_last", ProjectStep::Last),
        ]
        .into_iter()
        .find(|(action, _)| table.matches(action, key))
        .map(|(_, step)| step)
    }

    /// Handle app-level actions using HotkeyTable matching.
    ///
    /// Returns `true` if the action was handled, `false` to pass to panel.
    pub(super) fn handle_global_hotkey(&mut self, key: &KeyEvent) -> Result<bool> {
        self.ensure_hotkey_table();
        let table = self
            .state
            .cache
            .hotkey_table
            .as_ref()
            .expect("ensure_hotkey_table fills it");

        // Menu
        if table.matches("menu", key) {
            if self.state.is_menu_open() {
                self.state.close_menu();
            } else {
                self.state.open_menu(Some(termide_ui_render::first_menu()));
                self.execute_menu_action()?;
            }
            return Ok(true);
        }

        // Panel creation
        if table.matches("new_file_manager", key) {
            self.handle_new_file_manager()?;
            return Ok(true);
        }
        if table.matches("new_terminal", key) {
            self.handle_new_terminal()?;
            return Ok(true);
        }
        if table.matches("new_editor", key) {
            self.handle_new_editor()?;
            return Ok(true);
        }
        if table.matches("new_journal", key) {
            self.handle_new_journal()?;
            return Ok(true);
        }
        if table.matches("open_help", key) {
            self.handle_new_help()?;
            return Ok(true);
        }
        if table.matches("open_preferences", key) {
            self.open_settings_modal();
            return Ok(true);
        }
        if table.matches("open_projects", key) {
            self.handle_open_projects_modal()?;
            return Ok(true);
        }
        if table.matches("new_project", key) {
            self.handle_new_project()?;
            return Ok(true);
        }
        if table.matches("open_git_status", key) {
            self.handle_open_git_status()?;
            return Ok(true);
        }
        if table.matches("open_outline", key) {
            self.handle_open_outline()?;
            return Ok(true);
        }
        if table.matches("open_agent", key) {
            self.handle_open_agent()?;
            return Ok(true);
        }
        if table.matches("open_diagnostics", key) {
            self.handle_open_diagnostics()?;
            return Ok(true);
        }
        if table.matches("open_git_log", key) {
            self.handle_open_git_log()?;
            return Ok(true);
        }
        if table.matches("open_bookmark_add", key) {
            self.handle_add_bookmark(false)?;
            return Ok(true);
        }
        if table.matches("open_command_palette", key) {
            // A full-screen program has its own use for it: vim's completion,
            // fzf's and emacs's previous line. At a shell prompt the palette
            // wins; Up recalls the history there.
            if self.full_screen_terminal_is_focused() {
                return Ok(false);
            }
            self.handle_open_command_palette()?;
            return Ok(true);
        }
        if table.matches("open_path", key) {
            return Ok(self.handle_open_path_hotkey());
        }

        // Navigation
        if table.matches("prev_group", key) {
            self.navigate_to_prev_group();
            return Ok(true);
        }
        if table.matches("next_group", key) {
            self.navigate_to_next_group();
            return Ok(true);
        }
        if table.matches("prev_panel", key) {
            self.navigate_to_prev_panel_in_group();
            return Ok(true);
        }
        if table.matches("next_panel", key) {
            self.navigate_to_next_panel_in_group();
            return Ok(true);
        }
        for n in 1..=9usize {
            let action = format!("goto_panel_{}", n);
            if table.matches(&action, key) {
                self.navigate_to_group(n);
                return Ok(true);
            }
        }
        if table.matches("prev_project", key) {
            self.cycle_open_projects(false)?;
            return Ok(true);
        }
        if table.matches("next_project", key) {
            self.cycle_open_projects(true)?;
            return Ok(true);
        }
        for n in 1..=9usize {
            let action = format!("goto_project_{}", n);
            if table.matches(&action, key) {
                self.switch_to_open_project(n - 1)?;
                return Ok(true);
            }
        }

        // Panel management
        if table.matches("close_panel", key) {
            self.handle_close_panel_request()?;
            return Ok(true);
        }
        if table.matches("panel_action_menu", key) {
            self.open_panel_action_menu_for_active()?;
            return Ok(true);
        }
        if table.matches("toggle_stack", key) {
            self.toggle_panel_stacking();
            return Ok(true);
        }
        if table.matches("swap_left", key) {
            self.handle_swap_panel_left()?;
            return Ok(true);
        }
        if table.matches("swap_right", key) {
            self.handle_swap_panel_right()?;
            return Ok(true);
        }
        if table.matches("move_first", key) {
            self.move_panel_to_first();
            return Ok(true);
        }
        if table.matches("move_last", key) {
            self.move_panel_to_last();
            return Ok(true);
        }
        if table.matches("resize_smaller", key) {
            self.handle_resize_panel(-1)?;
            return Ok(true);
        }
        if table.matches("resize_larger", key) {
            self.handle_resize_panel(1)?;
            return Ok(true);
        }
        if table.matches("toggle_fullscreen_panel", key) {
            self.toggle_active_group_fullscreen();
            return Ok(true);
        }
        if table.matches("panel_grow_vertical", key) {
            self.handle_panel_resize_vertical(true);
            return Ok(true);
        }
        if table.matches("panel_shrink_vertical", key) {
            self.handle_panel_resize_vertical(false);
            return Ok(true);
        }

        // Application
        if table.matches("quit", key) {
            self.handle_quit_request()?;
            return Ok(true);
        }
        if table.matches("detach_instance", key) {
            // Outside a detached instance there is nothing to detach, and a
            // terminal's shell has a use for the key: readline's kill-word.
            if !self.detach_available() && self.terminal_is_focused() {
                return Ok(false);
            }
            self.handle_detach_instance();
            return Ok(true);
        }

        // Clipboard — routed to the focused panel, which decides what to
        // copy/cut/paste. `Handled(false)` (or no clipboard support) lets the
        // key fall through to normal panel handling — e.g. a terminal with no
        // selection sends `Ctrl+C` to the shell as SIGINT.
        if table.matches("copy", key) {
            return Ok(self.route_clipboard(PanelCommand::Copy));
        }
        if table.matches("cut", key) {
            return Ok(self.route_clipboard(PanelCommand::Cut));
        }
        if table.matches("paste", key) {
            return Ok(self.route_clipboard(PanelCommand::Paste));
        }

        // Command hotkeys (already in cached table as run_command:* entries)
        let matched = table.find_match("run_command:", key);
        if let Some(key) = matched
            .as_deref()
            .and_then(|action| action.strip_prefix("run_command:"))
        {
            self.run_command_by_menu_key(key)?;
            return Ok(true);
        }
        let prefix = super::plugins::PLUGIN_COMMAND_PREFIX;
        if let Some(action) = table.find_match(prefix, key) {
            self.run_plugin_command(&action[prefix.len()..]);
            return Ok(true);
        }

        Ok(false)
    }

    /// Open the path prompt, unless the key belongs to the focused panel: the
    /// file manager has its own "go to path" on it, and a terminal passes it
    /// on to the program running there. `false` lets the key fall through.
    fn handle_open_path_hotkey(&mut self) -> bool {
        if let Some(panel) = self.layout_manager.active_panel_mut() {
            if panel.as_file_manager_mut().is_some() || panel.as_terminal_mut().is_some() {
                return false;
            }
        }
        self.open_path_prompt();
        true
    }

    /// Whether the focused panel is a terminal with a full-screen program.
    fn full_screen_terminal_is_focused(&mut self) -> bool {
        self.layout_manager
            .active_panel_mut()
            .and_then(|panel| panel.as_terminal_mut())
            .is_some_and(|terminal| terminal.runs_full_screen_program())
    }

    /// Whether the focused panel is a terminal.
    fn terminal_is_focused(&mut self) -> bool {
        self.layout_manager
            .active_panel_mut()
            .is_some_and(|panel| panel.as_terminal_mut().is_some())
    }

    /// Route a clipboard command (`Copy`/`Cut`/`Paste`) to the focused panel.
    /// Returns `true` when the panel consumed it (so the originating key is
    /// swallowed), `false` to let the key fall through to normal handling.
    fn route_clipboard(&mut self, cmd: PanelCommand) -> bool {
        let handled = self
            .layout_manager
            .active_panel_mut()
            .map(|panel| matches!(panel.handle_command(cmd), CommandResult::Handled(true)))
            .unwrap_or(false);
        if handled {
            self.state.needs_redraw = true;
        }
        handled
    }

    /// Handle app action by name (used by command palette).
    pub(super) fn handle_app_action_by_name(&mut self, action: &str) -> Result<bool> {
        match action {
            "menu" => {
                if self.state.is_menu_open() {
                    self.state.close_menu();
                } else {
                    self.state.open_menu(Some(termide_ui_render::first_menu()));
                    self.execute_menu_action()?;
                }
            }
            "new_file_manager" => self.handle_new_file_manager()?,
            "new_terminal" => self.handle_new_terminal()?,
            "new_editor" => self.handle_new_editor()?,
            "new_journal" => self.handle_new_journal()?,
            "open_help" => self.handle_new_help()?,
            // As its key and the menu do: the settings window.
            "open_preferences" => self.open_settings_modal(),
            "open_projects" => self.handle_open_projects_modal()?,
            "new_project" => self.handle_new_project()?,
            "open_git_status" => self.handle_open_git_status()?,
            "open_outline" => self.handle_open_outline()?,
            "open_agent" => self.handle_open_agent()?,
            "open_diagnostics" => self.handle_open_diagnostics()?,
            "open_git_log" => self.handle_open_git_log()?,
            "open_bookmark_add" => self.handle_add_bookmark(false)?,
            "open_command_palette" => self.handle_open_command_palette()?,
            "open_path" => self.open_path_prompt(),
            // Editor keys, offered by the palette from any panel.
            "start_debug" => {
                let file = self
                    .layout_manager
                    .active_panel()
                    .and_then(|p| p.as_editor())
                    .and_then(|e| e.file_path().map(|p| p.to_path_buf()));
                self.start_debug(file)?;
            }
            "configure_debug" => {
                let file = self
                    .layout_manager
                    .active_panel()
                    .and_then(|p| p.as_editor())
                    .and_then(|e| e.file_path().map(|p| p.to_path_buf()));
                self.open_debug_setup(file.as_deref());
            }
            "clear_breakpoints" => self.clear_breakpoints(),
            "restart_language_server" => {
                let file = self
                    .layout_manager
                    .active_panel()
                    .and_then(|p| p.as_editor())
                    .and_then(|e| e.file_path().map(|p| p.to_path_buf()));
                self.restart_language_server(file);
            }
            // Not a global binding (the panels own the key), but the palette
            // offers it for the focused panel.
            "switch_directory" => self.handle_open_directory_switcher()?,
            "close_panel" => self.handle_close_panel_request()?,
            "toggle_stack" => self.toggle_panel_stacking(),
            "swap_left" => self.handle_swap_panel_left()?,
            "swap_right" => self.handle_swap_panel_right()?,
            "move_first" => self.move_panel_to_first(),
            "move_last" => self.move_panel_to_last(),
            "resize_smaller" => self.handle_resize_panel(-1)?,
            "resize_larger" => self.handle_resize_panel(1)?,
            "toggle_fullscreen_panel" => self.toggle_active_group_fullscreen(),
            "panel_grow_vertical" => self.handle_panel_resize_vertical(true),
            "panel_shrink_vertical" => self.handle_panel_resize_vertical(false),
            "quit" => self.handle_quit_request()?,
            "detach_instance" => self.handle_detach_instance(),
            "lock_vault" => self.vault_lock_now(),
            "plugins_status" => self.show_plugins_status(),
            "plugins_reload" => self.reload_plugins(),
            other => {
                if let Some(key) = other.strip_prefix("run_command:") {
                    self.run_command_by_menu_key(key)?;
                } else if let Some(action) =
                    other.strip_prefix(super::plugins::PLUGIN_COMMAND_PREFIX)
                {
                    self.run_plugin_command(action);
                } else if let Some(name) = other.strip_prefix(super::plugins::PLUGIN_RESTART_PREFIX)
                {
                    self.restart_plugin(name);
                } else {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Handle quit request with confirmation if needed
    pub(super) fn handle_quit_request(&mut self) -> Result<()> {
        // Always save the layout before quit
        self.auto_save_layout();

        if let Some(message) = self.quit_confirmation() {
            let t = i18n::t();
            let modal =
                termide_modal::ConfirmModal::new(t.app_quit_title(), message).defaulting_to_no();
            self.state.set_pending_action(
                PendingAction::QuitApplication,
                ActiveModal::Confirm(Box::new(modal)),
            );
        } else {
            self.state.quit();
        }
        Ok(())
    }

    /// Check if the layout should be saved and save if needed
    fn check_and_save_layout(&mut self) {
        if self.state.should_save_layout() {
            self.auto_save_layout();
            self.state.update_last_layout_save();
        }
    }

    /// Handle the result of a layout-manager operation: on success save the
    /// layout, on failure surface the error in a modal prefixed with the
    /// supplied label.
    pub(in crate::app) fn handle_layout_op(&mut self, label: &str, result: Result<()>) {
        match result {
            Ok(()) => self.auto_save_layout(),
            Err(e) => self.show_error_modal(format!("{}: {}", label, e)),
        }
    }

    /// Close completion popup on active editor (if any) before focus change
    fn close_completion_popup_before_focus_change(&mut self) {
        if let Some(panel) = self.layout_manager.active_panel_mut() {
            if let Some(editor) = panel.as_editor_mut() {
                editor.cancel_completion();
            }
        }
    }

    /// Run a navigation op that changes focus, flanked by the standard
    /// pre/post bookkeeping (close completion popup, notify outline, save
    /// layout).
    fn with_navigation(&mut self, op: impl FnOnce(&mut termide_layout::LayoutManager)) {
        self.close_completion_popup_before_focus_change();
        op(&mut self.layout_manager);
        self.notify_outline_file_opened();
        self.check_and_save_layout();
    }

    /// Navigate to previous group with layout save
    fn navigate_to_prev_group(&mut self) {
        self.with_navigation(|lm| lm.prev_group());
    }

    /// Navigate to next group with layout save
    fn navigate_to_next_group(&mut self) {
        self.with_navigation(|lm| lm.next_group());
    }

    /// Navigate to previous panel in group with layout save
    fn navigate_to_prev_panel_in_group(&mut self) {
        self.with_navigation(|lm| lm.prev_panel_in_group());
    }

    /// Navigate to next panel in group with layout save
    fn navigate_to_next_panel_in_group(&mut self) {
        self.with_navigation(|lm| lm.next_panel_in_group());
    }

    /// Navigate to specific group by number (1-indexed)
    fn navigate_to_group(&mut self, group_num: usize) {
        // Convert from 1-indexed (user-facing) to 0-indexed (internal)
        let index = group_num.saturating_sub(1);
        self.with_navigation(|lm| lm.set_focus(index));
    }

    /// Toggle panel stacking mode
    fn toggle_panel_stacking(&mut self) {
        let terminal_width = self.state.terminal.width;
        let result = self.layout_manager.toggle_panel_stacking(terminal_width);
        self.handle_layout_op(termide_i18n::t().layout_cannot_toggle_stacking(), result);
    }

    /// Move panel to first group
    fn move_panel_to_first(&mut self) {
        let terminal_width = self.state.terminal.width;
        let result = self
            .layout_manager
            .move_panel_to_first_group(terminal_width);
        self.handle_layout_op(termide_i18n::t().layout_cannot_move_panel(), result);
    }

    /// Move panel to last group
    fn move_panel_to_last(&mut self) {
        let terminal_width = self.state.terminal.width;
        let result = self.layout_manager.move_panel_to_last_group(terminal_width);
        self.handle_layout_op(termide_i18n::t().layout_cannot_move_panel(), result);
    }

    /// Toggle the fullscreen-current-panel preset for the active group.
    /// Off → preset (one panel takes the full height, the rest collapse
    /// to a single header line, mirroring the legacy accordion view);
    /// On → restore the heights from before the toggle.
    fn toggle_active_group_fullscreen(&mut self) {
        let area_height = self.panels_area_height();
        if let Some(group_idx) = self.layout_manager.active_group_index() {
            if let Some(group) = self.layout_manager.panel_groups.get_mut(group_idx) {
                group.toggle_fullscreen(area_height);
            }
        }
    }

    /// Grow (`grow=true`) or shrink (`grow=false`) the focused panel in
    /// the active group by [`PANEL_VERTICAL_RESIZE_STEP`] lines.
    fn handle_panel_resize_vertical(&mut self, grow: bool) {
        let area_height = self.panels_area_height();
        if let Some(group_idx) = self.layout_manager.active_group_index() {
            if let Some(group) = self.layout_manager.panel_groups.get_mut(group_idx) {
                if grow {
                    group.grow_focused(PANEL_VERTICAL_RESIZE_STEP, area_height);
                } else {
                    group.shrink_focused(PANEL_VERTICAL_RESIZE_STEP, area_height);
                }
            }
        }
    }

    /// Available vertical space for panels (terminal height minus the menu
    /// row and status bar row, see `render_main_area` in `src/ui.rs`).
    fn panels_area_height(&self) -> u16 {
        self.state.terminal.height.saturating_sub(2)
    }
}

/// Number of lines added/removed per `panel_grow_vertical` /
/// `panel_shrink_vertical` press. Mirrors horizontal resize which
/// also moves by a single unit per chord.
const PANEL_VERTICAL_RESIZE_STEP: u16 = 1;

#[cfg(test)]
mod unapproved_may_take_tests {
    use super::unapproved_may_take;

    fn asks_without_typing(key: &str) -> bool {
        unapproved_may_take(key, &[])
    }

    #[test]
    fn only_a_key_no_text_is_typed_with_asks() {
        assert!(asks_without_typing("Ctrl+Alt+B"));
        assert!(asks_without_typing("Alt+B"));
        assert!(asks_without_typing("Ctrl+B"));
        assert!(asks_without_typing("F7"));
        assert!(!asks_without_typing("b"));
        assert!(!asks_without_typing("Shift+B"));
        assert!(!asks_without_typing("Enter"));
        assert!(!asks_without_typing("not a key"));
    }

    #[test]
    fn a_key_termide_binds_is_not_taken() {
        let mut config = termide_config::Config::default();
        config.normalize();
        let bound: Vec<_> = termide_config::enumerate_bindings(&config)
            .into_iter()
            .map(|(_, parsed, _)| parsed)
            .collect();
        assert!(!unapproved_may_take("Ctrl+S", &bound));
        assert!(!unapproved_may_take("F3", &bound));
        assert!(unapproved_may_take("Ctrl+Alt+F12", &bound));
    }
}
