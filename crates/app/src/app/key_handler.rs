//! Main keyboard event handling for the application.
//!
//! Dispatches key events to modals, menus, global hotkeys, or active panels.

// Note: PanelExt is still used for panel-specific resource extraction
// (take_config_update, dir_size_receiver) which don't fit the command pattern.

use anyhow::Result;

use super::App;
use crate::state::{ActiveModal, PendingAction};
use crate::PanelExt;
use termide_i18n as i18n;

impl App {
    /// Whether an app-level dropdown/submenu list is open (the cases the key
    /// dispatch below routes to). Used so the mouse wheel scrolls the open list
    /// instead of the panel underneath. The menu bar alone (no submenu) is not
    /// a scrollable list, so it is excluded.
    pub(in crate::app) fn any_menu_dropdown_open(&self) -> bool {
        let ui = &self.state.ui;
        ui.projects_submenu.open
            || ui.tools_submenu.open
            || ui.commands_submenu.open
            || ui.ai_submenu.open
            || ui.stash_submenu.open
            || ui.bookmarks_submenu.open
            || ui.panel_action_menu.open
            || ui.operation_action_menu.open
            || ui.project_action_menu.open
            || ui.options_submenu.open
    }

    /// Handle keyboard event
    pub(super) fn handle_key_event(&mut self, key: crossterm::event::KeyEvent) -> Result<()> {
        // Raw key — no translation here.
        // HotkeyTable.matches() handles Cyrillic normalization internally.
        // Clear status message on any key press
        if self.state.ui.status_message.is_some() {
            self.state.clear_status();
        }

        // Cancel an in-progress panel drag on Esc before anything else
        if self.state.ui.panel_drag.is_pending_or_active()
            && key.code == crossterm::event::KeyCode::Esc
        {
            self.state.ui.panel_drag.cancel();
            self.state.needs_redraw = true;
            return Ok(());
        }

        // Esc puts back an open project held by the mouse. Any other key
        // lets it go where it is: a release lost outside the window must
        // not leave the mouse held.
        if self.is_dragging_project() {
            if key.code == crossterm::event::KeyCode::Esc {
                self.cancel_project_drag();
                return Ok(());
            }
            self.release_project_drag();
        }

        // Esc puts back a menu title or an indicator held by the mouse; any
        // other key lets it go where it is.
        if self.is_dragging_menu() {
            if key.code == crossterm::event::KeyCode::Esc {
                self.cancel_menu_drag();
                return Ok(());
            }
            self.handle_menu_drag_end()?;
        }

        // If modal window is open, handle it
        if self.state.has_modal() {
            return self.handle_modal_key(key);
        }

        // A menu bar dropdown opened with no item chosen: Left/Right walk
        // the bar on, Up/Down choose an item, and the keys that act on one
        // wait for it.
        if self.state.is_menu_open() && self.state.ui.bar_dropdown_unchosen() {
            use crossterm::event::KeyCode;
            match key.code {
                KeyCode::Left => return self.switch_to_prev_menu(),
                KeyCode::Right => return self.switch_to_next_menu(),
                KeyCode::Up | KeyCode::Down | KeyCode::Esc => {}
                _ => return Ok(()),
            }
        }

        // If Projects submenu is open, handle its navigation
        if self.state.ui.projects_submenu.open {
            return self.handle_projects_submenu_key(key);
        }

        // If Tools submenu is open, handle its navigation
        if self.state.ui.tools_submenu.open {
            return self.handle_tools_submenu_key(key);
        }

        // If Commands submenu is open, handle its navigation
        if self.state.ui.commands_submenu.open {
            return self.handle_commands_submenu_key(key);
        }

        // If the AI submenu is open, handle its navigation
        if self.state.ui.ai_submenu.open {
            return self.handle_ai_submenu_key(key);
        }

        // If Stash submenu is open, handle its navigation
        if self.state.ui.stash_submenu.open {
            return self.handle_stash_submenu_key(key);
        }

        // If Bookmarks submenu is open, handle its navigation
        if self.state.ui.bookmarks_submenu.open {
            return self.handle_bookmarks_submenu_key(key);
        }

        // An open project's menu, under its button in the menu bar
        if self.state.ui.project_action_menu.open {
            return self.handle_project_action_menu_key(key);
        }

        // If Panel action context menu is open, handle its navigation
        if self.state.ui.panel_action_menu.open {
            return self.handle_panel_action_menu_key(key);
        }

        // If per-operation popup menu is open, route keys to its handler
        if self.state.ui.operation_action_menu.open {
            return self.handle_operation_action_menu_key(key);
        }

        // If Options submenu is open, handle submenu navigation
        if self.state.ui.options_submenu.open {
            return self.handle_submenu_key(key);
        }

        // If menu is open, handle menu navigation
        if self.state.is_menu_open() {
            return self.handle_menu_key(key);
        }

        // A view shown over the layout takes the keys, but for quitting.
        if self.overlay_key(key)? {
            return Ok(());
        }

        // Handle app-level actions via HotkeyTable
        if self.handle_global_hotkey(&key)? {
            return Ok(());
        }

        // Pass key to active panel
        // `pending_status` carries a (message, is_error) pair to be applied to AppState
        // after the mutable panel borrow is released below.
        let mut pending_status: Option<(String, bool)> = None;
        // WorkspaceEdit from an accepted code action, applied after the panel
        // borrow is released (it may touch other files / panels).
        let mut pending_code_action_edit: Option<lsp_types::WorkspaceEdit> = None;
        let chord = termide_core::KeyChord::new(key, &self.normalizer);
        let (events, modal_request, config_update, escape_close) = if let Some(panel) =
            self.layout_manager.active_panel_mut()
        {
            // Escape: decide BEFORE handling the key, because handling it may
            // clear the very state that captures Escape (e.g. close an inline
            // search bar). The question is whether the panel had a mode to exit
            // when Escape arrived, not after.
            let captured_escape = panel.captures_escape();
            let mut events = panel.handle_key(chord);

            // If the panel had nothing to capture, Escape requests panel close.
            let escape_close = key.code == crossterm::event::KeyCode::Esc
                && key.modifiers.is_empty()
                && !captured_escape;

            // Legacy methods still in use
            let modal_request = panel.take_modal_request();
            let config_update = if let Some(editor) = panel.as_editor_mut() {
                // Cancel hover timer and close popup on any key press
                editor.cancel_hover_and_close_popup();

                // Flush pending LSP changes
                if let Some(ref lsp_manager) = self.state.lsp_manager {
                    editor.flush_lsp_changes(lsp_manager);
                }

                // Handle completion request (Ctrl+Space)
                if editor.take_completion_request().is_some() {
                    if let Some(ref lsp_manager) = self.state.lsp_manager {
                        editor.request_completion(lsp_manager);
                    }
                }

                // Handle auto-completion on character insertion
                if self.state.config.lsp.auto_completion {
                    if let Some(ch) = editor.take_last_inserted_char() {
                        if let Some(ref lsp_manager) = self.state.lsp_manager {
                            editor.schedule_auto_completion(ch, lsp_manager);
                        }
                    }
                }

                // Poll for completion response
                editor.poll_completion();

                // Handle hover request (mouse hover)
                if let Some((line, col)) = editor.take_hover_request() {
                    if let Some(ref lsp_manager) = self.state.lsp_manager {
                        editor.request_hover(line, col, lsp_manager);
                    }
                }

                // Poll for hover response
                editor.poll_hover();

                // Handle go-to-definition request (Ctrl+click)
                if let Some((line, col)) = editor.take_definition_request() {
                    if let Some(ref lsp_manager) = self.state.lsp_manager {
                        editor.request_definition(line, col, lsp_manager);
                    }
                }

                // Poll for definition response (returns PanelEvent::OpenFileAt)
                if let Some(event) = editor.poll_definition() {
                    events.push(event);
                }

                // Handle find-references request (Shift+F12)
                if let Some((line, col)) = editor.take_references_request() {
                    if let Some(ref lsp_manager) = self.state.lsp_manager {
                        editor.request_references(line, col, lsp_manager);
                    }
                }

                // Handle rename-symbol request (F2)
                if let Some((line, col)) = editor.take_rename_request() {
                    let word = editor.get_word_at_cursor();
                    let path_opt = editor.file_path().map(|p| p.to_path_buf());
                    if word.is_empty() {
                        let t = termide_i18n::t();
                        pending_status = Some((t.lsp_rename_no_identifier().to_string(), false));
                    } else if path_opt.is_none() {
                        let t = termide_i18n::t();
                        pending_status = Some((t.lsp_rename_unsaved_file().to_string(), true));
                    } else if let Some(path) = path_opt {
                        events.push(termide_core::PanelEvent::ShowInput {
                            prompt: termide_i18n::t().lsp_rename_prompt_fmt(&word),
                            initial_value: word,
                            on_submit: termide_core::InputAction::RenameSymbol {
                                file_path: path,
                                line,
                                column: col,
                            },
                        });
                    }
                }

                // A fold waits on the server's folding ranges.
                if editor.take_folding_request() {
                    editor.request_folding_ranges(self.state.lsp_manager.as_ref());
                }
                editor.poll_folding_ranges();

                // Handle code-action request (Alt+Enter)
                if editor.take_code_action_request() {
                    if let Some(ref lsp_manager) = self.state.lsp_manager {
                        editor.request_code_action(lsp_manager);
                    }
                }

                // Poll for code-action response (opens the popup)
                editor.poll_code_action();

                // An accepted action with a deferred edit needs a resolve round-trip.
                if let Some(action) = editor.take_code_action_resolve() {
                    if let Some(ref lsp_manager) = self.state.lsp_manager {
                        editor.request_code_action_resolve(action, lsp_manager);
                    }
                }
                editor.poll_code_action_resolve();

                // A command-based action (e.g. phpactor "Import class") runs via
                // executeCommand; its edit returns later through applyEdit.
                if let Some(command) = editor.take_code_action_command() {
                    if let Some(ref lsp_manager) = self.state.lsp_manager {
                        editor.request_execute_command(command, lsp_manager);
                    }
                }

                // Collect a ready code-action edit to apply after the borrow.
                pending_code_action_edit = editor.take_code_action_edit();

                // Poll for references response
                if let Some(locations) = editor.poll_references() {
                    let ref_locations: Vec<termide_core::ReferenceLocation> = locations
                        .into_iter()
                        .filter_map(|loc| {
                            let path = termide_lsp::uri_to_path(&loc.uri)?;
                            Some(termide_core::ReferenceLocation {
                                path,
                                line: loc.range.start.line as usize,
                                column: loc.range.start.character as usize,
                            })
                        })
                        .collect();
                    if ref_locations.is_empty() {
                        events.push(termide_core::PanelEvent::SetStatusMessage {
                            message: i18n::t().references_none().to_string(),
                            is_error: false,
                        });
                    } else {
                        events.push(termide_core::PanelEvent::OpenReferencesPanel {
                            locations: ref_locations,
                            symbol_name: None,
                        });
                    }
                }

                editor.take_config_update()
            } else {
                None
            };

            (events, modal_request, config_update, escape_close)
        } else {
            (vec![], None, None, false)
        };

        // Check if panel already handled Escape by emitting ClosePanel
        let panel_handled_escape = escape_close
            && events
                .iter()
                .any(|e| matches!(e, termide_core::PanelEvent::ClosePanel));

        // Process panel events (new event-based architecture)
        self.process_panel_events(events)?;

        // Escape close: show confirmation before closing panel
        // Skip if panel already handled Escape by emitting ClosePanel
        if escape_close && !panel_handled_escape {
            self.handle_escape_close_request()?;
        }

        // Apply an accepted code action's WorkspaceEdit (outside the panel
        // borrow, since it can write other files and reload their editors).
        if let Some(edit) = pending_code_action_edit {
            match self.apply_workspace_edit(edit) {
                Ok(0) => self
                    .state
                    .set_info(termide_i18n::t().lsp_code_action_no_changes().to_string()),
                Ok(count) => self
                    .state
                    .set_info(termide_i18n::t().lsp_code_action_applied_fmt(count)),
                Err(e) => self
                    .state
                    .set_error(termide_i18n::t().lsp_code_action_failed_fmt(&e.to_string())),
            }
        }

        // Apply pending status message (e.g., from rename guard rails)
        if let Some((msg, is_error)) = pending_status {
            if is_error {
                self.state.set_error(msg);
            } else {
                self.state.set_info(msg);
            }
        }

        // The global config file was saved in the editor.
        if let Some(new_config) = config_update {
            self.adopt_global_file(new_config);
            self.state
                .set_info(termide_i18n::t().status_config_saved().to_string());
        }

        // Handle modal window request from panel (legacy, still used)
        if let Some((action, modal)) = modal_request {
            self.handle_modal_request(action, modal)?;
        }

        Ok(())
    }

