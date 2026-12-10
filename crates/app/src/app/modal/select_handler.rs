//! Select modal result handling.

// Note: PanelExt is used for editor-specific operations (go_to_line, save, replace).

use anyhow::Result;
use std::path::PathBuf;

use super::super::App;
use crate::state::{ActiveModal, PendingAction};
use crate::PanelExt;
use std::sync::Arc;
use termide_i18n as i18n;

impl App {
    /// Force-save the active editor and handle the remote-upload / close flow.
    ///
    /// Returns `true` if the helper took ownership of the close flow (either
    /// because an error was shown or an async upload was queued — in both
    /// cases the caller should return immediately). Returns `false` for a
    /// successful local save where the caller should proceed to close the
    /// panel synchronously.
    fn force_save_active_editor(&mut self) -> Result<bool> {
        let editor_file_path = self
            .layout_manager
            .active_panel()
            .and_then(|p| p.downcast_ref::<termide_panel_editor::Editor>())
            .and_then(|e| e.file_path().map(|p| p.to_path_buf()));

        let upload_info = {
            let mut result = None;
            if let Some(panel) = self.layout_manager.active_panel_mut() {
                if let Some(editor) = panel.as_editor_mut() {
                    match editor.force_save() {
                        Err(e) => {
                            log::error!("Force save error: {}", e);
                            let t = i18n::t();
                            self.show_error_modal(t.status_error_save(&e.to_string()));
                            return Ok(true); // Error shown; caller returns.
                        }
                        Ok(Some(info)) => {
                            result = Some(info);
                        }
                        Ok(None) => {}
                    }
                }
            }
            result
        };

        if let Some((temp_path, remote_path, vfs_manager)) = upload_info {
            // Remote file — queue async upload; panel closes when upload completes.
            self.queue_remote_editor_upload(temp_path, remote_path, vfs_manager, editor_file_path);
            return Ok(true);
        }

        Ok(false) // Local save succeeded; caller should close the panel synchronously.
    }

    /// Upload the editor's saved local copy to the remote path via
    /// `OperationManager`. If `close_after` is `Some(path)`, the editor panel
    /// with that file path will close once the upload completes (handled in
    /// the operation manager event loop).
    ///
    /// Sets the editor's "uploading" flag (spinner in header) at once. When
    /// the server's time of the file is on record, the upload waits for a
    /// look at the server, polled on the tick, which asks before
    /// overwriting a version changed there meanwhile. A save of an editor
    /// whose earlier save is still being checked joins that check.
    pub(in crate::app) fn queue_remote_editor_upload(
        &mut self,
        temp_path: std::path::PathBuf,
        remote_path: termide_vfs::VfsPath,
        vfs_manager: Arc<termide_vfs::VfsManager>,
        close_after: Option<std::path::PathBuf>,
    ) {
        if self
            .state
            .remote_stats
            .join_save(&temp_path, close_after.clone())
        {
            log::debug!("A save joined the check of the one before it");
            return;
        }
        self.set_editor_uploading(&temp_path, true);
        self.state.needs_redraw = true;

        let has_base = self
            .editor_with_path_mut(&temp_path)
            .is_some_and(|editor| editor.remote_mtime().is_some());
        if !has_base {
            // Nothing to compare against: a file gone from the server, or
            // one whose time it never told, is written anew.
            self.start_editor_upload(temp_path, remote_path, vfs_manager, close_after);
            return;
        }
        let upload = crate::remote_stats::SaveUpload {
            temp_path: temp_path.clone(),
            remote_path,
            vfs_manager,
            close_after,
        };
        // Behind the read of the last upload's time, this check starts once
        // that is recorded (`check_remote_stats`).
        let stat = if self.state.remote_stats.has_editor(&temp_path) {
            None
        } else {
            self.editor_with_path_mut(&temp_path)
                .and_then(|editor| editor.start_server_stat())
        };
        self.state.remote_stats.push(
            temp_path,
            crate::remote_stats::StatThen::Upload(upload),
            || stat,
        );
    }

