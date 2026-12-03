//! Git diff cache and external-change detection for the Editor.
//!
//! Bundles the methods that read or refresh git state for the open
//! file: repo-root caching, async git-diff updates with debounce, and
//! external-modification detection. The actual git work lives in
//! `crate::git`; this module is the Editor-level glue.

use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use termide_git::AsyncApplied;

use crate::file_io;

use super::Editor;

impl Editor {
    /// Get cached git repository root (returns None if not yet cached)
    pub fn cached_repo_root(&self) -> Option<Option<&PathBuf>> {
        self.git.cached_repo_root.as_ref().map(|opt| opt.as_ref())
    }

    /// Get or compute git repository root for this file
    /// Returns Some(path) if in a git repo, None otherwise
    pub fn get_or_compute_repo_root(&mut self) -> Option<&PathBuf> {
        if self.git.cached_repo_root.is_none() {
            // Compute and cache
            let repo_root = self.file_path().and_then(termide_git::find_repo_root);
            self.git.cached_repo_root = Some(repo_root);
        }
        self.git
            .cached_repo_root
            .as_ref()
            .and_then(|opt| opt.as_ref())
    }

    /// Update git diff cache for this file (async - non-blocking)
    ///
    /// Spawns a background thread to load original content from HEAD and
    /// to diff the buffer, as it stands now, against it. The result is
    /// applied on a later tick by check_git_diff_receiver().
    pub fn update_git_diff(&mut self) {
        let Some(file_path) = self.file_path().map(Path::to_path_buf) else {
            return;
        };
        self.git
            .diff_cache
            .get_or_insert_with(termide_git::GitDiffCache::new);
        // The load diffs the text as it stands: a diff of it in flight, or
        // one waiting for a pause in typing, has nothing to add.
        self.git.diff_job = None;
        self.git.update_pending = None;
        let rope = self.buffer.rope().clone();
        let rx = termide_git::load_original_async(file_path, move || rope.to_string());
        self.git.diff_receiver = Some((self.buffer.edit_version(), rx));
    }

    /// Diff the buffer against the loaded original on a worker; the result
    /// lands through check_git_diff_receiver(). Nothing to do while there is
    /// no original: the file is outside a repository, or git has not
    /// answered yet.
    fn start_buffer_diff(&mut self) {
        let Some(cache) = self.git.diff_cache.as_ref().filter(|c| c.has_original()) else {
            return;
        };
        // A rope clone shares its nodes: the text is turned into a string
        // on the worker, not here.
        let rope = self.buffer.rope().clone();
        let rx = termide_git::diff_async(cache.diff_base(), move || rope.to_string());
        self.git.diff_job = Some((self.buffer.edit_version(), rx));
    }

    /// Mark the lines changed against `base` — the file as another version
    /// control system has it — while git has no original for the file;
    /// `None` takes it back. Git's markers, where git has the file, win.
    pub fn set_base_text(&mut self, base: Option<String>) {
        if self.file_path().is_none() {
            return;
        }
        let cache = self
            .git
            .diff_cache
            .get_or_insert_with(termide_git::GitDiffCache::new);
        cache.set_fallback_original(base);
        if let Err(e) = cache.update_from_buffer(&self.buffer.to_string()) {
            log::warn!("diff against the base failed: {e}");
        }
    }

    /// Take in what the git workers finished (called on each tick): git's
    /// original with the markers against it, or a diff of the buffer after
    /// a pause in typing.
    ///
    /// Returns true if result was applied and needs_redraw should be set.
    pub fn check_git_diff_receiver(&mut self) -> bool {
        let mut applied = false;
        if let Some((version, rx)) = &self.git.diff_receiver {
            match rx.try_recv() {
                Ok(result) => {
                    let version = *version;
                    self.git.diff_receiver = None;
                    if let Some(cache) = self.git.diff_cache.as_mut() {
                        let outcome = cache.apply_async_result(result);
                        // Text typed while git was read, or a fallback
                        // original git leaves in place: diff it again.
                        if outcome == AsyncApplied::NeedsDiff
                            || version != self.buffer.edit_version()
                        {
                            self.start_buffer_diff();
                        }
                    }
                    applied = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.git.diff_receiver = None,
            }
        }
        if let Some((version, rx)) = &self.git.diff_job {
            match rx.try_recv() {
                Ok(diff) => {
                    // A diff of text edited since is moot: the edit asked
                    // for another one.
                    let current = *version == self.buffer.edit_version();
                    self.git.diff_job = None;
                    if let Some(cache) = self.git.diff_cache.as_mut().filter(|_| current) {
                        applied |= cache.apply_line_diff(diff);
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.git.diff_job = None,
            }
        }
        applied
    }

    /// Schedule git diff update with debounce (300ms delay)
    pub fn schedule_git_diff_update(&mut self) {
        if self.git.diff_cache.is_some() {
            self.git.update_pending = Some(Instant::now());
        }
    }

    /// Start the diff of the buffer once typing has paused for the debounce
    /// time; the diff itself runs on a worker.
    pub fn check_pending_git_diff_update(&mut self) {
        const DEBOUNCE: Duration = Duration::from_millis(300);
        let Some(pending) = self.git.update_pending else {
            return;
        };
        if pending.elapsed() < DEBOUNCE {
            return;
        }
        self.git.update_pending = None;
        // A load from git in flight diffs the text again when it lands.
        if self.git.diff_receiver.is_none() {
            self.start_buffer_diff();
        }
    }

    /// Check if the file was modified externally (outside of this editor)
    pub fn check_external_modification(&mut self) {
        // Skip check for remote files - temp file changes don't indicate external edits
        if self.file_state.is_remote() {
            return;
        }

        let Some(file_path) = self.buffer.file_path().map(Path::to_path_buf) else {
            return;
        };
        if !self.file_state.changed_on_disk(&file_path) {
            return;
        }
        // A buffer without unsaved work follows the file, as VS Code, Zed and
        // JetBrains do; one with unsaved work keeps it and shows the conflict
        // until the user reloads or saves elsewhere.
        if self.buffer.is_modified() {
            self.file_state.external_change_detected = true;
        } else if let Err(error) = self.reload_from_disk() {
            // A file grown past the size limit lands here too: the buffer
            // keeps the old text and shows the conflict.
            log::warn!("cannot reload {}: {error}", file_path.display());
            self.file_state.external_change_detected = true;
        }
    }

    /// Follow a change of the file's write permission: `p4 edit` or a
    /// `chmod +w` makes a read-only editor editable, `p4 revert` or a
    /// `chmod -w` makes it read-only again. Only a change is followed, so
    /// `Ctrl+E` holds until the permission changes next. A buffer with unsaved
    /// work is not made read-only under the user's hands. Returns whether
    /// the editor's mode changed.
    pub fn follow_disk_permissions(&mut self) -> bool {
        if self.file_state.is_remote() {
            return false;
        }
        let Some(last) = self.file_state.disk_read_only else {
            return false;
        };
        let Some(now) = self.buffer.file_path().and_then(file_io::file_readonly) else {
            return false;
        };
        if now == last {
            return false;
        }
        self.file_state.disk_read_only = Some(now);
        if now && self.buffer.is_modified() {
            return false;
        }
        let changed = self.config.read_only != now;
        self.config.read_only = now;
        changed
    }

    /// Check if external modification was detected
    pub fn has_external_change(&self) -> bool {
        self.file_state.external_change_detected
    }
}
