//! Operation manager event handler.
//!
//! Handles events from the unified operation manager for file operations.

use termide_file_ops::{
    OperationEvent, OperationId, OperationPath, OperationPhase, OperationProgress, OperationResult,
};
use termide_panel_editor::{Editor, FileState};

use crate::state::{
    ActiveModal, BatchOperation, EditorUpload, OperationType, PendingAction, PendingBatchUpload,
    PendingEditorDownload, RemoteDelete, RemoteDeleteKind,
};
use crate::PanelExt;

use super::App;

/// Whether the `editor` of a "save and close" can go now that its upload is
/// done: text typed during the upload, or a later save still `uploading_again`
/// that may fail, is only in it.
fn nothing_left_to_save(editor: &Editor, uploading_again: bool) -> bool {
    !uploading_again && !editor.buffer_is_modified()
}

impl App {
    /// Finish the remote deletes that ended: report the sources of moves
    /// from a remote that could not be deleted there (the move then only
    /// copied, and the user must know it), and re-list file managers once a
    /// cancelled upload's partial file is gone.
    pub(super) fn check_remote_move_deletes(&mut self) {
        if self.state.remote_move_deletes.is_empty() {
            return;
        }
        let mut failed = Vec::new();
        let mut cleaned_up = false;
        self.state.remote_move_deletes.retain(|delete| {
            let Some(result) = delete.op.poll() else {
                return true;
            };
            let path = &delete.path;
            match (delete.kind, result) {
                (RemoteDeleteKind::MoveSource, Ok(())) => {}
                (RemoteDeleteKind::MoveSource, Err(error)) => {
                    log::error!("Failed to delete remote source {path} after move: {error}");
                    failed.push(format!("{path}: {error}"));
                }
                (RemoteDeleteKind::CancelledUpload, result) => {
                    // A failure is usually "not found": the cancel came
                    // before any byte reached the server. Not worth a modal.
                    match result {
                        Ok(()) => log::info!(
                            "Cleaned up cancelled-upload partial: {}",
                            path.log_safe_key()
                        ),
                        Err(e) => {
                            log::info!("Partial cleanup for {} skipped: {}", path.log_safe_key(), e)
                        }
                    }
                    cleaned_up = true;
                }
            }
            false
        });
        if cleaned_up {
            // A panel showing the parent would list the partial until Ctrl+R.
            for panel in self.layout_manager.iter_all_panels_mut() {
                if let Some(fm) = panel.as_file_manager_mut() {
                    let _ = fm.load_directory();
                }
            }
            self.state.needs_redraw = true;
        }
        for error in failed {
            self.state.needs_redraw = true;
            self.show_error_modal(termide_i18n::t().op_move_source_not_deleted_fmt(&error));
        }
    }

    /// Give a batch the size of its local sources once the walk adding it
    /// up is done; its sub-operations' own totals only ever raise it.
    pub(super) fn check_batch_size_scan(&mut self) {
        let Some(scan) = &self.state.batch.size_scan else {
            return;
        };
        let Some(total) = scan.poll() else {
            return;
        };
        let batch_id = scan.batch_id;
        self.state.batch.size_scan = None;
        if let Some(op) = self.state.active_operations.get_mut(&batch_id) {
            if total > op.progress.total_bytes {
                op.progress.total_bytes = total;
                self.state.needs_redraw = true;
            }
        }
    }

    /// Poll the unified operation manager for events.
    pub(super) fn poll_operation_manager(&mut self) {
        let mut should_refresh_file_managers = false;
        for event in self.state.poll_operations() {
            match event {
                // Redraw so the Operations panel shows the change.
                OperationEvent::Started(_)
                | OperationEvent::Paused(_)
                | OperationEvent::Resumed(_) => {
                    self.state.needs_redraw = true;
                }
                OperationEvent::Progress(id, progress) => {
                    self.on_operation_progress(id, &progress);
                    self.state.needs_redraw = true;
                }
                OperationEvent::Completed(id, result) => {
                    should_refresh_file_managers |= self.on_operation_completed(id, result);
                }
                OperationEvent::ConflictDetected(id, conflict_info) => {
                    self.ask_worker_conflict(
                        termide_state::WorkerConflict {
                            operation_id: id,
                            source: local_path(&conflict_info.source),
                            destination: local_path(&conflict_info.destination),
                            remaining_items: conflict_info.remaining_items,
                        },
                        None,
                    );
                }
            }
        }

        // Refresh file managers after successful operations
        if should_refresh_file_managers {
            for panel in self.layout_manager.iter_all_panels_mut() {
                if let Some(fm) = panel.as_file_manager_mut() {
                    fm.clear_selection();
                    let _ = fm.load_directory();
                }
            }
        }
    }

