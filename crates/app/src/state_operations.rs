//! Operation-manager and Operations-panel tracking methods for `AppState`.

use std::sync::Arc;

use termide_file_ops::{
    BackgroundOperationSummary, OperationEvent, OperationManager, OperationRequest,
};
use termide_state::{
    ActiveOperation, BatchOperation, OperationType, PendingAction, TrackedOperation,
};
use termide_vfs::VfsManager;

use crate::state::AppState;

impl AppState {
    // ========================================================================
    // Operation Manager Methods
    // ========================================================================

    /// Initialize the operation manager with a VFS manager.
    /// This should be called when the first VFS operation is needed.
    pub fn init_operation_manager(&mut self, vfs_manager: Arc<VfsManager>) {
        if self.operation_manager.is_none() {
            self.operation_manager = Some(OperationManager::new(vfs_manager));
        }
    }

    /// Get reference to operation manager if initialized.
    pub fn operation_manager(&self) -> Option<&OperationManager> {
        self.operation_manager.as_ref()
    }

    /// Get mutable reference to operation manager if initialized.
    pub fn operation_manager_mut(&mut self) -> Option<&mut OperationManager> {
        self.operation_manager.as_mut()
    }

    /// Queue a file operation. Returns the operation ID if successful.
    /// Initializes the operation manager with the provided VFS manager if needed.
    pub fn queue_operation(
        &mut self,
        request: OperationRequest,
        vfs_manager: Arc<VfsManager>,
    ) -> Result<termide_file_ops::OperationId, termide_file_ops::OperationError> {
        self.init_operation_manager(vfs_manager.clone());
        let mgr = self
            .operation_manager_mut()
            .expect("operation_manager just initialized");
        mgr.set_vfs_manager(vfs_manager);
        mgr.queue_operation(request)
    }

    /// Start a file operation immediately (bypassing the queue).
    /// Initializes the operation manager with the provided VFS manager if needed.
    pub fn start_operation_now(
        &mut self,
        request: OperationRequest,
        vfs_manager: Arc<VfsManager>,
    ) -> Result<termide_file_ops::OperationId, termide_file_ops::OperationError> {
        self.init_operation_manager(vfs_manager.clone());
        let mgr = self
            .operation_manager_mut()
            .expect("operation_manager just initialized");
        mgr.set_vfs_manager(vfs_manager);
        mgr.start_now(request)
    }

    /// Poll operation manager for events. Returns empty vec if not initialized.
    pub fn poll_operations(&mut self) -> Vec<OperationEvent> {
        self.operation_manager_mut()
            .map(|m| m.poll())
            .unwrap_or_default()
    }

    /// Check if there are any active or queued operations.
    pub fn has_pending_operations(&self) -> bool {
        self.operation_manager()
            .map(|m| m.has_operations())
            .unwrap_or(false)
    }

    /// Get summary of background operations for status bar display.
    pub fn background_operations_summary(&self) -> Option<BackgroundOperationSummary> {
        self.operation_manager()
            .map(|m| m.background_summary())
            .filter(|s| s.has_operations())
    }

    /// The background-operations indicator as the status bar renders it.
    pub fn background_ops_indicator(&self) -> Option<termide_ui_render::BackgroundOpsSummary> {
        self.background_operations_summary().map(|summary| {
            termide_ui_render::BackgroundOpsSummary {
                has_operations: summary.has_operations(),
                status_text: summary.status_text(),
                is_paused: summary.any_paused,
            }
        })
    }

    /// Resolve a conflict for an operation waiting for user decision.
    pub fn resolve_operation_conflict(
        &mut self,
        operation_id: termide_file_ops::OperationId,
        resolution: termide_file_ops::ConflictResolution,
    ) -> bool {
        self.operation_manager_mut()
            .map(|m| m.resolve_conflict(operation_id, resolution))
            .unwrap_or(false)
    }

    // ========================================================================
    // Active Operations Panel Methods
    // ========================================================================

