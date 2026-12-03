//! The git command a key in the panel started — a stage, a discard, a
//! review's keep or reject — running on a worker so the interface stays
//! live: each one runs two to four git processes. While one runs, another
//! such key is dropped rather than queued; when it ends, its answer is
//! applied and the diff reloads.

use std::sync::mpsc::{self, TryRecvError};
use std::time::Instant;

use crate::GitDiffPanel;

/// What a finished operation does to the panel, on the UI thread.
pub(crate) type Apply = Box<dyn FnOnce(&mut GitDiffPanel) + Send>;

/// A git command the panel started, still running.
pub(crate) struct DiffOp {
    /// What the status bar's busy indicator calls it.
    pub(crate) label: &'static str,
    pub(crate) started: Instant,
    rx: mpsc::Receiver<Apply>,
}

impl GitDiffPanel {
    /// Run `work` on a worker as the panel's operation, named `label`; its
    /// answer is applied when it lands. Answers whether it started: not
    /// while another runs.
    pub(crate) fn start_op(
        &mut self,
        label: &'static str,
        work: impl FnOnce() -> Apply + Send + 'static,
    ) -> bool {
        if self.op.is_some() {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        self.op = Some(DiffOp {
            label,
            started: Instant::now(),
            rx,
        });
        true
    }

    /// Whether an operation the panel started still runs.
    pub(crate) fn op_running(&self) -> bool {
        self.op.is_some()
    }

    /// Apply the panel's operation if it ended, then reload the diff.
    /// Answers whether it did.
    pub(crate) fn poll_op(&mut self) -> bool {
        let Some(op) = self.op.as_ref() else {
            return false;
        };
        let apply = match op.rx.try_recv() {
            Ok(apply) => Some(apply),
            Err(TryRecvError::Empty) => return false,
            // The worker panicked; the panic hook logged it.
            Err(TryRecvError::Disconnected) => None,
        };
        self.op = None;
        if let Some(apply) = apply {
            apply(self);
        }
        self.refresh();
        true
    }
}

/// Wait until the panel's operation lands and is applied.
#[cfg(test)]
pub(crate) fn finish(panel: &mut GitDiffPanel) {
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while panel.op.is_some() {
        assert!(Instant::now() < deadline, "the operation never landed");
        panel.poll_op();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