    /// Show an operation's progress on its card, or on its batch's.
    fn on_operation_progress(&mut self, id: OperationId, progress: &OperationProgress) {
        // Resolve to batch tracking ID if this is a sub-operation
        let is_sub_operation = self.state.batch.sub_operation_id == Some(id);
        let tracking_id = if is_sub_operation {
            self.state.batch.tracking_id.unwrap_or(id)
        } else {
            id
        };
        let is_batch = is_sub_operation && self.state.batch.tracking_id.is_some();
        let Some(op) = self.state.active_operations.get_mut(&tracking_id) else {
            return;
        };
        if is_batch {
            // For batch: add offset from previously completed sub-ops
            // so bytes don't reset to 0 when a new sub-op starts.
            op.progress.bytes_transferred = op.batch_bytes_offset + progress.bytes_transferred;
            // Track current sub-op's total for offset shift on completion
            op.batch_current_file_total = progress.total_bytes;
            // Update total_bytes only if the accumulated value is larger
            let accumulated_total = op.batch_bytes_offset + progress.total_bytes;
            op.progress.total_bytes = op.progress.total_bytes.max(accumulated_total);
            // Update file counts only when the sub-op reports larger
            // values (e.g., folder scanning discovered many files).
            op.progress.total_files = op.progress.total_files.max(progress.total_files);
            op.progress.files_completed = op.progress.files_completed.max(progress.files_completed);
        } else {
            op.progress.bytes_transferred = progress.bytes_transferred;
            op.progress.total_bytes = progress.total_bytes;
            op.progress.files_completed = progress.files_completed;
            if progress.total_files > 0 {
                op.progress.total_files = progress.total_files;
            }
        }
        // Use accumulated bytes for speed tracking so it doesn't
        // reset between batch sub-operations.
        op.speed_tracker.update(op.progress.bytes_transferred);
        op.is_scanning = matches!(progress.phase, OperationPhase::Scanning);

        // Update op_type for cross-protocol (remote→remote) transfers
        // based on current phase reported by CrossProtocolWorker
        if let Some(item) = &progress.current_item {
            let is_move = matches!(
                op.op_type,
                OperationType::MoveUpload | OperationType::MoveDownload
            );
            if item.starts_with("Downloading") {
                op.op_type = if is_move {
                    OperationType::MoveDownload
                } else {
                    OperationType::CopyDownload
                };
            } else if item.starts_with("Uploading") {
                op.op_type = if is_move {
                    OperationType::MoveUpload
                } else {
                    OperationType::CopyUpload
                };
            }
        }
    }