    /// Start tracking a new operation in the Operations panel.
    pub fn track_operation(
        &mut self,
        id: termide_file_ops::OperationId,
        tracked: TrackedOperation,
    ) {
        let TrackedOperation {
            op_type,
            source,
            dest,
            total_files,
            total_bytes,
        } = tracked;
        let op = ActiveOperation::new(
            id,
            op_type,
            source,
            dest,
            total_files,
            total_bytes,
            self.project_root.clone(),
        );
        self.active_operations.insert(id, op);
        self.operations_panel_dirty = true;
    }

    /// Get operations list sorted by start time (newest first).
    pub fn operations_list(&self) -> Vec<&ActiveOperation> {
        let mut ops: Vec<_> = self.active_operations.values().collect();
        ops.sort_by_key(|op| std::cmp::Reverse(op.started_at));
        ops
    }

    /// Check if there are any active operations being tracked.
    pub fn has_active_operations(&self) -> bool {
        !self.active_operations.is_empty()
    }

    /// Remove an operation from tracking (e.g., when completed/cancelled).
    pub fn untrack_operation(&mut self, id: termide_file_ops::OperationId) {
        if self.active_operations.remove(&id).is_some() {
            self.operations_panel_dirty = true;
        }
    }

    /// Start tracking a batch operation.
    /// Returns synthetic OperationId for the batch.
    pub fn start_batch_tracking(
        &mut self,
        op_type: OperationType,
        source: String,
        dest: String,
        total_files: usize,
        total_bytes: u64,
    ) -> termide_file_ops::OperationId {
        // Generate synthetic ID (wraps around if exhausted, which is practically impossible)
        self.batch.id_counter = self.batch.id_counter.wrapping_add(1);
        let batch_id = termide_file_ops::OperationId::new(self.batch.id_counter);

        // Create tracked operation
        self.track_operation(
            batch_id,
            TrackedOperation {
                op_type,
                source,
                dest,
                total_files,
                total_bytes,
            },
        );
        self.batch.tracking_id = Some(batch_id);

        batch_id
    }

    /// Generate a synthetic OperationId for non-OperationManager use (commands, etc.).
    pub fn next_synthetic_operation_id(&mut self) -> termide_file_ops::OperationId {
        self.batch.id_counter = self.batch.id_counter.wrapping_add(1);
        termide_file_ops::OperationId::new(self.batch.id_counter)
    }

    /// Finish batch tracking - remove the batch operation from active_operations.
    pub fn finish_batch_tracking(&mut self) {
        if let Some(batch_id) = self.batch.tracking_id.take() {
            if self.active_operations.remove(&batch_id).is_some() {
                self.operations_panel_dirty = true;
            }
        }
        self.batch.sub_operation_id = None;
        self.batch.size_scan = None;
    }

    /// Whether a batch is under way: worked through, or stopped at a
    /// question. Another one waits for it.
    pub fn batch_is_busy(&self) -> bool {
        self.batch.running.is_some()
            || self.pending_action.as_ref().is_some_and(asks_for_batch)
            || self
                .queued_questions
                .iter()
                .any(|(action, _)| asks_for_batch(action))
    }

    /// Take the batch under way when none of its items is in flight: between
    /// two of them, or its question still waiting behind another dialog.
    pub fn take_idle_batch(&mut self) -> Option<BatchOperation> {
        if self.batch.sub_operation_id.is_some() {
            return None;
        }
        if let Some(operation) = self.batch.running.take() {
            return Some(operation);
        }
        let at = self
            .queued_questions
            .iter()
            .position(|(action, _)| asks_for_batch(action))?;
        match self.queued_questions.remove(at) {
            Some((PendingAction::ContinueBatchOperation { operation }, _)) => Some(operation),
            _ => None,
        }
    }

