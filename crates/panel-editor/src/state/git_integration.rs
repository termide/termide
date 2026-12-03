//! Git integration state for the editor.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Instant;

use termide_git::{BlameEntry, GitDiffAsyncResult, GitDiffCache, LineDiff};

/// Git-related state for the editor.
pub(crate) struct GitIntegration {
    /// Git diff cache for this file (if in git repo).
    pub diff_cache: Option<GitDiffCache>,
    /// Pending git diff update timestamp (for debounce).
    pub update_pending: Option<Instant>,
    /// Receiver for async git diff result (non-blocking load from HEAD),
    /// with the buffer's edit version the text it diffs was taken at.
    pub diff_receiver: Option<(u64, Receiver<GitDiffAsyncResult>)>,
    /// A diff of the buffer against the loaded original running on a
    /// worker, with the edit version of the text it diffs: a result for an
    /// older version is dropped. Replacing it drops the one in flight.
    pub diff_job: Option<(u64, Receiver<LineDiff>)>,
    /// Cached git repository root for this file (to avoid repeated filesystem lookups).
    /// None = not cached, Some(None) = no repo, Some(Some(path)) = repo found.
    pub cached_repo_root: Option<Option<PathBuf>>,
    /// Whether blame annotation is currently enabled.
    pub blame_enabled: bool,
    /// Blame data indexed by 0-based line (index 0 = line 1).
    pub blame_data: Vec<BlameEntry>,
    /// Receiver for async blame load.
    blame_rx: Option<Receiver<Vec<BlameEntry>>>,
    /// A stage, unstage or revert of lines running on a worker.
    pub line_op: Option<LineOp>,
}

/// A change action on lines (stage, unstage, revert) whose git command
/// runs on a worker.
pub(crate) struct LineOp {
    /// What the status bar's busy indicator calls it.
    pub label: &'static str,
    pub started: Instant,
    /// The lines it takes, and the buffer's edit version when it was asked.
    pub lines: std::ops::RangeInclusive<usize>,
    pub version: u64,
    pub rx: Receiver<LineOpAnswer>,
}

/// What a line action's worker answers.
pub(crate) enum LineOpAnswer {
    /// Staged (`stage`) or unstaged: whether there was a change to take.
    Index {
        stage: bool,
        result: Result<bool, String>,
    },
    /// The file as the index has it, for a revert.
    Revert(Result<String, String>),
}

impl Default for GitIntegration {
    fn default() -> Self {
        Self::new()
    }
}

impl GitIntegration {
    /// Create new empty GitIntegration.
    pub fn new() -> Self {
        Self {
            diff_cache: None,
            update_pending: None,
            diff_receiver: None,
            diff_job: None,
            cached_repo_root: None,
            blame_enabled: true,
            blame_data: Vec::new(),
            blame_rx: None,
            line_op: None,
        }
    }

    /// Start async blame load for the given file (called on open when blame is enabled by default).
    pub fn start_blame(&mut self, repo: &Path, file: &Path) {
        self.blame_rx = Some(termide_git::get_blame_async(
            repo.to_path_buf(),
            file.to_path_buf(),
        ));
    }

    /// Poll the background blame thread.  Returns `true` if new data arrived (triggers redraw).
    pub fn poll_blame(&mut self) -> bool {
        let rx = match &self.blame_rx {
            Some(r) => r,
            None => return false,
        };
        match rx.try_recv() {
            Ok(data) => {
                self.blame_data = data;
                self.blame_rx = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.blame_rx = None;
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
        }
    }

    /// Get the blame entry for a 0-based line index (returns `None` if disabled or no data).
    pub fn blame_for_line(&self, line_idx: usize) -> Option<&BlameEntry> {
        if self.blame_enabled {
            self.blame_data.get(line_idx)
        } else {
            None
        }
    }
}