    /// Settle what waited on operation `id`, which ended with `result`;
    /// true when the file managers should list their directories again.
    fn on_operation_completed(&mut self, id: OperationId, result: OperationResult) -> bool {
        // A project's own: handled whole, ahead of the batch
        // bookkeeping below, which would take it for one of its.
        if self.complete_project_transfer(id, &result) {
            self.state.needs_redraw = true;
            return true;
        }
        // What waits on an operation is settled by that operation alone,
        // never by another one ending first: a batch by its current step, a
        // batch upload by its current file, an editor's save by its upload.
        let is_batch_step = self.state.batch.sub_operation_id == Some(id);
        let waits = Waits {
            is_batch_step,
            has_batch: is_batch_step
                && matches!(
                    self.state.pending_action,
                    Some(PendingAction::ContinueBatchOperation { .. })
                ),
            is_upload_step: self
                .state
                .batch
                .pending_upload
                .as_ref()
                .is_some_and(|upload| upload.operation_id == Some(id)),
            editor_upload: self
                .state
                .editor_uploads
                .iter()
                .position(|upload| upload.operation_id == id)
                .map(|i| self.state.editor_uploads.remove(i)),
        };

        let refresh = match result {
            OperationResult::Success | OperationResult::SuccessWithPath(_) => {
                self.on_operation_succeeded(id, waits)
            }
            OperationResult::PartialSuccess {
                completed,
                skipped,
                failed,
                ..
            } => {
                if waits.has_batch {
                    self.continue_batch(|operation| {
                        // Track what this copy created for cancel cleanup
                        if completed > 0 {
                            operation.record_item_destination();
                        }
                        for _ in 0..completed {
                            operation.increment_success();
                        }
                        for _ in 0..skipped {
                            operation.increment_skipped();
                        }
                        for _ in 0..failed {
                            operation.increment_error();
                        }
                    });
                } else if skipped > 0 || failed > 0 {
                    self.state
                        .set_info(termide_i18n::t().op_completed_fmt(completed, skipped, failed));
                }
                true
            }
            OperationResult::Failed(err) => {
                log::error!("Operation {} failed: {}", id, err);
                self.drop_waits_of_stopped(id, &waits);
                // Clear pending batch upload (don't continue if upload failed)
                if waits.is_upload_step && self.state.batch.pending_upload.take().is_some() {
                    self.state.close_modal();
                }
                if waits.has_batch {
                    self.continue_batch(|operation| operation.increment_error());
                } else {
                    self.show_error_modal(termide_i18n::t().op_failed_fmt(&err.to_string()));
                }
                false
            }
            OperationResult::Cancelled => {
                self.on_operation_cancelled(id, &waits);
                // Cancel may still have left bytes on the server / disk; the
                // remote / local listing is out of sync until we reload.
                true
            }
        };
        // Untrack the operation from operations panel
        self.state.untrack_operation(id);
        refresh
    }

    fn on_operation_succeeded(&mut self, id: OperationId, waits: Waits) -> bool {
        // Handle remote delete for move operations (delete source after download)
        if let Some(pending_delete) = waits
            .is_batch_step
            .then(|| self.state.batch.pending_delete.take())
            .flatten()
        {
            // Delete the source in the background;
            // `check_remote_move_deletes` reports one that stays.
            let delete_op = pending_delete
                .vfs_manager
                .delete(&pending_delete.vfs_source);
            self.state.remote_move_deletes.push(RemoteDelete {
                path: pending_delete.vfs_source,
                op: delete_op,
                kind: RemoteDeleteKind::MoveSource,
            });
        }

        // Open the editor a remote file was downloaded for.
        match self.state.pending_editor_download.take() {
            Some(download) if download.operation_id == id => self.open_downloaded(download),
            other => self.state.pending_editor_download = other,
        }

        if let Some(batch_upload) = waits
            .is_upload_step
            .then(|| self.state.batch.pending_upload.take())
            .flatten()
        {
            self.continue_batch_upload(batch_upload);
        }

        if waits.has_batch {
            self.continue_batch(|operation| {
                // Track what this copy created for cancel cleanup
                operation.record_item_destination();
                operation.increment_success();
            });
        }

        // An editor's save overwrote a file already listed.
        let Some(upload) = waits.editor_upload else {
            return true;
        };
        self.clear_editor_uploading_flag(&upload.editor_path);
        // "Save and close"
        let uploading_again = self
            .state
            .editor_uploads
            .iter()
            .any(|other| other.editor_path == upload.editor_path);
        let close = upload.close_after
            && self
                .editor_with_path_mut(&upload.editor_path)
                .is_none_or(|editor| nothing_left_to_save(editor, uploading_again));
        if close {
            self.close_editor_by_path(&upload.editor_path);
        } else {
            if upload.close_after {
                self.state.set_info(
                    termide_i18n::t()
                        .editor_changed_while_uploading()
                        .to_string(),
                );
            }
            self.refresh_editor_remote_mtime(&upload.editor_path);
        }
        false
    }

