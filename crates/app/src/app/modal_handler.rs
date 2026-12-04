//! Modal window handling for the application.

use anyhow::Result;
use crossterm::event::KeyCode;

use super::App;
use crate::state::ActiveModal;
use crate::PanelExt;
use termide_modal::ModalResult;
use termide_ui::path_utils;

impl App {
    /// Handle keyboard event in modal window
    pub(super) fn handle_modal_key(&mut self, key: crossterm::event::KeyEvent) -> Result<()> {
        if self.move_switcher_project(&key) {
            return Ok(());
        }
        // Indicator modals opened from menu: intercept Left/Right/Esc for menu navigation
        if self.state.is_menu_open() {
            let is_resource = self.state.is_resource_modal_open();
            let is_calendar = matches!(self.state.active_modal, Some(ActiveModal::Calendar(_)));

            if is_resource || is_calendar {
                match key.code {
                    KeyCode::Esc => {
                        self.state.close_indicator_modal();
                        self.state.close_menu();
                        return Ok(());
                    }
                    KeyCode::Left if is_resource => {
                        self.state.close_indicator_modal();
                        self.switch_to_prev_menu()?;
                        return Ok(());
                    }
                    KeyCode::Right if is_resource => {
                        self.state.close_indicator_modal();
                        self.switch_to_next_menu()?;
                        return Ok(());
                    }
                    KeyCode::Left if is_calendar => {
                        if let Some(ActiveModal::Calendar(cal)) = &self.state.active_modal {
                            if cal.at_left_edge() {
                                self.state.close_indicator_modal();
                                self.switch_to_prev_menu()?;
                                return Ok(());
                            }
                        }
                        // Not at edge — fall through to calendar's own handler
                    }
                    KeyCode::Right if is_calendar => {
                        if let Some(ActiveModal::Calendar(cal)) = &self.state.active_modal {
                            if cal.at_right_edge() {
                                self.state.close_indicator_modal();
                                self.switch_to_next_menu()?;
                                return Ok(());
                            }
                        }
                    }
                    _ => {} // Other keys — fall through to modal handler
                }
            }
        }

        // Build canonical+raw chord once for the modal handler.
        let chord = termide_core::KeyChord::new(key, &self.normalizer);

        // Get mutable reference to active modal window
        if let Some(modal) = self.state.get_active_modal_mut() {
            // Handle event in corresponding modal window
            let modal_result = modal.handle_key_erased(chord)?;
            // Taken now: the result below may close the modal.
            if let ActiveModal::Settings(settings) = modal {
                self.settings_save = settings.take_save_request().or(self.settings_save.take());
                self.vault
                    .queue_key_changes(settings.take_api_key_changes());
            }

            // If modal window returned result, handle it
            if let Some(result) = modal_result {
                if matches!(modal, ActiveModal::Usage(_)) {
                    return self.finish_usage(result);
                }
                if matches!(modal, ActiveModal::Help(_)) {
                    self.finish_help();
                    return Ok(());
                }
                let result = conflict_dismissal_as_cancel(modal, result);
                // Check modal type before taking state references
                let is_rename_pattern = matches!(modal, ActiveModal::RenamePattern(_));

                // Handle cancellation from RenamePattern - return to ConflictModal
                if is_rename_pattern && matches!(result, ModalResult::Cancelled) {
                    // Take operation from pending action and return to ConflictModal
                    match self.state.take_pending_action() {
                        // A running worker still waits: asked again, not left.
                        Some(termide_state::PendingAction::RenameOperationConflict {
                            conflict,
                        }) => {
                            self.ask_worker_conflict(conflict, None);
                            return Ok(());
                        }
                        Some(termide_state::PendingAction::RenameWithPattern {
                            operation, ..
                        }) => {
                            use termide_modal::ConflictModal;

                            if let Some(source) = operation.current_source() {
                                let final_dest = path_utils::resolve_batch_destination_path(
                                    source,
                                    &operation.destination,
                                    operation.sources.len() == 1,
                                    operation.destination_is_directory(),
                                );

                                let remaining_items = operation
                                    .sources
                                    .len()
                                    .saturating_sub(operation.current_index + 1);
                                let modal =
                                    ConflictModal::new(source, &final_dest, remaining_items);
                                self.state.pending_action =
                                    Some(termide_state::PendingAction::ContinueBatchOperation {
                                        operation,
                                    });
                                self.state.active_modal =
                                    Some(ActiveModal::Conflict(Box::new(modal)));
                                return Ok(());
                            }
                        }
                        _ => {}
                    }
                }

                // Return to the menu a deletion was started from on cancel
                if matches!(result, ModalResult::Cancelled) {
                    use termide_state::PendingAction;
                    if let Some(action) = self.state.pending_action.take() {
                        match action {
                            PendingAction::DeleteBookmark {
                                group,
                                is_project,
                                selected,
                                ..
                            }
                            | PendingAction::AddBookmark {
                                group,
                                is_project,
                                selected,
                            }
                            | PendingAction::EditBookmark {
                                group,
                                is_project,
                                selected,
                                ..
                            } => {
                                self.state.close_modal();
                                self.reopen_bookmarks_menu(group, is_project, selected);
                                return Ok(());
                            }
                            PendingAction::DeleteBookmarkGroup {
                                selected,
                                is_project,
                                ..
                            } => {
                                self.state.close_modal();
                                self.reopen_bookmarks_menu(None, is_project, selected);
                                return Ok(());
                            }
                            PendingAction::DeleteProject { from, .. }
                            | PendingAction::CloseProject { from, .. }
                            | PendingAction::TransferProject { from, .. }
                            | PendingAction::RelinkProject { from, .. }
                            | PendingAction::ConfirmProjectMove { from, .. } => {
                                self.state.close_modal();
                                self.return_to_projects(from)?;
                                return Ok(());
                            }
                            PendingAction::RelinkSessions { .. } => {
                                self.state.close_modal();
                                self.reopen_ai_menu(termide_state::AiSection::Sessions);
                                return Ok(());
                            }
                            PendingAction::Vault => {
                                self.state.close_modal();
                                self.vault_prompt_cancelled();
                                return Ok(());
                            }
                            PendingAction::HostKey { .. } => {
                                self.state.close_modal();
                                self.dismiss_host_key(action);
                                return Ok(());
                            }
                            // A refused quit is answered by the refusal. Keeping
                            // it pending — as before — let a later modal's Enter
                            // run it: a quit dismissed with Esc came back to end
                            // the app when an unrelated report modal closed.
                            PendingAction::QuitApplication => {}
                            // Settings save as they change; closing is all
                            // that is left of them.
                            PendingAction::Settings => {}
                            // Declined: the edits stay unsaved in the editor.
                            PendingAction::OverwriteRemoteSave { .. } => {}
                            // Dismissed: the panel stays on its last listing.
                            PendingAction::ConnectionLost { .. } => {}
                            other => self.state.pending_action = Some(other),
                        }
                    }
                }

                self.sync_copy_symlink_flag();
                self.sync_pack_level();
                // Read InputModal checkbox before closing (used by stash push)
                if let Some(termide_modal::ActiveModal::Input(ref modal)) = self.state.active_modal
                {
                    self.state.stash.include_untracked = modal.is_checkbox_checked();
                }
                self.capture_vault_checkbox();
                self.remember_destination(&result);
                self.state.close_modal();
                if let ModalResult::Confirmed(value) = result {
                    self.handle_modal_result(value)?;
                }
            }
        }
        // A button pressed on a checklist leaves it open: handed over now.
        self.deliver_checklist_presses();
        self.flush_settings_save();
        self.try_apply_permissions_live();
        self.fill_usage();
        Ok(())
    }