    /// Handle modal request from panel
    pub(super) fn handle_modal_request(
        &mut self,
        action: PendingAction,
        modal: ActiveModal,
    ) -> Result<()> {
        self.open_modal_request(action, modal, false)
    }

    /// Handle a modal request a panel raised in its tick — a host key, an
    /// archive password, a connection error: it waits while another
    /// question is open (see [`crate::state::AppState::ask_when_free`]).
    pub(super) fn handle_background_modal_request(
        &mut self,
        action: PendingAction,
        modal: ActiveModal,
    ) -> Result<()> {
        self.open_modal_request(action, modal, true)
    }

    fn open_modal_request(
        &mut self,
        mut action: PendingAction,
        mut modal: ActiveModal,
        background: bool,
    ) -> Result<()> {
        // For Copy/Move - find all other FM panels and create suggestions
        let is_copy = matches!(action, PendingAction::CopyPath { .. });

        match &mut action {
            PendingAction::CopyPath {
                target_directory,
                sources,
                ..
            }
            | PendingAction::MovePath {
                target_directory,
                sources,
                ..
            } => {
                if target_directory.is_none() && !sources.is_empty() {
                    modal = self.prepare_copy_move_modal(sources, target_directory, is_copy);
                }
            }
            PendingAction::UnpackArchives { archives } if !archives.is_empty() => {
                modal = self.prepare_unpack_modal(archives);
            }
            _ => {}
        }

        if let (PendingAction::GoToPath { current_directory }, ActiveModal::Input(input)) =
            (&action, &mut modal)
        {
            input.set_suggestions(Box::new(crate::app::modal::PathSuggestions::new(
                current_directory.clone(),
                self.project_root.clone(),
            )));
        }

        // Save As offers the panels' directories and the recent
        // destinations, as copy does.
        if let (
            PendingAction::SaveFileAs { directory }
            | PendingAction::SaveContentAs { directory, .. },
            ActiveModal::SaveAs(save_as),
        ) = (&action, &mut modal)
        {
            save_as.set_base_dir(directory.clone());
            save_as.set_keybindings(&self.state.config.file_manager.keybindings);
            save_as.set_quick_destinations(self.destination_roots());
        }

        // Pack offers them as well; the panel asking knows none.
        if let (PendingAction::PackPaths { .. }, ActiveModal::EditableSelect(pack)) =
            (&action, &mut modal)
        {
            pack.set_quick_destinations(self.destination_roots());
        }

        // Handle navigation actions without modal window
        match action {
            PendingAction::NextPanel => {
                self.layout_manager.next_group();
                return Ok(());
            }
            PendingAction::PrevPanel => {
                self.layout_manager.prev_group();
                return Ok(());
            }
            _ => {}
        }

        if background {
            // Raised by a panel's tick, not by the user: it waits behind an
            // open question rather than replacing it.
            if !self.state.ask_when_free(action, modal) {
                return Ok(());
            }
        } else {
            self.state.set_pending_action(action, modal);
        }

        // Check if there's a channel receiver for directory size in panel
        if let Some(panel) = self.layout_manager.active_panel_mut() {
            if let Some(fm) = panel.as_file_manager_mut() {
                if let Some(rx) = fm.dir_size_receiver.take() {
                    self.state.dir_size_receiver = Some(rx);
                }
                if let Some(rx) = fm.git_info_receiver.take() {
                    self.state.file_git_receiver = Some(rx);
                }
            }
        }

        Ok(())
    }