    /// Start the upload of an editor's save, its check done: tracks it in
    /// the Operations panel, and shows an error modal when it cannot start.
    pub(in crate::app) fn start_editor_upload(
        &mut self,
        temp_path: std::path::PathBuf,
        remote_path: termide_vfs::VfsPath,
        vfs_manager: Arc<termide_vfs::VfsManager>,
        close_after: Option<std::path::PathBuf>,
    ) {
        let total_bytes = std::fs::metadata(&temp_path).map(|m| m.len()).unwrap_or(0);
        let source_display = temp_path.display().to_string();
        let editor_path = temp_path.clone();
        let request = termide_file_ops::OperationRequest::upload(temp_path, remote_path.clone());

        match self.state.start_operation_now(request, vfs_manager) {
            Ok(operation_id) => {
                log::info!("Started editor upload operation {}", operation_id);
                self.state.track_operation(
                    operation_id,
                    crate::state::TrackedOperation {
                        op_type: crate::state::OperationType::CopyUpload,
                        source: source_display,
                        dest: remote_path.to_url_string(),
                        total_files: 1,
                        total_bytes,
                    },
                );
                self.state.editor_uploads.push(crate::state::EditorUpload {
                    operation_id,
                    close_after: close_after.is_some(),
                    editor_path: close_after.unwrap_or(editor_path),
                });
            }
            Err(e) => {
                log::error!("Failed to start upload: {}", e);
                self.show_error_modal(termide_i18n::t().op_upload_failed_fmt(&e.to_string()));
                self.set_editor_uploading(&editor_path, false);
            }
        }
    }

    /// Handle editor closure with saving
    pub(in crate::app) fn handle_close_editor_with_save(
        &mut self,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        // Store info needed for LSP notification (before mutable borrow)
        let mut lsp_info: Option<(String, PathBuf)> = None;

        if let Some(&selected) = value.get::<usize>() {
            // The binary hex editor reuses this Save / Don't save / Cancel
            // dialog; handle it up-front (its save path differs from the editor).
            if self.layout_manager.active_panel().map(|p| p.name()) == Some("binary") {
                match selected {
                    0 => {
                        if let Some(bin) = self
                            .layout_manager
                            .active_panel_mut()
                            .and_then(|p| p.downcast_mut::<termide_panel_binary::BinaryPanel>())
                        {
                            if let Err(e) = bin.save() {
                                self.show_error_modal(
                                    termide_i18n::t().status_error_save(&e.to_string()),
                                );
                                return Ok(());
                            }
                        }
                        self.close_panel_at_index();
                    }
                    1 => self.close_panel_at_index(),
                    _ => {}
                }
                return Ok(());
            }
            match selected {
                0 => {
                    // Save and close
                    // Capture editor file path before mutable borrow for save
                    let editor_file_path = self
                        .layout_manager
                        .active_panel()
                        .and_then(|p| p.downcast_ref::<termide_panel_editor::Editor>())
                        .and_then(|e| e.file_path().map(|p| p.to_path_buf()));

                    if let Some(panel) = self.layout_manager.active_panel_mut() {
                        if let Some(editor) = panel.as_editor_mut() {
                            // Try to save
                            if editor.has_file_path() {
                                // File already has path - just save
                                let t = i18n::t();

                                match editor.save() {
                                    Err(e) => {
                                        log::error!("Save error: {}", e);
                                        self.show_error_modal(t.status_error_save(&e.to_string()));
                                        return Ok(());
                                    }
                                    Ok(Some((temp_path, remote_path, vfs_manager))) => {
                                        // Remote file — queue async upload; panel closes in the
                                        // operation-manager event loop when upload completes.
                                        self.queue_remote_editor_upload(
                                            temp_path,
                                            remote_path,
                                            vfs_manager,
                                            editor_file_path,
                                        );
                                        return Ok(());
                                    }
                                    Ok(None) => {
                                        // Local file - saved synchronously
                                    }
                                }

                                // Collect LSP info for didSave notification
                                if let Some(lang) = editor.lsp_language() {
                                    if let Some(path) = editor.file_path() {
                                        lsp_info = Some((lang.to_string(), path.to_path_buf()));
                                    }
                                }
                            } else {
                                // Unnamed file - need to request name
                                let t = i18n::t();
                                let modal =
                                    termide_modal::InputModal::new(t.modal_save_as_title(), "");
                                let current_dir =
                                    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
                                let action = PendingAction::SaveFileAs {
                                    directory: current_dir,
                                };
                                self.state.set_pending_action(
                                    action,
                                    ActiveModal::Input(Box::new(modal)),
                                );
                                // After saving file will remain open, need to close separately
                                // This is simplification, but for full implementation need more complex PendingAction
                                return Ok(());
                            }
                        }
                    }
                    // Close panel after saving
                    self.close_panel_at_index();
                }
                1 => {
                    // Close without saving: the breakpoints the dropped
                    // edits moved go back to their lines on disk.
                    if let Some(editor) = self
                        .layout_manager
                        .active_panel_mut()
                        .and_then(|p| p.as_editor_mut())
                    {
                        editor.discard_breakpoint_edits();
                    }
                    self.close_panel_at_index();
                }
                _ => {
                    // Cancel - do nothing
                }
            }
        }

        // Send LSP didSave notification (triggers full analysis for semantic errors)
        if let Some((lang, file_path)) = lsp_info {
            if let Some(ref lsp_manager) = self.state.lsp_manager {
                lsp_manager.did_save(&lang, &file_path, None);
            }
        }

        Ok(())
    }