    /// Hand the buttons pressed on an open panel checklist to the focused
    /// panel that raised it, the list staying open: the panel acts and
    /// brings the list up to date with a refresh.
    fn deliver_checklist_presses(&mut self) {
        let Some(termide_state::PendingAction::PanelChecklist { action }) =
            self.state.pending_action.as_ref()
        else {
            return;
        };
        let action = action.clone();
        let Some(ActiveModal::Checklist(modal)) = self.state.active_modal.as_mut() else {
            return;
        };
        let pressed = modal.take_pressed();
        if pressed.is_empty() {
            return;
        }
        if let Some(panel) = self.asking_panel_mut() {
            for id in pressed {
                panel.handle_command(termide_core::PanelCommand::ChecklistButton {
                    action: action.clone(),
                    id,
                });
            }
        }
        self.state.needs_redraw = true;
    }

    /// The panel a panel prompt (input, selection, checklist, confirmation)
    /// came from: a view shown over the layout when one is up — it has the
    /// keys — else the focused panel.
    fn asking_panel_mut(&mut self) -> Option<&mut Box<dyn termide_core::Panel>> {
        if self.layout_manager.overlay.is_some() {
            self.layout_manager.overlay.as_mut()
        } else {
            self.layout_manager.active_panel_mut()
        }
    }

    /// Hand a bracketed paste to the open modal; `false` when none is open
    /// and the paste belongs to the active panel.
    pub(super) fn handle_modal_paste(&mut self, text: &str) -> bool {
        paste_into_modal(self.state.get_active_modal_mut(), text)
    }