    /// Open the editor of a remote file now downloaded to its temp copy.
    fn open_downloaded(&mut self, download: PendingEditorDownload) {
        // The server's time, when it has answered; else it comes later.
        let (remote_mtime, late_stat) = match download.remote_stat.poll() {
            Some(result) => (result.ok().and_then(|m| m.modified), None),
            None => (None, Some(download.remote_stat)),
        };
        let (size, mtime) = match std::fs::metadata(&download.temp_path) {
            Ok(meta) => (meta.len(), meta.modified().ok()),
            Err(_) => (0, None),
        };

        let mut editor =
            match Editor::open_file_with_config(download.temp_path.clone(), download.config) {
                Ok(editor) => editor,
                Err(e) => {
                    log::error!("Failed to open downloaded file: {:#}", e);
                    self.show_error_modal(
                        termide_i18n::t().binary_open_failed_fmt(&format!("{e:#}")),
                    );
                    remove_temp_file(&download.temp_path);
                    return;
                }
            };
        editor.set_file_state(FileState::from_remote(
            download.remote_path.clone(),
            download.temp_path.clone(),
            mtime,
            size,
            remote_mtime,
        ));
        editor.set_vfs_manager(download.vfs_manager);
        if let Some(stat) = late_stat {
            self.state.remote_stats.push(
                download.temp_path.clone(),
                crate::remote_stats::StatThen::Rebase,
                || Some(stat),
            );
        }
        if let Some(lsp) = &mut self.state.lsp_manager {
            editor.init_lsp(lsp);
        }

        self.add_panel(Box::new(editor));
        self.auto_save_layout();

        let filename = download
            .remote_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| download.remote_path.to_string());
        self.state
            .set_info(termide_i18n::t().op_file_opened_fmt(&filename));
    }

    /// One file of a batch upload is up: start the next, or report the
    /// batch done.
    fn continue_batch_upload(&mut self, mut batch_upload: PendingBatchUpload) {
        // Delete local source if this was a move operation
        if batch_upload.is_move {
            if let Err(e) = std::fs::remove_file(&batch_upload.current_source) {
                log::warn!("Failed to delete source after move: {}", e);
            }
        }

        batch_upload.current_index += 1;
        let Some(next_source) = batch_upload
            .all_sources
            .get(batch_upload.current_index)
            .cloned()
        else {
            // All files uploaded!
            self.state.close_modal();
            let total = batch_upload.all_sources.len();
            let t = termide_i18n::t();
            if total == 1 {
                self.state.set_info(t.op_file_uploaded().to_string());
            } else {
                self.state.set_info(t.op_files_uploaded_fmt(total));
            }
            return;
        };
        let source_name = next_source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_string());

        // Parse remote base path and join with filename
        let Ok(remote_base) = termide_vfs::parse_vfs_url(&batch_upload.dest_base_url) else {
            self.state.close_modal();
            self.show_error_modal("Failed to parse remote URL".to_string());
            return;
        };
        // On the connection the first file went through: the URL may
        // leave out the user or port the panel resolved.
        let final_remote = match &batch_upload.current_remote_target {
            Some(connection) => connection.with_path(remote_base.path.join(&source_name)),
            None => remote_base.join(&source_name),
        };
        // Something already there is asked about, as for the first file:
        // the rest of the batch goes on as a batch operation. The server
        // is asked in the background.
        self.check_next_upload_destination(batch_upload, next_source, final_remote);
    }

    /// The batch's current step ended: count it with `count`, then go on
    /// to the next.
    fn continue_batch(&mut self, count: impl FnOnce(&mut BatchOperation)) {
        // Accumulate bytes from completed sub-op into offset
        if let Some(op) = self
            .state
            .batch
            .tracking_id
            .and_then(|batch_id| self.state.active_operations.get_mut(&batch_id))
        {
            op.batch_bytes_offset = op.progress.bytes_transferred;
        }
        if let Some(PendingAction::ContinueBatchOperation { mut operation }) =
            self.state.pending_action.take()
        {
            count(&mut operation);
            operation.advance();
            // Update file count immediately so the card reflects completion
            self.state
                .update_batch_progress(operation.current_index, operation.total_count());
            self.process_batch_operation(operation);
        }
    }

    /// What waited on operation `id`, which failed or was cancelled, is
    /// dropped: no source is deleted, no editor opened, and an editor's
    /// edits stay in its local copy alone.
    fn drop_waits_of_stopped(&mut self, id: OperationId, waits: &Waits) {
        if waits.is_batch_step {
            self.state.batch.pending_delete = None;
        }
        match self.state.pending_editor_download.take() {
            Some(download) if download.operation_id == id => remove_temp_file(&download.temp_path),
            other => self.state.pending_editor_download = other,
        }
        if let Some(upload) = &waits.editor_upload {
            self.editor_upload_failed(&upload.editor_path);
        }
    }

    fn on_operation_cancelled(&mut self, id: OperationId, waits: &Waits) {
        self.drop_waits_of_stopped(id, waits);

        // Clear pending batch upload (don't continue if upload cancelled).
        // The exact remote target of the file that was in flight at cancel
        // time is stored on the pending upload — for multi-file batches
        // this is the *only* partial file; files already finished in the
        // batch are intact on the server and stay untouched.
        let partial_remote = waits
            .is_upload_step
            .then(|| self.state.batch.pending_upload.take())
            .flatten()
            .and_then(|pending| {
                let path = pending.current_remote_target.clone()?;
                let filename = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .or_else(|| {
                        pending
                            .current_source
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                    })?;
                Some((path, pending.vfs_manager, filename))
            })
            // SFTP writes into a hidden sibling it removes itself: the path
            // holds the untouched original.
            .filter(|(path, ..)| path.protocol != termide_vfs::VfsProtocol::Sftp);
        if partial_remote.is_some() {
            self.state.close_modal();
        }

        if waits.has_batch {
            // Remove batch tracking card from operations panel
            self.state.finish_batch_tracking();
            if let Some(PendingAction::ContinueBatchOperation { mut operation }) =
                self.state.pending_action.take()
            {
                // The item cut short was new too: its remains are as much
                // the batch's own.
                operation.record_item_destination();
                // Show cleanup modal similar to check_local_copy_progress
                let all_dest_paths = operation.completed_destinations.clone();
                let buttons = super::modal::cancel_copy_buttons(!all_dest_paths.is_empty());
                let modal = termide_modal::ChoiceModal::buttons_only(
                    termide_i18n::t().op_cancelled_title(),
                    buttons,
                );
                self.state.active_modal = Some(ActiveModal::Choice(Box::new(modal)));
                self.state.pending_action = Some(PendingAction::CancelCopyCleanup {
                    partial_path: std::path::PathBuf::new(),
                    all_dest_paths,
                    is_directory: false,
                    batch_operation: Some(Box::new(operation)),
                });
            }
        } else if let Some((partial_path, vfs_manager, filename)) = partial_remote {
            // Remote upload was cancelled mid-flight. Only the
            // currently-in-flight file is partial; the modal names it
            // explicitly so the user knows what they are agreeing to delete.
            let t = termide_i18n::t();
            let modal = termide_modal::ConfirmModal::new(
                t.op_upload_cancelled_title(),
                // Leading blank line creates a one-row gap between the
                // title bar and the question itself.
                format!("\n{}", t.op_delete_partial_upload_fmt(&filename)),
            );
            self.state.set_pending_action(
                PendingAction::CleanupPartialRemote {
                    path: partial_path,
                    vfs_manager,
                },
                ActiveModal::Confirm(Box::new(modal)),
            );
        } else {
            self.state
                .set_info(termide_i18n::t().op_cancelled().to_string());
        }
    }
}

/// What waited on an operation that ended.
struct Waits {
    /// It was the current step of a batch.
    is_batch_step: bool,
    /// ... and the batch waits to go on.
    has_batch: bool,
    /// It was the current file of a batch upload.
    is_upload_step: bool,
    /// It was an editor's save to a remote file.
    editor_upload: Option<EditorUpload>,
}

/// The path of either side of a conflict, as the conflict card shows it.
fn local_path(path: &OperationPath) -> std::path::PathBuf {
    match path {
        OperationPath::Local(p) => p.clone(),
        OperationPath::Remote(vfs_path) => vfs_path.path.clone(),
    }
}

fn remove_temp_file(path: &std::path::Path) {
    if let Err(e) = std::fs::remove_file(path) {
        log::warn!("Failed to remove temp file {}: {}", path.display(), e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_typed_during_the_upload_keeps_the_editor_open() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("copy.txt");
        std::fs::write(&copy, "saved\n").unwrap();
        let mut editor = Editor::open_file_with_config(copy, Default::default()).unwrap();
        assert!(nothing_left_to_save(&editor, false));
        assert!(!nothing_left_to_save(&editor, true));

        editor.insert_text("more ").unwrap();
        assert!(!nothing_left_to_save(&editor, false));
    }
}
