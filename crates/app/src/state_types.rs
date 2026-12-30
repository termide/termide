//! Auxiliary application state types — operation handles, pending state, and sub-state groups.

use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use termide_state::BatchOperation;
use termide_vfs::{VfsManager, VfsPath};

/// Which resource modal is open (for auto-refresh in tick handler).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceModalKind {
    Cpu,
    Ram,
    Network,
    Disk,
}

/// Result of background git operation (push/pull)
#[derive(Debug)]
pub struct GitOperationResult {
    /// Operation type: "push" or "pull"
    pub operation: String,
    /// Whether the operation succeeded
    pub success: bool,
    /// Standard output
    pub stdout: String,
    /// Standard error
    pub stderr: String,
}

/// Handle for background git operation (allows cancellation)
pub struct GitOperationHandle {
    /// Receiver for operation result
    pub receiver: mpsc::Receiver<GitOperationResult>,
    /// Process ID for cancellation
    pub pid: u32,
    /// Operation type: "push" or "pull"
    pub operation: String,
    /// Repository the operation ran in (used to retry after a passphrase prompt)
    pub repo_path: std::path::PathBuf,
    /// When the operation was started (for timeout detection)
    pub started_at: std::time::Instant,
}

impl std::fmt::Debug for GitOperationHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitOperationHandle")
            .field("pid", &self.pid)
            .field("operation", &self.operation)
            .finish_non_exhaustive()
    }
}

/// Result of background command operation (.report. commands)
#[derive(Debug)]
pub struct CommandOperationResult {
    /// Command display name
    pub command_name: String,
    /// Whether the command succeeded (exit code 0)
    pub success: bool,
    /// Standard output
    pub stdout: String,
    /// Standard error
    pub stderr: String,
}

/// Handle for background command operation
pub struct CommandOperationHandle {
    /// Receiver for operation result
    pub receiver: mpsc::Receiver<CommandOperationResult>,
    /// Command display name
    pub command_name: String,
    /// Operation ID for tracking in Operations panel
    pub operation_id: Option<termide_file_ops::OperationId>,
    /// Process ID for killing the command on cancel
    pub pid: Option<u32>,
    /// Root of the project the command runs in
    pub project: std::path::PathBuf,
}

/// A background or report command waiting for `direnv export json` of its
/// directory before it starts.
#[derive(Debug)]
pub struct PendingCommandLaunch {
    /// The command, for its mode, name and label.
    pub command: termide_config::commands::CommandItem,
    /// The line `sh -c` runs, placeholders expanded.
    pub line: String,
    /// Where it runs.
    pub cwd: PathBuf,
    /// Its parameters as environment variables.
    pub env: Vec<(String, String)>,
}

/// Kill a background command process by PID (cross-platform).
/// On Unix, uses negative PID to kill the entire process session.
/// Requires the child to have been started with `setsid()` via `pre_exec`
/// (done in `build_command_command()`) so that `-pid` targets only the child's session.
pub fn kill_process_tree(pid: u32) {
    #[cfg(unix)]
    {
        // Kill the entire session (negative PID) with SIGKILL.
        // Works because build_command_command() calls setsid() in pre_exec.
        // A pid of 0 would make it `kill(0)`, our own process group, and one
        // past i32::MAX would wrap: neither names a child, so neither is sent.
        let Some(pid) = i32::try_from(pid).ok().filter(|pid| *pid > 0) else {
            return;
        };
        // SAFETY: kill(2) takes plain integers and touches no memory of ours.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    {
        use std::process::Command;
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .status();
    }
}

impl std::fmt::Debug for CommandOperationHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandOperationHandle")
            .field("command_name", &self.command_name)
            .finish_non_exhaustive()
    }
}

/// The upload of a remote editor's save, in flight.
#[derive(Debug, Clone)]
pub struct EditorUpload {
    /// The operation that uploads it
    pub operation_id: termide_file_ops::OperationId,
    /// The editor's file path (its local copy), to find its panel
    pub editor_path: PathBuf,
    /// Close the editor once the upload succeeds ("save and close")
    pub close_after: bool,
}

/// Pending editor download — tracks a download operation that should open an editor on completion.
/// Used when opening remote files: the download runs via OperationManager, and on completion
/// the editor is opened with the downloaded temp file.
pub struct PendingEditorDownload {
    /// OperationManager operation ID for the download
    pub operation_id: termide_file_ops::OperationId,
    /// Remote path being downloaded
    pub remote_path: VfsPath,
    /// Local temp path where file is being downloaded
    pub temp_path: PathBuf,
    /// Editor config for opening the file
    pub config: termide_panel_editor::EditorConfig,
    /// VFS manager reference for opening the editor
    pub vfs_manager: Arc<VfsManager>,
    /// The lookup of the file on the server, started with the download:
    /// its modification time is checked before the editor uploads a save
    /// over it. Polled, never waited for; still running when the download
    /// ends, the editor gets the time once it comes.
    pub remote_stat: termide_vfs::VfsOperation<termide_vfs::VfsMetadata>,
}