    /// Prepare modal for copy/move operations
    fn prepare_copy_move_modal(
        &mut self,
        sources: &[std::path::PathBuf],
        target_directory: &mut Option<std::path::PathBuf>,
        is_copy: bool,
    ) -> ActiveModal {
        // CRITICAL: Close any existing modal first to prevent stale modals during operations
        self.state.close_modal();

        // Get source directory to exclude from default selection
        let source_dir = sources[0].parent().map(|p| p.display().to_string());

        // The directories of the panels and the recent destinations are the
        // quick destinations; the default is one of the panels'.
        let panel_dirs: Vec<String> = self.find_all_other_panel_paths();
        let options = self.destination_roots();
        let dest_dir = default_destination_dir(
            source_dir.as_deref(),
            &self.other_file_manager_paths(),
            &panel_dirs,
        )
        .map(str::to_string)
        .or(source_dir.clone())
        .unwrap_or_else(|| "/".to_string());

        // A path typed relative is taken from this directory: the one the
        // default names, not the copy of a single file it names in it.
        *target_directory = Some(destination_base(&dest_dir));

        // A single file keeps its name: the path names the copy.
        let file_name = match sources {
            [source] => source.file_name().and_then(|n| n.to_str()),
            _ => None,
        };
        let default_dest = match file_name {
            // A remote destination is a percent-encoded URL.
            Some(name) if termide_vfs::is_vfs_url(&dest_dir) => format!(
                "{}/{}",
                dest_dir.trim_end_matches('/'),
                termide_vfs::encode_url_path(name)
            ),
            Some(name) => format!("{}/{}", dest_dir.trim_end_matches('/'), name),
            None if dest_dir.ends_with('/') => dest_dir,
            None => format!("{}/", dest_dir),
        };

        // Prepare title and prompt
        let t = i18n::t();
        let (title, prompt) = if sources.len() == 1 {
            let source_name = sources[0]
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("?");

            if is_copy {
                (t.modal_copy_single_title(source_name), String::new())
            } else {
                (t.modal_move_single_title(source_name), String::new())
            }
        } else if is_copy {
            (t.modal_copy_multiple_title(sources.len()), String::new())
        } else {
            (t.modal_move_multiple_title(sources.len()), String::new())
        };

        let mut modal =
            termide_modal::EditableSelectModal::new(title, prompt, default_dest, options)
                .with_keybindings(&self.state.config.file_manager.keybindings);
        if let Some(dir) = source_dir {
            modal = modal.with_base_dir(std::path::PathBuf::from(dir));
        }
        if file_name.is_some() {
            modal = modal.keeping_file_name();
        }
        if is_copy {
            modal = modal
                .with_checkbox(t.checkbox_create_symlink().to_string())
                .with_conditional_checkbox(t.checkbox_relative_symlink().to_string());
        }
        ActiveModal::EditableSelect(Box::new(modal))
    }
}