    /// Update batch tracked operation file-level progress.
    /// Only updates file counts; byte-level progress is managed by poll_operation_manager.
    pub fn update_batch_progress(&mut self, files_completed: usize, total_files: usize) {
        if let Some(batch_id) = self.batch.tracking_id {
            if let Some(op) = self.active_operations.get_mut(&batch_id) {
                op.progress.files_completed = files_completed;
                op.progress.total_files = total_files;
            }
        }
    }

    /// The operation at work for the card `id`: of a batch or an upload of
    /// several files, that of the current file.
    pub fn card_worker(&self, id: termide_file_ops::OperationId) -> termide_file_ops::OperationId {
        if self.batch.tracking_id == Some(id) {
            return self.batch.sub_operation_id.unwrap_or(id);
        }
        self.batch
            .uploads
            .iter()
            .find(|(_, upload)| upload.card == id)
            .map_or(id, |(worker, _)| *worker)
    }

    /// Pause the operation `id`, or resume it when it is paused; `false` when
    /// there is nothing to pause: a command, which runs on by itself, or no
    /// such operation.
    pub fn toggle_operation_pause(&mut self, id: termide_file_ops::OperationId) -> bool {
        let Some(op) = self
            .active_operations
            .get_mut(&id)
            .filter(|op| !op.op_type.is_command())
        else {
            return false;
        };
        let paused = !op.is_paused;
        op.is_paused = paused;
        if paused {
            op.speed_tracker.reset();
        }

        // A batch's card stands for the operation in flight, and the batch
        // itself does not go on to its next one while paused.
        let worker = self.card_worker(id);
        if self.batch.tracking_id == Some(id) {
            if let Some(operation) = &mut self.batch.running {
                operation.pause_state = if paused {
                    termide_state::PauseState::Paused
                } else {
                    termide_state::PauseState::Running
                };
            }
        }
        if let Some(manager) = self.operation_manager_mut() {
            if paused {
                manager.pause(worker);
            } else {
                manager.resume(worker);
            }
        }
        true
    }
}

/// Whether `action` is a batch's question about a taken name, or the prompt
/// for a new one, and so holds the batch.
fn asks_for_batch(action: &PendingAction) -> bool {
    matches!(
        action,
        PendingAction::ContinueBatchOperation { .. } | PendingAction::RenameWithPattern { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// State on the built-in defaults: `AppState::new` would read the
    /// developer's own config file.
    fn state() -> AppState {
        let mut config = termide_config::Config::default();
        config.normalize();
        let theme = termide_theme::Theme::get_by_name(&config.general.theme);
        AppState::with_config_and_theme(config.clone(), config, theme)
    }

    fn track(state: &mut AppState, op_type: OperationType) -> termide_file_ops::OperationId {
        let id = state.next_synthetic_operation_id();
        let tracked = TrackedOperation {
            op_type,
            source: "a".into(),
            dest: "b".into(),
            total_files: 1,
            total_bytes: 1,
        };
        state.track_operation(id, tracked);
        id
    }

    /// A pause marks the operation it was asked for alone, and a command,
    /// which cannot be held, not at all.
    #[test]
    fn a_pause_marks_only_the_operation_it_holds() {
        let mut state = state();
        let batch = state.start_batch_tracking(OperationType::Copy, "a".into(), "b".into(), 2, 2);
        let command = track(&mut state, OperationType::CommandBackground);
        let upload = track(&mut state, OperationType::CopyUpload);
        let paused = |state: &AppState| {
            [batch, command, upload].map(|id| state.active_operations[&id].is_paused)
        };

        assert!(!state.toggle_operation_pause(command));
        assert_eq!(paused(&state), [false, false, false]);
        assert!(state.toggle_operation_pause(upload));
        assert_eq!(paused(&state), [false, false, true]);
        assert!(state.toggle_operation_pause(batch));
        assert_eq!(paused(&state), [true, false, true]);
        assert!(state.toggle_operation_pause(upload));
        assert_eq!(paused(&state), [true, false, false]);
    }
}