impl std::fmt::Debug for PendingEditorDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingEditorDownload")
            .field("operation_id", &self.operation_id)
            .field("remote_path", &self.remote_path.to_url_string())
            .field("temp_path", &self.temp_path)
            .finish_non_exhaustive()
    }
}

/// Pending remote delete for move operations (delete source after download completes).
///
/// When downloading from remote with is_move=true, we need to delete the source
/// after the download succeeds. This stores the VFS info needed for that deletion.
/// Grouped batch-operation state.
///
/// Bundles all fields that together describe a single in-flight batch of
/// file operations managed by `OperationManager`. Before this struct, the
/// four sub-fields were loose members of `AppState`, making it hard to see
/// they move as a group and easy to forget to reset one on completion.
#[derive(Debug, Default)]
pub struct BatchOperationState {
    /// The batch being worked through, between two items or with one in
    /// flight. While its conflict question waits for an answer the question
    /// carries it instead (`PendingAction::ContinueBatchOperation`).
    pub running: Option<BatchOperation>,
    /// Batches asked for while another was under way, run after it in turn.
    pub waiting: std::collections::VecDeque<BatchOperation>,
    /// The uploads of files that have more to do once the current one is up,
    /// each by the operation uploading it: several may run at once.
    pub uploads: std::collections::HashMap<termide_file_ops::OperationId, PendingBatchUpload>,
    /// Queued remote delete (used by move operations — delete source after download).
    pub pending_delete: Option<PendingRemoteDelete>,
    /// Synthetic `OperationId` that represents the entire batch in the Operations panel.
    /// Individual sub-operation ids of `OperationManager` are mapped onto this entry.
    pub tracking_id: Option<termide_file_ops::OperationId>,
    /// `OperationManager` id of the individual file operation currently running
    /// inside the batch — used to bridge pause/cancel from the batch UI to the worker.
    pub sub_operation_id: Option<termide_file_ops::OperationId>,
    /// Counter for generating synthetic batch `OperationId`s.
    pub id_counter: u64,
    /// The size of the batch's local sources, being added up off the UI
    /// thread for the batch's progress bar.
    pub size_scan: Option<SizeScan>,
}

/// The total size of local files and folders, added up on a thread of its
/// own; dropping it stops the walk.
#[derive(Debug)]
pub struct SizeScan {
    /// The batch whose progress takes the total.
    pub batch_id: termide_file_ops::OperationId,
    total: std::sync::mpsc::Receiver<u64>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl SizeScan {
    pub fn spawn(
        batch_id: termide_file_ops::OperationId,
        sources: Vec<std::path::PathBuf>,
    ) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        let (tx, total) = std::sync::mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let spawned = std::thread::Builder::new()
            .name("batch-size-scan".into())
            .spawn(move || {
                let total = total_size(&sources, &|| stopped.load(Ordering::Relaxed));
                let _ = tx.send(total);
            });
        if let Err(e) = spawned {
            log::warn!("Failed to start the size scan of a batch: {e}");
        }
        Self {
            batch_id,
            total,
            stop,
        }
    }

    /// The total, once the walk has finished; 0 when it never will.
    pub fn poll(&self) -> Option<u64> {
        match self.total.try_recv() {
            Ok(total) => Some(total),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(0),
        }
    }
}

impl Drop for SizeScan {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The size of the files under `sources`, folders walked down, until
/// `stopped` says so.
pub fn total_size(sources: &[std::path::PathBuf], stopped: &dyn Fn() -> bool) -> u64 {
    fn dir_size(path: &std::path::Path, stopped: &dyn Fn() -> bool) -> u64 {
        let mut total = 0u64;
        let Ok(entries) = std::fs::read_dir(path) else {
            return 0;
        };
        for entry in entries.flatten() {
            if stopped() {
                break;
            }
            // Not followed: a link to a folder is copied as a link.
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                total += dir_size(&entry.path(), stopped);
            } else {
                total += meta.len();
            }
        }
        total
    }
    let mut total = 0u64;
    for source in sources {
        match std::fs::metadata(source) {
            Ok(meta) if meta.is_dir() => total += dir_size(source, stopped),
            Ok(meta) => total += meta.len(),
            Err(_) => {}
        }
    }
    total
}

pub struct PendingRemoteDelete {
    /// VFS source path to delete
    pub vfs_source: termide_vfs::VfsPath,
    /// VFS manager for the delete operation
    pub vfs_manager: std::sync::Arc<termide_vfs::VfsManager>,
}

