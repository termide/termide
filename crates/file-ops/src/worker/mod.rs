//! Worker trait and implementations for file operations.

mod conflict;
mod cross_protocol;
mod download;
mod local;
mod pack;
mod remote_delete;
mod trash;
mod unpack;
mod upload;

use std::sync::mpsc;

use crate::types::{OperationControl, OperationProgress, OperationResult};

pub use conflict::{ConflictAction, ConflictContext};
pub use cross_protocol::{CrossProtocolDirection, CrossProtocolWorker};
pub use download::DownloadWorker;
pub use local::{
    destination_overlap, is_case_rename, DestinationOverlap, LocalCopyWorker, LocalDeleteWorker,
};
pub use pack::PackWorker;
pub use remote_delete::RemoteDeleteWorker;
pub use trash::TrashWorker;
pub use unpack::{unpack_dir_name, unpack_targets, UnpackWorker};
pub use upload::UploadWorker;

use std::time::Instant;

use crate::types::OperationError;

/// Chunk size for file operations (1MB).
pub(crate) const CHUNK_SIZE: usize = 1024 * 1024;

/// Poll a VFS delete operation until completion, checking for cancellation.
pub(super) fn poll_vfs_delete(
    operation: termide_vfs::VfsOperation<()>,
    control: &OperationControl,
) -> Result<(), OperationError> {
    loop {
        if control.is_cancelled() {
            return Err(OperationError::Cancelled);
        }
        if let Some(result) = operation.try_recv() {
            return match result {
                Ok(()) => Ok(()),
                Err(termide_vfs::VfsError::Cancelled) => Err(OperationError::Cancelled),
                Err(e) => Err(OperationError::Vfs(e)),
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A VFS transfer a worker drives: polled for its end and its progress,
/// paused and cancelled along with the operation.
pub(super) trait Transfer {
    type Done;
    type Progress;
    fn cancel(&self);
    fn set_paused(&self, paused: bool);
    fn try_recv(&self) -> Option<termide_vfs::VfsResult<Self::Done>>;
    fn drain_progress(&self) -> Option<Self::Progress>;
    /// The bytes moved so far and the bytes to move, from a report.
    fn bytes(progress: &Self::Progress) -> (u64, u64);
}

impl Transfer for termide_vfs::VfsUploadOperation {
    type Done = ();
    type Progress = termide_vfs::UploadProgress;
    fn cancel(&self) {
        self.cancel();
    }
    fn set_paused(&self, paused: bool) {
        self.set_paused(paused);
    }
    fn try_recv(&self) -> Option<termide_vfs::VfsResult<()>> {
        self.try_recv()
    }
    fn drain_progress(&self) -> Option<Self::Progress> {
        self.drain_progress()
    }
    fn bytes(progress: &Self::Progress) -> (u64, u64) {
        (progress.bytes_uploaded, progress.total_bytes)
    }
}

impl Transfer for termide_vfs::VfsDownloadOperation {
    type Done = std::path::PathBuf;
    type Progress = termide_vfs::DownloadProgress;
    fn cancel(&self) {
        self.cancel();
    }
    fn set_paused(&self, paused: bool) {
        self.set_paused(paused);
    }
    fn try_recv(&self) -> Option<termide_vfs::VfsResult<Self::Done>> {
        self.try_recv()
    }
    fn drain_progress(&self) -> Option<Self::Progress> {
        self.drain_progress()
    }
    fn bytes(progress: &Self::Progress) -> (u64, u64) {
        (progress.bytes_downloaded, progress.total_bytes)
    }
}

/// Poll `transfer` every 50 ms until it ends, pausing and cancelling it
/// with `control`. The latest progress goes to `on_progress` with the
/// speed and the ETA; a success becomes `done`'s result, a cancel either
/// side `Cancelled`, any other error `Failed`.
pub(super) fn poll_transfer<T: Transfer>(
    transfer: &T,
    control: &OperationControl,
    mut on_progress: impl FnMut(T::Progress, f64, Option<u64>),
    done: impl FnOnce(T::Done) -> OperationResult,
) -> OperationResult {
    let mut speed_tracker = SpeedTracker::new();
    loop {
        if control.is_cancelled() {
            transfer.cancel();
            return OperationResult::Cancelled;
        }
        transfer.set_paused(control.is_paused());

        if let Some(result) = transfer.try_recv() {
            return match result {
                Ok(value) => done(value),
                Err(termide_vfs::VfsError::Cancelled) => OperationResult::Cancelled,
                Err(e) => OperationResult::Failed(e.to_string()),
            };
        }

        if let Some(progress) = transfer.drain_progress() {
            let (moved, total) = T::bytes(&progress);
            let speed = speed_tracker.update(moved);
            let eta = speed_tracker.eta(moved, total);
            on_progress(progress, speed, eta);
        }

        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// The message of a failed attempt, for the retry to judge.
pub(super) fn failure_message(result: &OperationResult) -> Option<String> {
    match result {
        OperationResult::Failed(message) => Some(message.clone()),
        _ => None,
    }
}

/// Smoothing factor for exponential moving average (alpha = 0.3).
const EMA_ALPHA: f64 = 0.3;

/// Minimum interval (seconds) between speed recalculations.
const SPEED_UPDATE_INTERVAL: f64 = 0.2;

/// Tracks transfer speed using exponential moving average.
#[derive(Debug)]
pub struct SpeedTracker {
    last_bytes: u64,
    last_time: Instant,
    current_speed: f64,
}

impl Default for SpeedTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeedTracker {
    pub fn new() -> Self {
        Self {
            last_bytes: 0,
            last_time: Instant::now(),
            current_speed: 0.0,
        }
    }

    /// Update speed estimate. Returns current speed in bytes/sec.
    pub fn update(&mut self, bytes_transferred: u64) -> f64 {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_time).as_secs_f64();
        if elapsed >= SPEED_UPDATE_INTERVAL {
            let delta = bytes_transferred.saturating_sub(self.last_bytes);
            if elapsed > 0.0 {
                let instant_speed = delta as f64 / elapsed;
                self.current_speed = if self.current_speed > 0.0 {
                    (1.0 - EMA_ALPHA) * self.current_speed + EMA_ALPHA * instant_speed
                } else {
                    instant_speed
                };
            }
            self.last_bytes = bytes_transferred;
            self.last_time = now;
        }
        self.current_speed
    }

    /// Get current speed in bytes per second.
    pub fn speed(&self) -> f64 {
        self.current_speed
    }

    /// Reset speed tracker (e.g., when operation is paused).
    pub fn reset(&mut self) {
        self.current_speed = 0.0;
        self.last_bytes = 0;
        self.last_time = Instant::now();
    }

    /// Calculate ETA in seconds based on remaining bytes.
    pub fn eta(&self, bytes_transferred: u64, total_bytes: u64) -> Option<u64> {
        if self.current_speed > 0.0 && total_bytes > bytes_transferred {
            Some(((total_bytes - bytes_transferred) as f64 / self.current_speed) as u64)
        } else {
            None
        }
    }
}

/// Trait for operation workers.
pub trait OperationWorker: Send {
    /// Execute the operation.
    fn execute(
        &mut self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
    ) -> OperationResult;

    /// Execute with conflict handling support.
    fn execute_with_conflicts(
        &mut self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
        _conflict_ctx: Option<&mut ConflictContext>,
    ) -> OperationResult {
        // Default implementation ignores conflict context
        self.execute(control, progress_tx)
    }
}