/// Directory a copy or move defaults to: the nearest other file manager,
/// else the first other panel directory, never the directory the sources
/// come from. Directories are compared whole, so a panel sitting in a
/// subdirectory of the source directory is a valid destination.
fn default_destination_dir<'a>(
    source_dir: Option<&str>,
    file_managers: &'a [String],
    panel_dirs: &'a [String],
) -> Option<&'a str> {
    let is_source = |dir: &str| {
        source_dir.is_some_and(|src| dir.trim_end_matches('/') == src.trim_end_matches('/'))
    };
    file_managers
        .iter()
        .chain(panel_dirs)
        .map(String::as_str)
        .find(|dir| !is_source(dir))
}

/// The directory a destination typed relative is taken from, as the copy
/// or move prompt gives it: the root stays the root.
fn destination_base(dest_dir: &str) -> std::path::PathBuf {
    match dest_dir.trim_end_matches('/') {
        "" => std::path::PathBuf::from("/"),
        dir => std::path::PathBuf::from(dir),
    }
}

#[cfg(test)]
mod tests {
    use super::{default_destination_dir, destination_base};

    /// A relative destination is taken from the default's directory, never
    /// from the path of a single file's copy in it.
    #[test]
    fn a_relative_destination_is_taken_from_a_directory() {
        assert_eq!(
            destination_base("/proj/dst/"),
            std::path::PathBuf::from("/proj/dst")
        );
        assert_eq!(destination_base("/"), std::path::PathBuf::from("/"));
    }

    fn dirs(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn destination_may_be_a_subdirectory_of_the_source() {
        let panels = dirs(&["/proj/", "/proj/sub/"]);
        assert_eq!(
            default_destination_dir(Some("/proj"), &[], &panels),
            Some("/proj/sub/")
        );
    }

    #[test]
    fn other_file_manager_wins_over_other_panels() {
        let fms = dirs(&["/data/backup"]);
        let panels = dirs(&["/data/backup/", "/home/", "/proj/"]);
        assert_eq!(
            default_destination_dir(Some("/proj"), &fms, &panels),
            Some("/data/backup")
        );
    }

    #[test]
    fn file_manager_in_the_source_directory_is_skipped() {
        let fms = dirs(&["/proj", "/tmp"]);
        assert_eq!(
            default_destination_dir(Some("/proj"), &fms, &[]),
            Some("/tmp")
        );
    }

    #[test]
    fn no_destination_when_every_panel_is_in_the_source_directory() {
        let fms = dirs(&["/proj"]);
        let panels = dirs(&["/proj/"]);
        assert_eq!(default_destination_dir(Some("/proj"), &fms, &panels), None);
        assert_eq!(default_destination_dir(Some("/"), &dirs(&["/"]), &[]), None);
    }
}