    /// Handle editor closure with external changes (file changed on disk)
    pub(in crate::app) fn handle_close_editor_external(
        &mut self,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        if let Some(&selected) = value.get::<usize>() {
            match selected {
                0 => {
                    // Overwrite disk with current content
                    if self.force_save_active_editor()? {
                        return Ok(());
                    }
                    self.close_panel_at_index();
                }
                1 => {
                    // Keep disk version (just close)
                    self.close_panel_at_index();
                }
                2 => {
                    // Reload into editor (don't close)
                    if let Some(panel) = self.layout_manager.active_panel_mut() {
                        if let Some(editor) = panel.as_editor_mut() {
                            let t = i18n::t();
                            if let Err(e) = editor.reload_from_disk() {
                                log::error!("Reload error: {}", e);
                                self.show_error_modal(t.status_error_reload(&e.to_string()));
                            } else {
                                self.state.set_info(t.status_file_reloaded().to_string());
                            }
                        }
                    }
                    // Don't close - user wants to continue editing
                }
                _ => {
                    // Cancel - do nothing
                }
            }
        }
        Ok(())
    }

    /// Handle editor closure with conflict (local + external changes)
    pub(in crate::app) fn handle_close_editor_conflict(
        &mut self,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        if let Some(&selected) = value.get::<usize>() {
            match selected {
                0 => {
                    // Overwrite disk with my changes
                    if self.force_save_active_editor()? {
                        return Ok(());
                    }
                    self.close_panel_at_index();
                }
                1 => {
                    // Reload from disk (discard local changes)
                    if let Some(panel) = self.layout_manager.active_panel_mut() {
                        if let Some(editor) = panel.as_editor_mut() {
                            let t = i18n::t();
                            if let Err(e) = editor.reload_from_disk() {
                                log::error!("Reload error: {}", e);
                                self.show_error_modal(t.status_error_reload(&e.to_string()));
                                return Ok(());
                            }
                        }
                    }
                    self.close_panel_at_index();
                }
                _ => {
                    // Cancel - do nothing
                }
            }
        }
        Ok(())
    }