    /// Handle mouse event in modal window
    pub(super) fn handle_modal_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        modal_area: ratatui::layout::Rect,
    ) -> Result<()> {
        // Get mutable reference to active modal window
        if let Some(modal) = self.state.get_active_modal_mut() {
            // Handle event in corresponding modal window
            let modal_result = modal.handle_mouse_erased(mouse, modal_area)?;
            // Taken now: the result below may close the modal.
            if let termide_modal::ActiveModal::Settings(settings) = modal {
                self.settings_save = settings.take_save_request().or(self.settings_save.take());
                self.vault
                    .queue_key_changes(settings.take_api_key_changes());
            }

            // If modal window returned result, handle it
            if let Some(result) = modal_result {
                if matches!(modal, termide_modal::ActiveModal::Usage(_)) {
                    return self.finish_usage(result);
                }
                if matches!(modal, termide_modal::ActiveModal::Help(_)) {
                    self.finish_help();
                    return Ok(());
                }
                let result = conflict_dismissal_as_cancel(modal, result);
                // Check if this is a git push/pull action that should keep modal open
                if self.handle_git_push_pull_from_modal(&result)? {
                    return Ok(());
                }

                self.sync_copy_symlink_flag();
                self.sync_pack_level();
                // Read InputModal checkbox before closing (used by stash push)
                if let Some(termide_modal::ActiveModal::Input(ref modal)) = self.state.active_modal
                {
                    self.state.stash.include_untracked = modal.is_checkbox_checked();
                }
                if matches!(result, ModalResult::Cancelled)
                    && matches!(
                        self.state.pending_action,
                        Some(termide_state::PendingAction::Vault)
                    )
                {
                    self.state.pending_action = None;
                    self.state.close_modal();
                    self.vault_prompt_cancelled();
                    return Ok(());
                }
                if matches!(result, ModalResult::Cancelled) {
                    if let Some(action) = self.state.pending_action.take() {
                        self.state.pending_action = self.dismiss_host_key(action);
                    }
                }
                self.capture_vault_checkbox();
                self.remember_destination(&result);
                self.state.close_modal();
                if let ModalResult::Confirmed(value) = result {
                    self.handle_modal_result(value)?;
                }
            }
        }
        // A button pressed on a checklist leaves it open: handed over now.
        self.deliver_checklist_presses();
        self.flush_settings_save();
        self.try_apply_permissions_live();
        self.fill_usage();
        Ok(())
    }

    /// Answer the connection-lost dialog `ticket` on the file manager that
    /// raised it: a dialog that waited behind another may be answered after
    /// the focus moved to another panel. When that panel is gone the answer
    /// has nothing to act on, and no other panel is reconnected or closed
    /// in its place.
    fn handle_connection_lost_answer(&mut self, ticket: u64, value: termide_modal::ModalOutput) {
        use termide_modal::InfoActionResult;
        let Some(InfoActionResult::Action(id)) = value.get::<InfoActionResult>() else {
            return;
        };
        let asked = |panel: &dyn termide_core::Panel| {
            panel
                .downcast_ref::<termide_panel_file_manager::FileManager>()
                .is_some_and(|fm| fm.raised_connection_question(ticket))
        };
        match id.as_str() {
            "reconnect" | "go_local" => {
                let Some(fm) = self
                    .layout_manager
                    .iter_all_panels_mut()
                    .filter_map(|panel| panel.as_file_manager_mut())
                    .find(|fm| fm.raised_connection_question(ticket))
                else {
                    return;
                };
                if id == "reconnect" {
                    fm.reconnect_remote();
                } else {
                    fm.switch_to_local_home();
                }
            }
            "close" if self.layout_manager.focus_panel_where(asked) => {
                self.close_panel_at_index();
            }
            _ => {}
        }
    }

    /// Answer a host-key question whose dialog was closed without a button
    /// (Esc) as Cancel, so the file manager stops waiting on it; any other
    /// action is handed back.
    fn dismiss_host_key(
        &mut self,
        action: termide_state::PendingAction,
    ) -> Option<termide_state::PendingAction> {
        let Some((url, fingerprint, answer)) = dismissed_host_key(&action) else {
            return Some(action);
        };
        let (url, fingerprint) = (url.to_string(), fingerprint.to_string());
        self.answer_host_key(&url, &fingerprint, answer);
        None
    }

    /// Hand the unknown-host-key answer to the file manager waiting on that
    /// key. Any panel may have raised the question, not only the active one.
    fn answer_host_key(
        &mut self,
        url: &str,
        fingerprint: &str,
        answer: termide_panel_file_manager::HostKeyAnswer,
    ) {
        for panel in self.layout_manager.iter_all_panels_mut() {
            if let Some(fm) = panel.as_file_manager_mut() {
                if fm.answer_host_key(url, fingerprint, answer) {
                    break;
                }
            }
        }
        self.state.needs_redraw = true;
    }

    /// Handle modal window result
    pub(super) fn handle_modal_result(&mut self, value: termide_modal::ModalOutput) -> Result<()> {
        use termide_state::PendingAction;

        if let Some(action) = self.state.take_pending_action() {
            match action {
                PendingAction::PanelChecklist { action } => {
                    // Like a selection, to the focused panel that raised it;
                    // cancelling changes nothing.
                    if let Some(outcome) = value.get::<termide_core::ChecklistOutcome>() {
                        if let Some(panel) = self.asking_panel_mut() {
                            panel.handle_command(termide_core::PanelCommand::ChecklistDone {
                                action,
                                checked: outcome.checked.clone(),
                            });
                        }
                        self.state.needs_redraw = true;
                    }
                }
                PendingAction::PanelSelection { action } => {
                    // Cancelling leaves the panel unanswered on purpose: it
                    // keeps its pending state and can re-ask. Deliver to the
                    // focused panel — the one that raised the prompt — not the
                    // first that happens to handle it, so with several panels of
                    // the same kind open the answer lands where it was asked.
                    // A list answers with the rows picked, a row of
                    // buttons (`ShowChoice`) with the one pressed.
                    if let Some(index) = value
                        .get::<Vec<usize>>()
                        .and_then(|picked| picked.first().copied())
                        .or_else(|| value.get::<usize>().copied())
                    {
                        if let Some(panel) = self.asking_panel_mut() {
                            panel.handle_command(termide_core::PanelCommand::SelectionMade {
                                action,
                                index,
                            });
                        }
                        self.state.needs_redraw = true;
                    }
                }
                PendingAction::PanelInput { action } => {
                    // The typed answer goes to the focused panel that raised the
                    // prompt (e.g. renaming a session), not the first panel that
                    // recognises the action — otherwise, with several agent
                    // panels open, the wrong session would be renamed.
                    if let Some(text) = value.get::<String>() {
                        if let Some(panel) = self.asking_panel_mut() {
                            panel.handle_command(termide_core::PanelCommand::InputSubmitted {
                                action,
                                text: text.clone(),
                            });
                        }
                        self.state.needs_redraw = true;
                    }
                }
                PendingAction::PanelConfirm { action } => {
                    // Only an accepted confirmation reaches the panel; on cancel
                    // it stays as it was. As with the input and selection
                    // prompts, deliver to the focused panel that raised it.
                    if value.get::<bool>().copied().unwrap_or(false) {
                        if let Some(panel) = self.asking_panel_mut() {
                            panel.handle_command(termide_core::PanelCommand::Confirmed { action });
                        }
                        self.state.needs_redraw = true;
                    }
                }
                PendingAction::CreateFile { directory } => {
                    self.handle_create_file(directory, value)?;
                }
                PendingAction::ViewPath { base_dir } => {
                    self.handle_view_path(base_dir, value)?;
                }
                PendingAction::Vault => {
                    self.vault_prompt_confirmed(value);
                }
                PendingAction::CreateDirectory { directory } => {
                    self.handle_create_directory(directory, value)?;
                }
                PendingAction::DeletePath { paths } => {
                    self.handle_delete_path(paths, value, false)?;
                }
                PendingAction::TrashPath { paths } => {
                    self.handle_delete_path(paths, value, true)?;
                }
                PendingAction::DeleteRemotePath { paths, vfs_manager } => {
                    self.handle_delete_remote_path(paths, vfs_manager, value)?;
                }
                PendingAction::CleanupPartialRemote { path, vfs_manager } => {
                    // Confirmed → delete in the background; the tick's
                    // `check_remote_move_deletes` logs the outcome and
                    // re-lists the file managers once it is done.
                    if value.get::<bool>().copied().unwrap_or(false) {
                        let op = vfs_manager.delete(&path);
                        self.state
                            .remote_move_deletes
                            .push(crate::state::RemoteDelete {
                                path,
                                op,
                                kind: crate::state::RemoteDeleteKind::CancelledUpload,
                            });
                    }
                }
                PendingAction::SaveFileAs { directory } => {
                    self.handle_save_file_as(directory, value)?;
                }
                PendingAction::SaveContentAs { directory, content } => {
                    self.handle_save_content_as(directory, content, value)?;
                }
                PendingAction::ConfirmSaveFileAs { path, executable } => {
                    self.handle_confirm_save_file_as(path, executable, value)?;
                }
                PendingAction::ConfirmSaveContentAs { path, content } => {
                    self.handle_confirm_save_content_as(path, content, value)?;
                }
                PendingAction::SaveBinary => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        if let Some(panel) = self.layout_manager.active_panel_mut() {
                            if let Some(bin) =
                                panel.downcast_mut::<termide_panel_binary::BinaryPanel>()
                            {
                                match bin.save() {
                                    Ok(Some(bak)) => {
                                        let name = bak
                                            .file_name()
                                            .map(|n| n.to_string_lossy().into_owned())
                                            .unwrap_or_default();
                                        self.state.set_info(
                                            termide_i18n::t().status_saved_backup_fmt(&name),
                                        )
                                    }
                                    Ok(None) => {}
                                    Err(e) => self.show_error_modal(
                                        termide_i18n::t().status_error_save(&e.to_string()),
                                    ),
                                }
                            }
                        }
                    }
                }
                PendingAction::ClosePanel => {
                    self.handle_close_panel(value)?;
                }
                PendingAction::CloseEditorWithSave => {
                    self.handle_close_editor_with_save(value)?;
                }
                PendingAction::StopEditing { path } => {
                    if let Some(&choice) = value.get::<usize>() {
                        self.stop_editing(&path, choice);
                    }
                }
                PendingAction::CloseEditorExternal => {
                    self.handle_close_editor_external(value)?;
                }
                PendingAction::CloseEditorConflict => {
                    self.handle_close_editor_conflict(value)?;
                }
                PendingAction::OverwriteRemoteSave {
                    editor_path,
                    server_mtime,
                    close_after,
                } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        self.overwrite_remote_save(editor_path, server_mtime, close_after);
                    }
                }
                PendingAction::CopyPath {
                    sources,
                    target_directory,
                    create_symlink,
                    create_relative_symlink,
                } => {
                    self.handle_copy_path(
                        sources,
                        target_directory,
                        create_symlink,
                        create_relative_symlink,
                        value,
                    )?;
                }
                PendingAction::MovePath {
                    sources,
                    target_directory,
                } => {
                    // A move consumes the cut it came from — pasting the same
                    // list again would try to move sources that are already
                    // gone. Only on a confirmed Yes: cancelling keeps the cut
                    // alive, and only for a matching list, so renaming an
                    // unrelated file does not drop a live cut.
                    if *value.get::<bool>().unwrap_or(&false) && termide_clipboard::is_cut(&sources)
                    {
                        termide_clipboard::clear_cut();
                    }
                    self.handle_move_path(sources, target_directory, value)?;
                }
                PendingAction::PackPaths { sources, level } => {
                    self.handle_pack_paths(sources, level, value)?;
                }
                PendingAction::UnpackArchives { archives } => {
                    self.handle_unpack_archives(archives, value)?;
                }
                PendingAction::ConfirmUnpack { plan } => {
                    self.handle_confirm_unpack(plan, value)?;
                }
                PendingAction::UnpackPassword { plan } => {
                    self.handle_unpack_password(plan, value)?;
                }
                PendingAction::SelectByMask { select } => {
                    if let Some(mask) = value.get::<String>() {
                        if let Some(fm) = self.active_file_manager_mut() {
                            fm.apply_selection_mask(mask, select);
                        }
                    }
                }
                PendingAction::ArchivePassword { archive } => {
                    if let Some(password) = value.get::<String>() {
                        // To the panel that asked: a question that waited
                        // behind another may show after the focus moved.
                        let asker = self
                            .layout_manager
                            .iter_all_panels_mut()
                            .filter_map(|panel| panel.as_file_manager_mut())
                            .position(|fm| fm.awaits_archive_password(&archive));
                        let fm = match asker {
                            Some(at) => self
                                .layout_manager
                                .iter_all_panels_mut()
                                .filter_map(|panel| panel.as_file_manager_mut())
                                .nth(at),
                            None => self.active_file_manager_mut(),
                        };
                        if let Some(fm) = fm {
                            fm.open_archive_with_password(archive, password.clone());
                        }
                    }
                }
                PendingAction::HostKey { url, fingerprint } => {
                    self.answer_host_key(&url, &fingerprint, host_key_answer(&value));
                }
                PendingAction::BatchFileOperation { operation } => {
                    self.process_batch_operation(operation);
                }
                PendingAction::ContinueBatchOperation { operation } => {
                    self.handle_continue_batch_operation(operation, value)?;
                }
                PendingAction::RenameWithPattern {
                    operation,
                    original_name,
                    all,
                } => {
                    self.handle_rename_with_pattern(operation, original_name, all, value)?;
                }
                PendingAction::ChangeEditorTabSize => {
                    if let Some(text) = value.get::<String>() {
                        if let Ok(n) = text.trim().parse::<usize>() {
                            let n = n.clamp(1, 16);
                            if let Some(panel) = self.layout_manager.active_panel_mut() {
                                if let Some(editor) = panel.as_editor_mut() {
                                    editor.set_tab_size_override(Some(n));
                                }
                            }
                        }
                    }
                }
                PendingAction::GotoLine => {
                    if let Some(text) = value.get::<String>() {
                        // Accept "line" or "line:column" (1-based, matching the
                        // status-bar Pos display).
                        let raw = text.trim();
                        let mut parts = raw.splitn(2, ':');
                        if let Some(Ok(line)) = parts.next().map(|s| s.trim().parse::<usize>()) {
                            if line > 0 {
                                let column = parts
                                    .next()
                                    .and_then(|s| s.trim().parse::<usize>().ok())
                                    .filter(|&c| c > 0)
                                    .map(|c| c - 1)
                                    .unwrap_or(0);
                                self.event_goto_position(line - 1, column);
                            }
                        }
                    }
                }
                PendingAction::QuitApplication => {
                    // Only an accepted answer quits. Quit always asks behind a
                    // ConfirmModal, whose result is a `bool`; every other arm of
                    // this match checks that bool and this one did not, so a
                    // quit the user refused — or an answer from any other modal
                    // — ended the application.
                    if quit_is_confirmed(&value) {
                        self.state.quit();
                    }
                }
                // Closing the settings carries nothing: they save as they change.
                PendingAction::Settings => {}
                PendingAction::CancelOperation(op_id) => {
                    // User confirmed cancelling the background operation.
                    if value.get::<bool>().copied().unwrap_or(false) {
                        self.event_cancel_operation(op_id);
                    }
                }
                PendingAction::ReplaceInContent { replace_with } => {
                    // User confirmed replacing all content-search matches.
                    if value.get::<bool>().copied().unwrap_or(false) {
                        self.start_content_replace(&replace_with);
                    }
                }
                PendingAction::SwitchProject => {
                    self.handle_switch_project(value)?;
                }
                PendingAction::CloseProject { root, from } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        self.close_project(&root, from)?;
                    } else {
                        self.return_to_projects(from)?;
                    }
                }
                PendingAction::TransferProject { root, copy, from } => {
                    match value.get::<String>().cloned() {
                        Some(input) => {
                            self.handle_transfer_project_input(root, copy, &input, from)?
                        }
                        None => self.return_to_projects(from)?,
                    }
                }
                PendingAction::ConfirmProjectMove { root, target, from } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        self.start_project_transfer(root, target, false)?;
                    } else {
                        self.return_to_projects(from)?;
                    }
                }
                PendingAction::NewProject => {
                    self.handle_new_project_result(value)?;
                }
                PendingAction::DeleteProject { path, from } => {
                    // A confirmation when the project has no agent sessions,
                    // else a choice: with them, without them, or cancel.
                    let sessions = match (value.get::<bool>(), value.get::<usize>()) {
                        (Some(true), _) | (_, Some(1)) => Some(false),
                        (_, Some(0)) => Some(true),
                        _ => None,
                    };
                    match sessions {
                        Some(sessions) => self.handle_delete_project(&path, sessions, from)?,
                        None => self.return_to_projects(from)?,
                    }
                }
                PendingAction::DeleteBookmark {
                    path,
                    is_project,
                    group,
                    selected,
                } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        if is_project {
                            if let Some(ref mut proj) = self.state.project_bookmarks {
                                proj.remove_in_group(&path, group.as_deref());
                                let proj_dir = self.state.project_root.join(".termide");
                                if let Err(e) = proj.save_to_dir(&proj_dir) {
                                    self.state.set_error(
                                        termide_i18n::t()
                                            .bookmarks_save_project_failed_fmt(&e.to_string()),
                                    );
                                }
                            }
                        } else {
                            self.state
                                .bookmarks
                                .remove_in_group(&path, group.as_deref());
                            self.state.save_bookmarks();
                        }
                    }
                    self.reopen_bookmarks_menu(group, is_project, selected);
                }
                PendingAction::DeleteBookmarkGroup {
                    group,
                    is_project,
                    selected,
                } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        if is_project {
                            if let Some(ref mut proj) = self.state.project_bookmarks {
                                proj.remove_group(&group);
                                let proj_dir = self.state.project_root.join(".termide");
                                if let Err(e) = proj.save_to_dir(&proj_dir) {
                                    self.state.set_error(
                                        termide_i18n::t()
                                            .bookmarks_save_project_failed_fmt(&e.to_string()),
                                    );
                                }
                            }
                        } else {
                            self.state.bookmarks.remove_group(&group);
                            self.state.save_bookmarks();
                        }
                    }
                    self.reopen_bookmarks_menu(None, false, selected);
                }
                PendingAction::EditBookmark {
                    original_path,
                    original_group,
                    was_project,
                    selected,
                    ..
                } => {
                    use termide_modal::BookmarkAddResult;
                    let result_group = value
                        .get::<BookmarkAddResult>()
                        .and_then(|r| r.group.clone());
                    let result_is_project = value
                        .get::<BookmarkAddResult>()
                        .is_some_and(|r| r.is_project);
                    let result_path = value.get::<BookmarkAddResult>().map(|r| r.path.clone());
                    if let Some(err) = self.handle_edit_bookmark_result(
                        value,
                        &original_path,
                        original_group.as_deref(),
                        was_project,
                    )? {
                        self.show_bookmark_error(&err);
                    } else if let Some(path) = result_path {
                        let back = super::vault::BookmarkReturn {
                            group: result_group.clone(),
                            is_project: result_is_project,
                            selected,
                        };
                        if self.offer_bookmark_password_move(&path, back) {
                            return Ok(());
                        }
                    }
                    self.reopen_bookmarks_menu(result_group, result_is_project, selected);
                }
                PendingAction::RelinkProject { root, from } => {
                    match value.get::<std::path::PathBuf>().cloned() {
                        Some(target) => self.relink_project(root, target, from)?,
                        None => self.return_to_projects(from)?,
                    }
                }
                PendingAction::RelinkSessions { dir, cwd } => {
                    match value.get::<std::path::PathBuf>().cloned() {
                        Some(target) => self.relink_sessions(dir, cwd, target)?,
                        None => self.reopen_ai_menu(termide_state::AiSection::Sessions),
                    }
                }
                // Navigation actions are handled in key_handler, should not get here
                PendingAction::NextPanel | PendingAction::PrevPanel => {}
                // Git actions will open panels directly, should not get here
                PendingAction::OpenGitStatus | PendingAction::OpenGitLog => {}
                // Git file action from File Info modal
                PendingAction::GitFileAction {
                    file_path,
                    repo_path,
                    is_staged,
                } => {
                    self.handle_git_file_action(value, &file_path, &repo_path, is_staged)?;
                }
                // Git commit action
                PendingAction::GitCommit { repo_path } => {
                    self.handle_git_commit(value, &repo_path)?;
                }
                // Git revert file action (with confirmation)
                PendingAction::GitRevertFile {
                    file_path,
                    repo_path,
                    is_staged,
                } => {
                    self.handle_git_revert_file(value, &file_path, &repo_path, is_staged)?;
                }
                // Git revert all changes action (with confirmation)
                PendingAction::GitRevertAll { repo_path } => {
                    self.handle_git_revert_all(value, &repo_path)?;
                }
                // Switch active panel's working directory
                PendingAction::SwitchDirectory => {
                    self.handle_switch_directory(value)?;
                }
                PendingAction::ChangeAgentCwd { session, cwd } => {
                    self.handle_change_agent_cwd(value, session.as_deref(), &cwd)?;
                }
                // Add bookmark
                PendingAction::AddBookmark { selected, .. } => {
                    use termide_modal::BookmarkAddResult;
                    let result_group = value
                        .get::<BookmarkAddResult>()
                        .and_then(|r| r.group.clone());
                    let result_is_project = value
                        .get::<BookmarkAddResult>()
                        .is_some_and(|r| r.is_project);
                    let result_path = value.get::<BookmarkAddResult>().map(|r| r.path.clone());
                    if let Some(err) = self.handle_add_bookmark_result(value)? {
                        self.show_bookmark_error(&err);
                    } else if let Some(path) = result_path {
                        let back = super::vault::BookmarkReturn {
                            group: result_group.clone(),
                            is_project: result_is_project,
                            selected,
                        };
                        if self.offer_bookmark_password_move(&path, back) {
                            return Ok(());
                        }
                    }
                    self.reopen_bookmarks_menu(result_group, result_is_project, selected);
                }
                // Go to path/URL
                PendingAction::GoToPath { current_directory } => {
                    self.handle_goto_path(&current_directory, value)?;
                }
                // VFS message / connection-error recovery dialog. Plain "OK"
                // modals return id "ok" (ignored); the dead-session dialog
                // returns reconnect / go_local / close.
                PendingAction::VfsMessage => {}
                PendingAction::ConnectionLost { ticket } => {
                    self.handle_connection_lost_answer(ticket, value);
                }
                // Handle cancelled copy/move operation cleanup
                PendingAction::CancelCopyCleanup {
                    partial_path,
                    all_dest_paths,
                    is_directory,
                    batch_operation,
                } => {
                    self.handle_cancel_copy_cleanup(
                        partial_path,
                        all_dest_paths,
                        is_directory,
                        batch_operation,
                        value,
                    )?;
                }
                // Change file permissions (applied live via try_apply_permissions_live)
                PendingAction::ChangePermissions { .. } => {}
                // Follow symlink — navigate to target
                PendingAction::FollowSymlink { target_path } => {
                    self.handle_follow_symlink(value, &target_path)?;
                }
                // Handle conflict resolution for OperationManager operations
                PendingAction::ResolveOperationConflict { conflict, renamed } => {
                    self.handle_resolve_operation_conflict(conflict, renamed, value);
                }
                PendingAction::RenameOperationConflict { conflict } => {
                    self.handle_rename_operation_conflict(conflict, value);
                }
                // LSP rename symbol: user confirmed new name in the input modal
                PendingAction::LspRenameSymbol {
                    file_path,
                    line,
                    column,
                } => {
                    self.handle_lsp_rename_symbol(file_path, line, column, value)?;
                }
                // Command palette: user chose a command by index
                PendingAction::CommandPalette => {
                    self.handle_command_palette_result(value)?;
                }
                // Git stash push: create new stash with user message
                PendingAction::GitStashPush { repo_path } => {
                    self.handle_git_stash_push(repo_path, value)?;
                }
                // Git stash drop: drop stash after confirmation
                PendingAction::GitStashDrop { repo_path, index } => {
                    self.handle_git_stash_drop(repo_path, index, value)?;
                }
                // Git stash rename: change message
                PendingAction::GitStashRename { repo_path, index } => {
                    if let Some(new_message) = value.get::<String>() {
                        let new_message = new_message.trim();
                        if !new_message.is_empty() {
                            let new_message = new_message.to_string();
                            self.spawn_git_command(
                                &repo_path,
                                crate::state::GitJobKind::StashRename,
                                move |repo| termide_git::stash_rename(repo, index, &new_message),
                            );
                        }
                    }
                }
                // Git stash action: user chose from context menu (Pop/Apply/Drop/Diff)
                PendingAction::GitStashAction {
                    repo_path,
                    index,
                    ref_str,
                } => {
                    self.handle_git_stash_action(repo_path, index, ref_str, value)?;
                }
                PendingAction::CreateCommand => {
                    use termide_modal::CommandConfigResult;
                    if let Some(result) = value.get::<CommandConfigResult>() {
                        self.handle_command_config_result(result)?;
                    }
                    self.state.cache.commands_registry = None;
                    self.state.cache.hotkey_table = None;
                }
                PendingAction::EditCommand {
                    command_name,
                    is_project,
                    ..
                } => {
                    use termide_modal::CommandConfigResult;
                    if let Some(result) = value.get::<CommandConfigResult>() {
                        self.handle_edit_command_config_result(command_name, is_project, result)?;
                    }
                }
                PendingAction::ChooseDebugLaunch => {
                    self.handle_debug_choice(value)?;
                }
                PendingAction::DebugSetup => {
                    use termide_modal::CommandParamsResult;
                    if let Some(result) = value.get::<CommandParamsResult>() {
                        self.handle_debug_setup(&result.values)?;
                    }
                }
                PendingAction::PluginWindow { request } => {
                    self.answer_plugin_window(request, &value);
                }
                PendingAction::ConfirmProjectCommand { command } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        // The command as it was shown, not as the file may
                        // read by now.
                        self.approve_shown_command(&command);
                        self.start_command(command)?;
                    }
                }
                PendingAction::TrustLanguageWorkspace { lang, root } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        self.trust_language_workspace(&lang, &root);
                    }
                }
                PendingAction::ApproveProjectCommand { command } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        self.approve_shown_command(&command);
                    }
                }
                PendingAction::RunCommandWithParams { command } => {
                    use termide_modal::CommandParamsResult;
                    if let Some(result) = value.get::<CommandParamsResult>() {
                        self.run_command_with_params(&command, &result.values)?;
                    }
                }
                PendingAction::DeleteCommand {
                    command_name,
                    is_project,
                    ..
                } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        let config_dir = if is_project {
                            self.project_root.join(".termide")
                        } else {
                            termide_config::get_config_dir()
                                .unwrap_or_else(|_| std::path::PathBuf::from("."))
                        };
                        let mut metadata =
                            termide_config::commands::CommandsMetadata::load(&config_dir);
                        metadata.entries.remove(&command_name);
                        if let Err(e) = metadata.save(&config_dir) {
                            self.state.set_error(
                                termide_i18n::t()
                                    .settings_save_failed_fmt(&format!("commands.toml: {e}")),
                            );
                        }
                        self.state.cache.commands_registry = None;
                        self.state.cache.hotkey_table = None;
                        self.state.needs_redraw = true;
                    }
                }
                PendingAction::RenameCommand {
                    command_name,
                    is_project,
                    group,
                    selected,
                } => {
                    let mut taken = None;
                    if let Some(new_name) = value.get::<String>() {
                        let sanitized = termide_modal::sanitize_filename(new_name.trim());
                        if !sanitized.is_empty() && sanitized != command_name {
                            let config_dir = if is_project {
                                self.project_root.join(".termide")
                            } else {
                                termide_config::get_config_dir()
                                    .unwrap_or_else(|_| std::path::PathBuf::from("."))
                            };
                            let mut metadata =
                                termide_config::commands::CommandsMetadata::load(&config_dir);
                            if metadata.entries.contains_key(&sanitized) {
                                // Renaming onto another command would replace it.
                                taken = Some(sanitized);
                            } else if let Some(entry) = metadata.entries.remove(&command_name) {
                                metadata.entries.insert(sanitized, entry);
                                if let Err(e) = metadata.save(&config_dir) {
                                    self.state.set_error(
                                        termide_i18n::t().settings_save_failed_fmt(&format!(
                                            "commands.toml: {e}"
                                        )),
                                    );
                                }
                            }
                            self.state.cache.commands_registry = None;
                            self.state.cache.hotkey_table = None;
                        }
                    }
                    match taken {
                        Some(name) => {
                            self.show_error_modal(termide_i18n::t().command_name_taken_fmt(&name))
                        }
                        None => self.reopen_commands_menu(group, selected),
                    }
                }
                PendingAction::AiCreate {
                    section,
                    scope_global,
                } => {
                    if let Some(name) = value.get::<String>() {
                        self.ai_create_item(section, scope_global, name)?;
                    }
                }
                PendingAction::AiDelete { section, path } => {
                    if value.get::<bool>().copied().unwrap_or(false) {
                        self.ai_delete_item(section, &path)?;
                        self.reopen_ai_menu(section);
                    }
                }
                PendingAction::AiRename { section, path } => {
                    if let Some(new_name) = value.get::<String>() {
                        self.ai_rename_item(section, &path, new_name)?;
                    }
                    self.reopen_ai_menu(section);
                }
                PendingAction::RenameBookmark {
                    path,
                    group,
                    is_project,
                    selected,
                } => {
                    if let Some(new_name) = value.get::<String>() {
                        if !new_name.is_empty() {
                            let config = if is_project {
                                self.state.project_bookmarks.as_mut()
                            } else {
                                Some(&mut self.state.bookmarks)
                            };
                            if let Some(config) = config {
                                if let Some(bm) = config.find_mut(&path) {
                                    bm.description = Some(new_name.clone());
                                }
                                if let Err(e) = config.save() {
                                    self.state.set_error(
                                        termide_i18n::t().bookmarks_save_failed_fmt(&e.to_string()),
                                    );
                                }
                            }
                        }
                    }
                    self.reopen_bookmarks_menu(group, is_project, selected);
                }
                PendingAction::DbFilter => {
                    use termide_modal::DbFilterResult;
                    if let Some(result) = value.get::<DbFilterResult>() {
                        if let Some(panel) = self.layout_manager.active_panel_mut() {
                            if let Some(db) = panel.downcast_mut::<termide_panel_db::DbPanel>() {
                                db.apply_filter_result(result.clone());
                            }
                        }
                    }
                }
                PendingAction::DbRowEdit {
                    row,
                    tsv,
                    json,
                    insert,
                } => {
                    use termide_modal::DbRowEditResult;
                    if let Some(result) = value.get::<DbRowEditResult>() {
                        // A copy button reports itself instead of changes; the
                        // formats travelled with the action so no call back into
                        // the panel is needed.
                        if let Some(id) = result.copy.as_deref() {
                            let text = match id {
                                "json" => Some(json),
                                "insert" => Some(insert),
                                "tsv" => Some(tsv),
                                _ => None,
                            };
                            if let Some(text) = text {
                                if let Err(e) = termide_clipboard::copy(&text) {
                                    log::error!("Failed to copy to clipboard: {}", e);
                                } else {
                                    self.state
                                        .set_info(termide_i18n::t().db_copied().to_string());
                                }
                            }
                        } else if let Some(panel) = self.layout_manager.active_panel_mut() {
                            if let Some(db) = panel.downcast_mut::<termide_panel_db::DbPanel>() {
                                db.apply_row_edit(row, result.clone());
                            }
                        }
                    }
                }
                PendingAction::DbConnectionError => {
                    use termide_modal::InfoActionResult;
                    if let Some(InfoActionResult::Action(id)) = value.get::<InfoActionResult>() {
                        match id.as_str() {
                            "reconnect" => {
                                if let Some(panel) = self.layout_manager.active_panel_mut() {
                                    if let Some(db) =
                                        panel.downcast_mut::<termide_panel_db::DbPanel>()
                                    {
                                        db.reconnect();
                                    }
                                }
                            }
                            "close" => self.close_panel_at_index(),
                            _ => {}
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// The task key of a content-search replace: one runs at a time.
const CONTENT_REPLACE_TASK: &str = "content-replace";

impl App {
    /// Replace `replace_with` in the files selected in the active file
    /// manager's content search, on a worker: thousands of files rewritten
    /// froze the window. The search closes at once, its results about to be
    /// stale; a report says what was done when the worker is. A second
    /// replace while one runs is refused, not queued.
    fn start_content_replace(&mut self, replace_with: &str) {
        let t = termide_i18n::t();
        if self.task_running(CONTENT_REPLACE_TASK) {
            let lines = vec![(String::new(), t.replace_already_running().to_string())];
            let modal = termide_modal::InfoModal::new(t.find_bar_replace(), lines);
            self.state
                .show_message_modal(termide_modal::ActiveModal::Info(Box::new(modal)));
            return;
        }
        let Some(fm) = self.active_file_manager_mut() else {
            return;
        };
        let plan = fm.content_replace_plan(replace_with);
        fm.close_file_search();
        let Some(plan) = plan else {
            return;
        };
        self.spawn_task(
            Some(CONTENT_REPLACE_TASK),
            t.busy_replacing(),
            move || plan.run(),
            |app, outcome| app.report_content_replace(outcome),
        );
    }

    /// What a content-search replace did, in a report that waits behind an
    /// open question.
    fn report_content_replace(&mut self, outcome: termide_panel_file_manager::ReplaceOutcome) {
        let t = termide_i18n::t();
        let mut lines = vec![(
            String::new(),
            t.replace_done_fmt(outcome.occurrences, outcome.files),
        )];
        if let Some((path, error)) = outcome.failed.first() {
            lines.push((
                String::new(),
                t.replace_failed_fmt(outcome.failed.len(), &path.display().to_string(), error),
            ));
        }
        let modal = termide_modal::InfoModal::new(t.replace_done_title(), lines);
        self.state
            .show_message_modal(termide_modal::ActiveModal::Info(Box::new(modal)));
    }
}

/// Whether a modal answer accepts quitting.
///
/// Quit asks behind a `ConfirmModal`, which answers with a `bool`. Any other
/// value means the answer did not come from that confirmation — an
/// `InfoModal` reports `()` — and quitting on it would end the application
/// on a keystroke that only dismissed a message.
fn quit_is_confirmed(value: &termide_modal::ModalOutput) -> bool {
    value.get::<bool>().copied().unwrap_or(false)
}

/// Give a paste to the open modal, if any. An open modal takes the paste
/// even when it has no field to put it in: the panel beneath it is not the
/// one the user is typing in, so the paste must never reach it.
fn paste_into_modal(modal: Option<&mut termide_modal::ActiveModal>, text: &str) -> bool {
    match modal {
        Some(modal) => {
            modal.handle_paste(text);
            true
        }
        None => false,
    }
}

/// A conflict question closed without an answer (Esc, the close button)
/// stands for Cancel. Left pending, a batch came straight back to the same
/// question, and a copy worker waiting on the answer waited forever.
fn conflict_dismissal_as_cancel(
    modal: &ActiveModal,
    result: ModalResult<termide_modal::ModalOutput>,
) -> ModalResult<termide_modal::ModalOutput> {
    use termide_modal::{ConflictResolution, ModalPayload};
    match result {
        ModalResult::Cancelled if matches!(modal, ActiveModal::Conflict(_)) => {
            ModalResult::Confirmed(ConflictResolution::Cancel.wrap())
        }
        other => other,
    }
}

/// The host-key answer a dialog result stands for: the button pressed, and
/// Cancel for anything else.
fn host_key_answer(
    value: &termide_modal::ModalOutput,
) -> termide_panel_file_manager::HostKeyAnswer {
    use termide_panel_file_manager::HostKeyAnswer;
    match value.get::<termide_modal::InfoActionResult>() {
        Some(termide_modal::InfoActionResult::Action(id)) => HostKeyAnswer::from_action(id),
        _ => HostKeyAnswer::Cancel,
    }
}

/// A dialog closed without an answer: for the host-key question, its key
/// and the answer that stands for (Cancel, as the preselected button);
/// `None` for any other action.
fn dismissed_host_key(
    action: &termide_state::PendingAction,
) -> Option<(&str, &str, termide_panel_file_manager::HostKeyAnswer)> {
    match action {
        termide_state::PendingAction::HostKey { url, fingerprint } => Some((
            url,
            fingerprint,
            termide_panel_file_manager::HostKeyAnswer::Cancel,
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{dismissed_host_key, host_key_answer, paste_into_modal, quit_is_confirmed};
    use termide_modal::{ActiveModal, ConfirmModal, ModalPayload};

    #[test]
    fn an_open_modal_swallows_a_paste_it_has_no_field_for() {
        let mut modal = ActiveModal::Confirm(Box::new(ConfirmModal::new("Delete", "Sure?")));
        assert!(!modal.handle_paste("rm -rf"));
        assert!(paste_into_modal(Some(&mut modal), "rm -rf"));
    }

    #[test]
    fn without_a_modal_a_paste_goes_to_the_panel() {
        assert!(!paste_into_modal(None, "text"));
    }

    /// Esc on the unknown-host-key dialog answers Cancel, as the button
    /// does: the file manager used to keep waiting on the key until its next
    /// connect attempt, and the stale action stayed pending.
    #[test]
    fn a_dismissed_host_key_dialog_answers_cancel() {
        use termide_panel_file_manager::HostKeyAnswer;
        use termide_state::PendingAction;
        let action = PendingAction::HostKey {
            url: "sftp://example.com:2222/".to_string(),
            fingerprint: "SHA256:abc".to_string(),
        };
        let (url, fingerprint, answer) = dismissed_host_key(&action).unwrap();
        assert_eq!(url, "sftp://example.com:2222/");
        assert_eq!(fingerprint, "SHA256:abc");
        assert_eq!(answer, HostKeyAnswer::Cancel);
        assert_eq!(answer, host_key_answer(&().wrap()));

        // Other actions are left alone.
        assert!(dismissed_host_key(&PendingAction::QuitApplication).is_none());
    }

    #[test]
    fn host_key_buttons_give_their_answers() {
        use termide_modal::InfoActionResult;
        use termide_panel_file_manager::HostKeyAnswer;
        let pressed = |id: &str| host_key_answer(&InfoActionResult::Action(id.to_string()).wrap());
        assert_eq!(pressed(HostKeyAnswer::REMEMBER), HostKeyAnswer::Remember);
        assert_eq!(pressed(HostKeyAnswer::ONCE), HostKeyAnswer::Once);
        assert_eq!(pressed(HostKeyAnswer::CANCEL), HostKeyAnswer::Cancel);
    }

    /// Esc on a conflict question answers Cancel; other modals' dismissals
    /// stay dismissals.
    #[test]
    fn a_dismissed_conflict_question_answers_cancel() {
        use super::conflict_dismissal_as_cancel;
        use termide_modal::{ConflictModal, ConflictResolution, ModalResult};
        let conflict = ActiveModal::Conflict(Box::new(ConflictModal::new(
            std::path::Path::new("/src/a.txt"),
            std::path::Path::new("/dst/a.txt"),
            2,
        )));
        match conflict_dismissal_as_cancel(&conflict, ModalResult::Cancelled) {
            ModalResult::Confirmed(value) => {
                assert_eq!(
                    value.get::<ConflictResolution>(),
                    Some(&ConflictResolution::Cancel)
                );
            }
            ModalResult::Cancelled => panic!("Esc must answer the conflict"),
        }
        let confirm = ActiveModal::Confirm(Box::new(ConfirmModal::new("Delete", "Sure?")));
        assert!(matches!(
            conflict_dismissal_as_cancel(&confirm, ModalResult::Cancelled),
            ModalResult::Cancelled
        ));
    }

    #[test]
    fn only_an_accepted_confirmation_quits() {
        assert!(quit_is_confirmed(&true.wrap()));
        assert!(!quit_is_confirmed(&false.wrap()));
    }

    /// The report of a finished command is an `InfoModal`, whose Enter
    /// answers `()`. It must not be read as consent to quit: a quit refused
    /// earlier used to stay pending, and the next modal's Enter ran it.
    #[test]
    fn a_message_modal_answering_nothing_does_not_quit() {
        assert!(!quit_is_confirmed(&().wrap()));
        assert!(!quit_is_confirmed(&String::from("yes").wrap()));
    }
}