impl std::fmt::Debug for PendingRemoteDelete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingRemoteDelete")
            .field("vfs_source", &self.vfs_source.to_url_string())
            .finish_non_exhaustive()
    }
}

/// Pending batch upload state (tracks remaining files after current upload completes).
///
/// When uploading multiple files via OperationManager, this tracks the batch state
/// so we can continue with the next file after each upload completes.
pub struct PendingBatchUpload {
    /// All source files to upload
    pub all_sources: Vec<PathBuf>,
    /// Current file index in the batch
    pub current_index: usize,
    /// Remote destination base URL (directory)
    pub dest_base_url: String,
    /// VFS manager for the upload
    pub vfs_manager: std::sync::Arc<termide_vfs::VfsManager>,
    /// Whether this is a move operation (delete source after upload)
    pub is_move: bool,
    /// Exact remote destination of the file *currently* being uploaded.
    pub current_remote_target: Option<termide_vfs::VfsPath>,
    /// The upload's card in the Operations panel, under the id of its first
    /// file's operation from the first file to the last.
    pub card: termide_file_ops::OperationId,
}

impl std::fmt::Debug for PendingBatchUpload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingBatchUpload")
            .field("current_index", &self.current_index)
            .field("total_files", &self.all_sources.len())
            .field("dest_base_url", &self.dest_base_url)
            .field("is_move", &self.is_move)
            .finish_non_exhaustive()
    }
}

/// Stash dropdown state (entries, repo context, modal flags).
#[derive(Debug, Default)]
pub struct StashState {
    /// Cached stash entries for the stash dropdown
    pub entries: Vec<termide_git::StashEntry>,
    /// Repository path for stash dropdown operations
    pub repo_path: Option<std::path::PathBuf>,
    /// Whether the repo has local changes (for stash "New" item visibility)
    pub has_changes: bool,
    /// Checkbox state from stash push InputModal (include untracked files)
    pub include_untracked: bool,
}

/// Cache state — menus, commands registry, disk space.
#[derive(Debug, Default)]
pub struct CacheState {
    /// Cached shell list for the shell picker submenu (populated on open, cleared on close).
    pub shells: Vec<termide_panel_terminal::shell_utils::ShellInfo>,
    /// Cached disk space for the active panel (updated on tick, used in status bar rendering).
    pub disk_space: Option<termide_system_monitor::DiskSpaceInfo>,
    /// Cached commands registry (invalidated on menu close and filesystem changes)
    pub commands_registry: Option<termide_config::commands::CommandsRegistry>,
    /// Cached global hotkey table (invalidated when commands_registry is)
    pub hotkey_table: Option<termide_core::HotkeyTable>,
    /// Projects worked on and when, for the Projects menu (loaded on open,
    /// cleared on close).
    pub projects: Vec<crate::projects_menu::KnownProject>,
    /// The directories agent sessions are filed for, for the AI menu's
    /// Sessions section (loaded when it opens).
    pub session_locations: Vec<termide_agent_core::relocate::SessionLocation>,
}

/// Active scrollbar thumb drag.
///
/// Only the thumb is grabbed this way — the rest of a panel border keeps
/// belonging to the layout resize handles, so this state is set solely when
/// a press hit-tested onto a thumb reported by `PanelCommand::GetScrollBars`.
///
/// The bar's geometry is deliberately *not* cached here: it is re-read from
/// the panel on every drag event, so the drag keeps working across a redraw
/// that moved the thumb, and across a panel resize that changed the track.
#[derive(Debug, Clone, Copy)]
pub struct ScrollBarDrag {
    /// Panel group holding the dragged bar.
    pub group_idx: usize,
    /// Panel within the group.
    pub panel_idx: usize,
    /// Which of the panel's bars is being dragged.
    pub axis: termide_core::ScrollAxis,
    /// Where inside the thumb the grab happened, so the thumb does not jump
    /// under the cursor on the first drag event.
    pub grab_offset: u16,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_scan_adds_up_files_and_folders_off_the_ui_thread() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), [0u8; 3]).unwrap();
        std::fs::create_dir(dir.path().join("d")).unwrap();
        std::fs::write(dir.path().join("d/b"), [0u8; 4]).unwrap();
        let sources = vec![dir.path().join("a"), dir.path().join("d")];
        let scan = SizeScan::spawn(termide_file_ops::OperationId::new(1), sources.clone());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let total = loop {
            if let Some(total) = scan.poll() {
                break total;
            }
            assert!(std::time::Instant::now() < deadline, "the scan never ended");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(total, 7);
        assert_eq!(total_size(&sources[1..], &|| true), 0, "a stopped walk");
    }
}