    /// Handle cancelled copy/move operation cleanup
    ///
    /// For directory copy (is_directory=true):
    /// - partial_path = the file that was being copied when cancelled
    /// - all_dest_paths[0] = the destination directory
    /// - Options: Delete partial (file only), Delete all (entire dir), Keep all
    ///
    /// For file copy (is_directory=false):
    /// - partial_path = the partial file
    /// - all_dest_paths = previously completed files (empty for single file)
    /// - Options: see `cancel_copy_buttons`
    pub(in crate::app) fn handle_cancel_copy_cleanup(
        &mut self,
        partial_path: PathBuf,
        all_dest_paths: Vec<PathBuf>,
        is_directory: bool,
        _batch_operation: Option<Box<termide_state::BatchOperation>>,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        // ChoiceModal returns usize (button index)
        if let Some(&selected) = value.get::<usize>() {
            if is_directory {
                // Directory copy cancellation - always 3 options:
                // 0 = Keep all (keep everything as is)
                // 1 = Delete partial (only the interrupted file)
                // 2 = Delete all (entire destination directory)
                match selected {
                    1 => {
                        // Delete only the interrupted file
                        if partial_path.exists() {
                            if let Err(e) = std::fs::remove_file(&partial_path) {
                                self.show_error_modal(
                                    termide_i18n::t().status_delete_failed(&e.to_string()),
                                );
                            } else {
                                self.state
                                    .set_info(termide_i18n::t().op_partial_deleted().to_string());
                            }
                        }
                    }
                    2 => {
                        // Delete entire destination directory
                        if let Some(dest_dir) = all_dest_paths.first() {
                            if dest_dir.exists() {
                                if let Err(e) = std::fs::remove_dir_all(dest_dir) {
                                    self.show_error_modal(
                                        termide_i18n::t().status_delete_failed(&e.to_string()),
                                    );
                                } else {
                                    self.state.set_info(
                                        termide_i18n::t().op_directory_deleted().to_string(),
                                    );
                                }
                            }
                        }
                    }
                    _ => {
                        // Keep all (0 or any other)
                    }
                }
            } else {
                match cancel_copy_deletes(selected, !all_dest_paths.is_empty()) {
                    true => {
                        // Delete all copied files
                        let mut deleted = 0;
                        let mut errors = 0;

                        // Delete partial file first
                        if partial_path.exists() {
                            if std::fs::remove_file(&partial_path).is_ok() {
                                deleted += 1;
                            } else {
                                errors += 1;
                            }
                        }

                        // Delete all completed files
                        for dest in &all_dest_paths {
                            if dest.exists() {
                                let result = if dest.is_dir() {
                                    std::fs::remove_dir_all(dest)
                                } else {
                                    std::fs::remove_file(dest)
                                };
                                if result.is_ok() {
                                    deleted += 1;
                                } else {
                                    errors += 1;
                                }
                            }
                        }

                        if errors > 0 {
                            self.show_error_modal(
                                termide_i18n::t().op_deleted_items_errors_fmt(deleted, errors),
                            );
                        } else {
                            self.state
                                .set_info(termide_i18n::t().op_deleted_items_fmt(deleted));
                        }
                    }
                    false => {
                        // Keep everything
                    }
                }
            }
        }

        // Refresh file manager panels to show changes
        if let Some(parent) = partial_path.parent() {
            self.refresh_fm_panels(parent);
        }
        for dest in &all_dest_paths {
            if let Some(parent) = dest.parent() {
                self.refresh_fm_panels(parent);
            }
        }

        Ok(())
    }
}

/// The buttons of the modal shown when a batch file copy is cancelled:
/// "Delete copied" and "Keep copied" when something was copied, only "OK"
/// when nothing was. `cancel_copy_deletes` reads the choice back.
pub(in crate::app) fn cancel_copy_buttons(has_completed: bool) -> Vec<String> {
    let t = i18n::t();
    if has_completed {
        vec![
            t.op_delete_copied().to_string(),
            t.op_keep_copied().to_string(),
        ]
    } else {
        vec![t.ui_ok().to_string()]
    }
}

/// Whether the button `selected` of `cancel_copy_buttons` deletes what was copied.
fn cancel_copy_deletes(selected: usize, has_completed: bool) -> bool {
    has_completed && selected == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_delete_copied_button_deletes_what_was_copied() {
        let t = i18n::t();
        for (i, label) in cancel_copy_buttons(true).iter().enumerate() {
            assert_eq!(
                cancel_copy_deletes(i, true),
                label == t.op_delete_copied(),
                "button {i} ({label})"
            );
        }
        assert!(!cancel_copy_deletes(0, false), "OK deletes nothing");
    }
}
