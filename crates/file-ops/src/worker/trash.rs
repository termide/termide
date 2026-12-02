//! Moving local files to the system trash.

use std::path::PathBuf;
use std::sync::mpsc;

use super::OperationWorker;
use crate::types::{OperationControl, OperationPhase, OperationProgress, OperationResult};

/// Worker moving local files and directories to the system trash in one
/// call: the system moves a directory as a whole, so there is nothing to
/// count inside it, and on macOS the Finder then plays its trash sound once
/// for the whole selection rather than once per file.
pub struct TrashWorker {
    paths: Vec<PathBuf>,
}

impl TrashWorker {
    /// Create a worker moving `paths` to the trash.
    pub fn new(paths: Vec<PathBuf>) -> Self {
        Self { paths }
    }
}

impl OperationWorker for TrashWorker {
    fn execute(
        &mut self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
    ) -> OperationResult {
        let total = self.paths.len();
        if control.is_cancelled() || control.wait_if_paused().is_err() {
            return OperationResult::Cancelled;
        }
        let _ = progress_tx.send(OperationProgress {
            phase: OperationPhase::Cleaning,
            files_completed: 0,
            total_files: total,
            current_item: match self.paths.as_slice() {
                [only] => Some(only.display().to_string()),
                _ => None,
            },
            ..Default::default()
        });
        // A path that is gone is reported, not skipped: the user asked for
        // it by name. It is looked for before the batch, which `trash` does
        // not do, so that it fails with nothing moved.
        if let Some(missing) = self.paths.iter().find(|p| p.symlink_metadata().is_err()) {
            return OperationResult::Failed(format!(
                "Could not move {} to the trash: it no longer exists",
                missing.display()
            ));
        }
        if let Err(e) = trash::delete_all(&self.paths) {
            return OperationResult::Failed(match self.paths.as_slice() {
                [only] => format!("Could not move {} to the trash: {e}", only.display()),
                _ => format!("Could not move the selection to the trash: {e}"),
            });
        }
        let _ = progress_tx.send(OperationProgress::completed(0, total, total));
        OperationResult::Success
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Moving a real file to the trash is left to the live check: on macOS
    // it would land in the user's own trash.

    #[test]
    fn a_missing_path_fails_naming_it() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("gone.txt");
        let (tx, _rx) = mpsc::channel();
        let result = TrashWorker::new(vec![missing]).execute(&OperationControl::new(), &tx);
        match result {
            OperationResult::Failed(message) => assert!(message.contains("gone.txt"), "{message}"),
            other => panic!("expected a failure, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_path_in_a_selection_fails_before_moving_any() {
        let dir = tempfile::tempdir().unwrap();
        let kept = dir.path().join("kept.txt");
        std::fs::write(&kept, "x").unwrap();
        let missing = dir.path().join("gone.txt");
        let (tx, _rx) = mpsc::channel();
        let result =
            TrashWorker::new(vec![kept.clone(), missing]).execute(&OperationControl::new(), &tx);
        match result {
            OperationResult::Failed(message) => assert!(message.contains("gone.txt"), "{message}"),
            other => panic!("expected a failure, got {other:?}"),
        }
        assert!(kept.exists());
    }

    #[test]
    fn a_cancelled_operation_moves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("kept.txt");
        std::fs::write(&file, "x").unwrap();
        let control = OperationControl::new();
        control.cancel();
        let (tx, _rx) = mpsc::channel();
        let result = TrashWorker::new(vec![file.clone()]).execute(&control, &tx);
        assert!(matches!(result, OperationResult::Cancelled));
        assert!(file.exists());
    }
}
