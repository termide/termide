//! Local file copy and delete workers.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::conflict::generate_unique_path;
use super::{ConflictAction, ConflictContext, OperationWorker, CHUNK_SIZE};

/// Number of files between progress updates during scanning phase.
const PROGRESS_THROTTLE_FILES: usize = 50;

/// Create something at a hidden, uniquely named sibling of `dest` with
/// `make`, removed again on drop unless persisted.
///
/// A copy is written to such a sibling and renamed over `dest` only once
/// it is complete. So an approved overwrite never truncates the user's
/// file up front — a cancelled or failed copy removes only the sibling
/// and leaves the original intact — and the rename replaces a symlink at
/// `dest` instead of writing through it.
fn make_sibling<F>(
    dest: &Path,
    make: impl Fn(&Path) -> std::io::Result<F>,
) -> std::io::Result<tempfile::NamedTempFile<F>> {
    let dir = match dest.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let prefix = format!(
        ".{}.",
        dest.file_name().unwrap_or_default().to_string_lossy()
    );
    tempfile::Builder::new()
        .prefix(&prefix)
        .suffix(".termide-part")
        .make_in(dir, |path| make(path))
}

/// A new regular file next to `dest`, opened with `O_EXCL` so it never
/// follows a link either.
fn file_sibling(dest: &Path) -> std::io::Result<tempfile::NamedTempFile<File>> {
    make_sibling(dest, |path| {
        File::options().write(true).create_new(true).open(path)
    })
}

use crate::types::{
    OperationControl, OperationError, OperationPhase, OperationProgress, OperationResult,
};

/// How the destination of a local copy or move relates to its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DestinationOverlap {
    /// The paths are unrelated.
    None,
    /// The destination is the source entry itself (or a hard link to it):
    /// writing it would truncate the data being read.
    SameAsSource,
    /// The destination lies inside the source directory: a copy would
    /// recurse into its own output.
    InsideSource,
}

/// Classify `dest` against `source` before anything is written.
///
/// `dest` is the final entry path (not its parent directory) and may not
/// exist yet. Symlinked ancestors are resolved on both sides.
pub fn destination_overlap(source: &Path, dest: &Path) -> DestinationOverlap {
    if is_same_entry(source, dest) {
        return DestinationOverlap::SameAsSource;
    }
    let is_real_dir = fs::symlink_metadata(source)
        .map(|m| m.is_dir())
        .unwrap_or(false);
    if !is_real_dir {
        return DestinationOverlap::None;
    }
    match (dunce::canonicalize(source), canonicalize_lenient(dest)) {
        (Ok(source), Some(dest)) if dest.starts_with(&source) => DestinationOverlap::InsideSource,
        _ => DestinationOverlap::None,
    }
}

/// Whether both paths name the same directory entry, without following a
/// final symlink (a link copied next to itself is a distinct entry).
fn is_same_entry(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::symlink_metadata(a), fs::symlink_metadata(b)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (dunce::canonicalize(a), dunce::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
}

/// Whether `dest` is `source` itself under a name that differs only in
/// letter case, on a file system that takes both for one: a move there is a
/// rename.
///
/// Two hard links to one file are both listed in their directory, so on a
/// file system that tells the names apart they are not taken for one.
pub fn is_case_rename(source: &Path, dest: &Path) -> bool {
    let (Some(from), Some(to), Some(parent)) =
        (source.file_name(), dest.file_name(), dest.parent())
    else {
        return false;
    };
    if from == to
        || from.to_string_lossy().to_lowercase() != to.to_string_lossy().to_lowercase()
        || !is_same_entry(source, dest)
    {
        return false;
    }
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    // Unreadable, the directory cannot tell: the entry stays as it is.
    fs::read_dir(parent)
        .and_then(|mut entries| {
            entries.try_fold(true, |free, entry| Ok(free && entry?.file_name() != to))
        })
        .unwrap_or(false)
}

/// Canonicalize the longest existing prefix of `path` and append the rest.
fn canonicalize_lenient(path: &Path) -> Option<PathBuf> {
    let mut missing = Vec::new();
    let mut current = path;
    loop {
        if let Ok(mut resolved) = dunce::canonicalize(current) {
            resolved.extend(missing.iter().rev());
            return Some(resolved);
        }
        missing.push(current.file_name()?);
        current = current.parent()?;
    }
}

/// Progress of a copy at `source`, with the speed and the time left
/// reckoned from `start_time`.
fn transfer_progress(
    source: &Path,
    bytes_copied: u64,
    total_bytes: u64,
    files_copied: usize,
    total_files: usize,
    start_time: Instant,
) -> OperationProgress {
    let elapsed = start_time.elapsed().as_secs_f64();
    let speed_bps = if elapsed > 0.0 {
        bytes_copied as f64 / elapsed
    } else {
        0.0
    };
    let remaining_bytes = total_bytes.saturating_sub(bytes_copied);
    let eta_seconds = (speed_bps > 0.0).then(|| (remaining_bytes as f64 / speed_bps) as u64);
    OperationProgress {
        phase: OperationPhase::Transferring,
        bytes_transferred: bytes_copied,
        total_bytes,
        files_completed: files_copied,
        total_files,
        current_item: source
            .file_name()
            .and_then(|n| n.to_str())
            .map(String::from),
        speed_bps,
        eta_seconds,
        individual_file_bytes: 0,
        individual_file_total: 0,
    }
}

/// Whether a failed `rename` means source and destination are on different
/// filesystems, so a move has to fall back to copy + delete. std reports
/// EXDEV (Unix) and ERROR_NOT_SAME_DEVICE (Windows) as `CrossesDevices`.
/// Off Unix, `Other` is kept as well: errors std does not map (some
/// network redirectors) land there, and the fallback is safe for them.
fn is_cross_device(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::CrossesDevices
        || (cfg!(not(unix)) && e.kind() == std::io::ErrorKind::Other)
}

/// Whether a source (of lstat `metadata`) is a real folder and `dest` a real
/// folder already there, so a move into it has to merge.
fn merges_into_directory(metadata: &fs::Metadata, dest: &Path) -> bool {
    metadata.is_dir()
        && !metadata.is_symlink()
        && fs::symlink_metadata(dest).is_ok_and(|m| m.is_dir() && !m.is_symlink())
}

/// Access and modification times of `metadata` (from lstat).
fn source_times(metadata: &fs::Metadata) -> (filetime::FileTime, filetime::FileTime) {
    (
        filetime::FileTime::from_last_access_time(metadata),
        filetime::FileTime::from_last_modification_time(metadata),
    )
}

/// Best-effort: give the copied directory `dest` the permission bits and
/// times of `source`, so a copy or a cross-device move keeps them.
fn copy_dir_attributes(source: &Path, dest: &Path) {
    let metadata = match fs::symlink_metadata(source) {
        Ok(m) => m,
        Err(e) => {
            log::warn!("failed to read attributes of {source:?}: {e}");
            return;
        }
    };
    if let Err(e) = fs::set_permissions(dest, metadata.permissions()) {
        log::warn!("failed to preserve permissions on {dest:?}: {e}");
    }
    let (atime, mtime) = source_times(&metadata);
    if let Err(e) = filetime::set_file_times(dest, atime, mtime) {
        log::warn!("failed to preserve times on {dest:?}: {e}");
    }
}

/// The progress of one copy, threaded through the recursion: its controls,
/// where it reports, and the running and total counts it reports.
struct CopyRun<'a> {
    control: &'a OperationControl,
    progress_tx: &'a mpsc::Sender<OperationProgress>,
    bytes_copied: &'a mut u64,
    total_bytes: u64,
    files_copied: &'a mut usize,
    total_files: usize,
    start_time: Instant,
}

impl CopyRun<'_> {
    /// Report the transfer at `source`.
    fn report(&self, source: &Path) {
        let _ = self.progress_tx.send(transfer_progress(
            source,
            *self.bytes_copied,
            self.total_bytes,
            *self.files_copied,
            self.total_files,
            self.start_time,
        ));
    }
}

/// Worker for local file/directory copy operations.
pub struct LocalCopyWorker {
    /// Source paths.
    sources: Vec<PathBuf>,
    /// Destination path.
    destination: PathBuf,
    /// Whether to delete source after copy (move).
    is_move: bool,
    /// When the copy last reported a file or folder done; see
    /// [`Self::entry_progress_due`].
    last_entry_progress: std::cell::Cell<Option<Instant>>,
}

/// How often a copy reports the files and folders it finishes: one message
/// per entry would allocate a name per entry for a tree of small ones.
const COPY_ENTRY_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

impl LocalCopyWorker {
    /// Create a new local copy worker.
    pub fn new(sources: Vec<PathBuf>, destination: PathBuf, is_move: bool) -> Self {
        Self {
            sources,
            destination,
            is_move,
            last_entry_progress: std::cell::Cell::new(None),
        }
    }

    /// Whether a finished file or folder is to be reported: the first one
    /// and then one per [`COPY_ENTRY_PROGRESS_INTERVAL`]. Empty files,
    /// links and folders carry no chunk of data, so without this a tree of
    /// them would keep showing the scan until the copy ends.
    fn entry_progress_due(&self) -> bool {
        let due = self
            .last_entry_progress
            .get()
            .is_none_or(|t| t.elapsed() >= COPY_ENTRY_PROGRESS_INTERVAL);
        if due {
            self.last_entry_progress.set(Some(Instant::now()));
        }
        due
    }

    /// Scan directory to count files and total size with progress reporting.
    fn scan_directory(
        &self,
        path: &Path,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
        accumulated_files: &mut usize,
        accumulated_bytes: &mut u64,
    ) -> Result<(), OperationError> {
        control.check_cancelled()?;

        for entry in fs::read_dir(path)? {
            control.check_cancelled()?;
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;

            if metadata.is_dir() && !metadata.is_symlink() {
                self.scan_directory(
                    &entry.path(),
                    control,
                    progress_tx,
                    accumulated_files,
                    accumulated_bytes,
                )?;
            } else {
                *accumulated_files += 1;
                if !metadata.is_symlink() {
                    *accumulated_bytes += metadata.len();
                }

                if (*accumulated_files).is_multiple_of(PROGRESS_THROTTLE_FILES) {
                    let _ = progress_tx.send(OperationProgress::scanning_details(
                        *accumulated_files,
                        *accumulated_bytes,
                        Some(path.to_string_lossy().into_owned()),
                    ));
                }
            }
        }

        Ok(())
    }

    /// Copy a single file with progress.
    fn copy_file(
        &self,
        source: &Path,
        dest: &Path,
        run: &mut CopyRun<'_>,
    ) -> Result<(), OperationError> {
        let control = run.control;
        control.check_cancelled()?;
        control.wait_if_paused()?;

        let metadata = fs::symlink_metadata(source)?;

        if metadata.is_symlink() {
            // Copy symlink: create it next to `dest`, then rename it over
            // whatever is there (a plain `symlink` fails with EEXIST when
            // overwriting).
            #[cfg(unix)]
            {
                let link_target = fs::read_link(source)?;
                make_sibling(dest, |path| std::os::unix::fs::symlink(&link_target, path))?
                    .persist(dest)
                    .map_err(|e| e.error)?;
                let (atime, mtime) = source_times(&metadata);
                if let Err(e) = filetime::set_symlink_file_times(dest, atime, mtime) {
                    log::debug!("failed to preserve times on link {dest:?}: {e}");
                }
            }
            #[cfg(not(unix))]
            {
                fs::copy(source, dest)?;
            }
            *run.files_copied += 1;
        } else if !metadata.is_file() {
            // Opening a FIFO blocks until a writer comes; a device such as
            // /dev/zero never ends; a socket cannot be opened at all.
            return Err(OperationError::SpecialFile(source.to_path_buf()));
        } else {
            // Copy regular file with chunked reading
            let file_size = metadata.len();
            let mut source_file = File::open(source)?;
            // Removed on every early return (cancel, error, size mismatch);
            // `dest` itself is untouched until the final rename.
            let mut dest_file = file_sibling(dest)?;

            let mut buffer = vec![0u8; CHUNK_SIZE];
            let mut file_bytes_copied = 0u64;

            loop {
                control.check_cancelled()?;
                control.wait_if_paused()?;

                let bytes_read = source_file.read(&mut buffer)?;
                if bytes_read == 0 {
                    break;
                }

                dest_file.as_file_mut().write_all(&buffer[..bytes_read])?;
                file_bytes_copied += bytes_read as u64;
                *run.bytes_copied += bytes_read as u64;

                run.report(source);
            }

            *run.files_copied += 1;

            // Verify file size
            if file_bytes_copied != file_size {
                return Err(OperationError::Io(std::io::Error::other(format!(
                    "File size mismatch for {}: expected {}, got {}",
                    source.display(),
                    file_size,
                    file_bytes_copied
                ))));
            }

            // Preserve permissions from source
            #[cfg(unix)]
            {
                use std::os::unix::fs::{MetadataExt, PermissionsExt};
                let perms = std::fs::Permissions::from_mode(metadata.mode() & 0o7777);
                if let Err(e) = dest_file.as_file().set_permissions(perms) {
                    log::warn!("failed to preserve permissions on {dest:?}: {e}");
                }
            }

            let (atime, mtime) = source_times(&metadata);
            if let Err(e) =
                filetime::set_file_handle_times(dest_file.as_file(), Some(atime), Some(mtime))
            {
                log::warn!("failed to preserve times on {dest:?}: {e}");
            }

            // The copy is complete: replace the destination in one step.
            dest_file.persist(dest).map_err(|e| e.error)?;
        }

        if self.entry_progress_due() {
            run.report(source);
        }

        Ok(())
    }

    /// Copy a directory recursively.
    fn copy_directory(
        &self,
        source: &Path,
        dest: &Path,
        run: &mut CopyRun<'_>,
        depth: usize,
    ) -> Result<(), OperationError> {
        let control = run.control;
        if depth > termide_vfs::MAX_RECURSION_DEPTH {
            return Err(OperationError::Invalid(format!(
                "Directory nesting too deep (> {})",
                termide_vfs::MAX_RECURSION_DEPTH
            )));
        }

        control.check_cancelled()?;
        control.wait_if_paused()?;

        // Create destination directory
        fs::create_dir_all(dest)?;
        if self.entry_progress_due() {
            run.report(source);
        }

        for entry in fs::read_dir(source)? {
            control.check_cancelled()?;
            let entry = entry?;
            let entry_path = entry.path();
            let dest_path = dest.join(entry.file_name());
            let metadata = fs::symlink_metadata(&entry_path)?;

            if metadata.is_dir() && !metadata.is_symlink() {
                self.copy_directory(&entry_path, &dest_path, run, depth + 1)?;
            } else {
                self.copy_file(&entry_path, &dest_path, run)?;
            }
        }

        // Only now: copying the contents changes the directory's times, and
        // a read-only mode would have refused them.
        copy_dir_attributes(source, dest);

        Ok(())
    }

    /// Walk every source to total up files and bytes for the progress bar.
    fn scan_sources(
        &self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
        total_files: &mut usize,
        total_bytes: &mut u64,
    ) -> Result<(), OperationError> {
        for source in &self.sources {
            control.check_cancelled()?;
            self.scan_source(source, control, progress_tx, total_files, total_bytes)?;
        }
        Ok(())
    }

    /// Total up one source, recursing into it when it is a real directory.
    fn scan_source(
        &self,
        source: &Path,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
        total_files: &mut usize,
        total_bytes: &mut u64,
    ) -> Result<(), OperationError> {
        let metadata = fs::symlink_metadata(source)?;
        if metadata.is_dir() && !metadata.is_symlink() {
            self.scan_directory(source, control, progress_tx, total_files, total_bytes)
        } else {
            *total_files += 1;
            if !metadata.is_symlink() {
                *total_bytes += metadata.len();
            }
            Ok(())
        }
    }
}

impl OperationWorker for LocalCopyWorker {
    fn execute(
        &mut self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
    ) -> OperationResult {
        // Default implementation without conflict checking
        self.execute_with_conflicts(control, progress_tx, None)
    }

    fn execute_with_conflicts(
        &mut self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
        mut conflict_ctx: Option<&mut ConflictContext>,
    ) -> OperationResult {
        let start_time = Instant::now();

        // Phase 1: Scan to get totals.
        //
        // A move inside one filesystem is one `rename` per source, so walking
        // the whole tree first — only to count files the operation will never
        // touch — can dominate it entirely (measured on a 35k-entry tree: 83ms
        // of scanning ahead of a 41µs rename). Moves therefore start with the
        // top-level count and gather real totals lazily: only a source that has
        // to fall back to copy+delete (cross-device) gets scanned, and only at
        // the moment its rename fails.
        let mut total_files: usize = 0;
        let mut total_bytes: u64 = 0;

        if self.is_move {
            total_files = self.sources.len();
        } else {
            let _ = progress_tx.send(OperationProgress::scanning());
            match self.scan_sources(control, progress_tx, &mut total_files, &mut total_bytes) {
                Ok(()) => {}
                Err(OperationError::Cancelled) => return OperationResult::Cancelled,
                Err(e) => return OperationResult::Failed(e.to_string()),
            }
            // Send final scanning progress before switching to transfer phase
            let _ = progress_tx.send(OperationProgress::scanning_details(
                total_files,
                total_bytes,
                None,
            ));
        }

        // Phase 2: Copy files
        let mut bytes_copied = 0u64;
        let mut files_copied = 0usize;
        let mut skipped_files = 0usize;
        // Track sources that were successfully copied (for move cleanup)
        let mut copied_sources: Vec<PathBuf> = Vec::new();

        for source in &self.sources {
            if control.is_cancelled() {
                return OperationResult::Cancelled;
            }

            let metadata = match fs::symlink_metadata(source) {
                Ok(m) => m,
                Err(e) => return OperationResult::Failed(e.to_string()),
            };

            // A folder's own name in other letters is a directory as well,
            // but nothing goes into it.
            let respelled = self.is_move
                && self.sources.len() == 1
                && is_case_rename(source, &self.destination);
            let dest = if !respelled && (self.destination.is_dir() || self.sources.len() > 1) {
                self.destination
                    .join(source.file_name().unwrap_or_default())
            } else {
                self.destination.clone()
            };

            let overlap = destination_overlap(source, &dest);
            if overlap == DestinationOverlap::InsideSource {
                return OperationResult::Failed(
                    OperationError::DestinationInsideSource(source.clone()).to_string(),
                );
            }
            let respelled = respelled || (self.is_move && is_case_rename(source, &dest));
            if overlap == DestinationOverlap::SameAsSource && self.is_move && !respelled {
                // Moving an entry onto itself leaves it where it is.
                files_copied += 1;
                continue;
            }

            // Check for conflict at top level before copying
            // Determine final destination (may be renamed)
            let final_dest = if respelled {
                dest
            } else if overlap == DestinationOverlap::SameAsSource {
                // Overwriting the source with itself would truncate it, so a
                // copy into its own directory gets a fresh name instead.
                generate_unique_path(&dest)
            } else if let Some(ref mut ctx) = conflict_ctx {
                let remaining = total_files.saturating_sub(files_copied + skipped_files);
                match ctx.check_conflict(source, &dest, remaining) {
                    Ok(ConflictAction::Proceed) => dest.clone(),
                    Ok(ConflictAction::Skip) => {
                        // Skip this item
                        skipped_files += 1;
                        continue;
                    }
                    Ok(ConflictAction::RenameAs(new_dest)) => new_dest,
                    Err(OperationError::Cancelled) => return OperationResult::Cancelled,
                    Err(e) => return OperationResult::Failed(e.to_string()),
                }
            } else {
                dest.clone()
            };

            // For move: try fs::rename first (atomic, preserves all metadata)
            // Falls back to copy+delete on cross-device moves (EXDEV)
            if self.is_move {
                match fs::rename(source, &final_dest) {
                    Ok(()) => {
                        files_copied += 1;
                        if !metadata.is_symlink() {
                            bytes_copied += metadata.len();
                        }
                        let _ = progress_tx.send(OperationProgress {
                            phase: OperationPhase::Transferring,
                            bytes_transferred: bytes_copied,
                            total_bytes,
                            files_completed: files_copied,
                            total_files,
                            current_item: source
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(String::from),
                            speed_bps: 0.0,
                            eta_seconds: None,
                            individual_file_bytes: 0,
                            individual_file_total: 0,
                        });
                        // Already moved — no need to track for delete phase
                        continue;
                    }
                    // Cross-device, or a folder moved with Overwrite onto a
                    // folder that is there already (`rename` takes only an
                    // empty one): fall through to copy+delete, merging into
                    // it as a copy does. The source goes only once all of it
                    // is copied. This source really will be walked, so
                    // account for it now: drop the placeholder count of 1
                    // and scan it for real.
                    Err(e)
                        if is_cross_device(&e) || merges_into_directory(&metadata, &final_dest) =>
                    {
                        total_files = total_files.saturating_sub(1);
                        match self.scan_source(
                            source,
                            control,
                            progress_tx,
                            &mut total_files,
                            &mut total_bytes,
                        ) {
                            Ok(()) => {}
                            Err(OperationError::Cancelled) => return OperationResult::Cancelled,
                            Err(e) => return OperationResult::Failed(e.to_string()),
                        }
                    }
                    Err(e) => return OperationResult::Failed(e.to_string()),
                }
            }

            let mut run = CopyRun {
                control,
                progress_tx,
                bytes_copied: &mut bytes_copied,
                total_bytes,
                files_copied: &mut files_copied,
                total_files,
                start_time,
            };
            let result = if metadata.is_dir() && !metadata.is_symlink() {
                self.copy_directory(source, &final_dest, &mut run, 0)
            } else {
                self.copy_file(source, &final_dest, &mut run)
            };

            match result {
                Ok(()) => {
                    copied_sources.push(source.clone());
                }
                Err(OperationError::Cancelled) => return OperationResult::Cancelled,
                Err(e) => return OperationResult::Failed(e.to_string()),
            }
        }

        // Phase 3: Delete source if move (only for successfully copied sources)
        if self.is_move && !copied_sources.is_empty() {
            let _ = progress_tx.send(OperationProgress {
                phase: OperationPhase::Cleaning,
                bytes_transferred: bytes_copied,
                total_bytes,
                files_completed: files_copied,
                total_files,
                current_item: None,
                speed_bps: 0.0,
                eta_seconds: None,
                individual_file_bytes: 0,
                individual_file_total: 0,
            });

            for source in &copied_sources {
                if control.is_cancelled() {
                    return OperationResult::Cancelled;
                }

                let result = if source.is_dir() {
                    fs::remove_dir_all(source)
                } else {
                    fs::remove_file(source)
                };

                if let Err(e) = result {
                    return OperationResult::Failed(format!(
                        "Failed to delete source {}: {}",
                        source.display(),
                        e
                    ));
                }
            }
        }

        // Complete
        let _ = progress_tx.send(OperationProgress::completed(
            bytes_copied,
            files_copied,
            total_files,
        ));

        if skipped_files > 0 {
            OperationResult::PartialSuccess {
                completed: files_copied,
                skipped: skipped_files,
                failed: 0,
                failed_files: Vec::new(),
            }
        } else {
            OperationResult::SuccessWithPath(self.destination.clone())
        }
    }
}

/// Worker for local file/directory delete operations.
pub struct LocalDeleteWorker {
    /// Paths to delete.
    paths: Vec<PathBuf>,
}

/// How often a delete reports progress. Deleting is thousands of tiny syscalls;
/// a message per file costs an allocation on the worker and a clone on the UI
/// thread for an update nobody can read.
const DELETE_PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Progress message for a delete, with the fields deletion never fills in.
fn delete_progress(
    files_deleted: usize,
    total_files: usize,
    current: Option<PathBuf>,
) -> OperationProgress {
    OperationProgress {
        phase: OperationPhase::Cleaning,
        bytes_transferred: 0,
        total_bytes: 0,
        files_completed: files_deleted,
        total_files,
        current_item: current.map(|p| p.display().to_string()),
        speed_bps: 0.0,
        eta_seconds: None,
        individual_file_bytes: 0,
        individual_file_total: 0,
    }
}

impl LocalDeleteWorker {
    /// Create a new local delete worker.
    pub fn new(paths: Vec<PathBuf>) -> Self {
        Self { paths }
    }

    /// Count files in directory.
    ///
    /// Uses the file type `read_dir` already carries instead of a `stat` per
    /// entry — on Linux the kernel returns it with the directory entry, which
    /// made counting a 35k-entry tree 84ms → 12ms. `DirEntry::file_type` does
    /// not follow symlinks, so a link still counts as one entry rather than
    /// being descended into.
    fn count_files(
        &self,
        path: &Path,
        control: &OperationControl,
    ) -> Result<usize, OperationError> {
        control.check_cancelled()?;

        let mut count = 0;
        for entry in fs::read_dir(path)? {
            control.check_cancelled()?;
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                count += self.count_files(&entry.path(), control)?;
            } else {
                count += 1;
            }
        }
        // Count directory itself
        count += 1;
        Ok(count)
    }

    /// Delete directory recursively with progress.
    ///
    /// Progress is throttled: one update per file meant an allocated path
    /// string and a channel message per entry, all of it cloned again on the UI
    /// thread — 35k messages for a 35k-entry tree, none of which a human can
    /// read. A tick every [`DELETE_PROGRESS_INTERVAL`] keeps the panel live at
    /// a few messages per second instead.
    fn delete_directory(
        &self,
        path: &Path,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
        files_deleted: &mut usize,
        total_files: usize,
        last_progress: &mut Instant,
    ) -> Result<(), OperationError> {
        control.check_cancelled()?;
        control.wait_if_paused()?;

        for entry in fs::read_dir(path)? {
            control.check_cancelled()?;
            let entry = entry?;

            if entry.file_type()?.is_dir() {
                self.delete_directory(
                    &entry.path(),
                    control,
                    progress_tx,
                    files_deleted,
                    total_files,
                    last_progress,
                )?;
            } else {
                let entry_path = entry.path();
                fs::remove_file(&entry_path)?;
                *files_deleted += 1;
                if last_progress.elapsed() >= DELETE_PROGRESS_INTERVAL {
                    *last_progress = Instant::now();
                    let _ = progress_tx.send(delete_progress(
                        *files_deleted,
                        total_files,
                        Some(entry_path),
                    ));
                }
            }
        }

        fs::remove_dir(path)?;
        *files_deleted += 1;

        Ok(())
    }
}

impl OperationWorker for LocalDeleteWorker {
    fn execute(
        &mut self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
    ) -> OperationResult {
        // Phase 1: Count files
        let _ = progress_tx.send(OperationProgress::scanning());

        let mut total_files = 0;
        for path in &self.paths {
            if control.is_cancelled() {
                return OperationResult::Cancelled;
            }

            let meta = fs::symlink_metadata(path).map_err(OperationError::Io);
            let is_real_dir = meta.as_ref().is_ok_and(|m| m.is_dir() && !m.is_symlink());
            if is_real_dir {
                match self.count_files(path, control) {
                    Ok(count) => total_files += count,
                    Err(OperationError::Cancelled) => return OperationResult::Cancelled,
                    Err(e) => return OperationResult::Failed(e.to_string()),
                }
            } else {
                total_files += 1;
            }
        }

        // Phase 2: Delete files
        let mut files_deleted = 0;
        let mut last_progress = Instant::now();
        for path in &self.paths {
            if control.is_cancelled() {
                return OperationResult::Cancelled;
            }

            let meta = fs::symlink_metadata(path).map_err(OperationError::Io);
            let is_real_dir = meta.as_ref().is_ok_and(|m| m.is_dir() && !m.is_symlink());
            let result = if is_real_dir {
                // Each top-level source reports once up front, so the panel
                // always names what is being deleted even for a fast subtree.
                let _ = progress_tx.send(delete_progress(
                    files_deleted,
                    total_files,
                    Some(path.clone()),
                ));
                self.delete_directory(
                    path,
                    control,
                    progress_tx,
                    &mut files_deleted,
                    total_files,
                    &mut last_progress,
                )
            } else {
                let _ = progress_tx.send(delete_progress(
                    files_deleted,
                    total_files,
                    Some(path.clone()),
                ));

                match fs::remove_file(path) {
                    Ok(()) => {
                        files_deleted += 1;
                        Ok(())
                    }
                    Err(e) => Err(OperationError::Io(e)),
                }
            };

            match result {
                Ok(()) => {}
                Err(OperationError::Cancelled) => return OperationResult::Cancelled,
                Err(e) => return OperationResult::Failed(e.to_string()),
            }
        }

        // Complete
        let _ = progress_tx.send(OperationProgress::completed(0, files_deleted, total_files));

        OperationResult::Success
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use tempfile::TempDir;

    fn tree(root: &Path) {
        fs::create_dir_all(root.join("sub/deeper")).unwrap();
        fs::write(root.join("a.txt"), b"a").unwrap();
        fs::write(root.join("sub/b.txt"), b"bb").unwrap();
        fs::write(root.join("sub/deeper/c.txt"), b"ccc").unwrap();
    }

    fn run(mut worker: impl OperationWorker) -> (OperationResult, Vec<OperationProgress>) {
        let control = OperationControl::new();
        let (tx, rx) = mpsc::channel();
        let result = worker.execute(&control, &tx);
        drop(tx);
        (result, rx.iter().collect())
    }

    /// Run a copy/move the way the batch flow does after "Overwrite":
    /// with a conflict context that never asks.
    fn run_overwriting(mut worker: LocalCopyWorker) -> OperationResult {
        use crate::types::{ConflictMode, OperationId};
        let control = OperationControl::new();
        let (tx, _rx) = mpsc::channel();
        let (event_tx, _events) = mpsc::channel();
        let (_resolution_tx, resolution_rx) = mpsc::channel();
        let mut ctx = ConflictContext {
            operation_id: OperationId::new(1),
            conflict_mode: ConflictMode::OverwriteAll,
            event_tx,
            resolution_rx,
        };
        worker.execute_with_conflicts(&control, &tx, Some(&mut ctx))
    }

    fn assert_success(result: &OperationResult) {
        assert!(result.is_success(), "{result:?}");
    }

    #[test]
    fn copy_onto_itself_keeps_the_source_and_renames_the_copy() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("notes.txt");
        fs::write(&file, b"precious").unwrap();

        // Destination given as the file itself and as its directory.
        assert_success(&run_overwriting(LocalCopyWorker::new(
            vec![file.clone()],
            file.clone(),
            false,
        )));
        assert_success(&run_overwriting(LocalCopyWorker::new(
            vec![file.clone()],
            tmp.path().to_path_buf(),
            false,
        )));

        assert_eq!(fs::read(&file).unwrap(), b"precious");
        assert_eq!(
            fs::read(tmp.path().join("notes (1).txt")).unwrap(),
            b"precious"
        );
        assert_eq!(
            fs::read(tmp.path().join("notes (2).txt")).unwrap(),
            b"precious"
        );
    }

    #[test]
    fn directory_copied_into_its_parent_gets_a_fresh_name() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("proj");
        tree(&source);

        assert_success(&run_overwriting(LocalCopyWorker::new(
            vec![source.clone()],
            tmp.path().to_path_buf(),
            false,
        )));

        assert_eq!(fs::read(source.join("sub/deeper/c.txt")).unwrap(), b"ccc");
        assert_eq!(
            fs::read(tmp.path().join("proj (1)/sub/deeper/c.txt")).unwrap(),
            b"ccc"
        );
    }

    #[test]
    fn move_onto_itself_is_a_no_op() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("notes.txt");
        fs::write(&file, b"precious").unwrap();
        let dir = tmp.path().join("proj");
        tree(&dir);

        assert_success(&run_overwriting(LocalCopyWorker::new(
            vec![file.clone(), dir.clone()],
            tmp.path().to_path_buf(),
            true,
        )));

        assert_eq!(fs::read(&file).unwrap(), b"precious");
        assert_eq!(fs::read(dir.join("sub/deeper/c.txt")).unwrap(), b"ccc");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Where the file system ignores case, the new spelling leads to the
    /// item itself; elsewhere this is an ordinary rename.
    #[test]
    fn a_move_that_changes_only_the_case_renames() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("readme.md");
        fs::write(&file, b"precious").unwrap();
        let dir = tmp.path().join("proj");
        tree(&dir);

        for (source, name) in [(file, "README.md"), (dir, "Proj")] {
            assert_success(&run_overwriting(LocalCopyWorker::new(
                vec![source],
                tmp.path().join(name),
                true,
            )));
        }

        assert_eq!(names(tmp.path()), ["Proj", "README.md"]);
        assert_eq!(fs::read(tmp.path().join("README.md")).unwrap(), b"precious");
        assert_eq!(
            fs::read(tmp.path().join("Proj/sub/deeper/c.txt")).unwrap(),
            b"ccc"
        );
    }

    /// A move onto another hard link to the file leaves both names, in the
    /// same letters or not.
    #[cfg(unix)]
    #[test]
    fn a_move_onto_a_hard_link_keeps_both_names() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("notes.txt");
        fs::write(&file, b"precious").unwrap();
        // Refused where the file system ignores case.
        let _ = fs::hard_link(&file, tmp.path().join("NOTES.txt"));
        fs::hard_link(&file, tmp.path().join("other.txt")).unwrap();
        let before = names(tmp.path());
        let move_to = |name: &str| {
            assert_success(&run_overwriting(LocalCopyWorker::new(
                vec![file.clone()],
                tmp.path().join(name),
                true,
            )));
        };

        for name in ["notes.txt", "other.txt"] {
            move_to(name);
            assert_eq!(names(tmp.path()), before, "{name}");
        }

        move_to("NOTES.txt");
        let after = names(tmp.path());
        if before.len() == 3 {
            assert_eq!(after, before);
        } else {
            assert_eq!(after, ["NOTES.txt", "other.txt"]);
        }
        for name in after {
            assert_eq!(fs::read(tmp.path().join(name)).unwrap(), b"precious");
        }
    }

    /// A folder moved with Overwrite onto a folder of the same name that
    /// holds files merges into it, as a copy does, and leaves no source;
    /// `rename` alone refused with "Directory not empty".
    #[test]
    fn move_overwriting_a_non_empty_directory_merges_into_it() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("src/proj");
        tree(&source);
        let dest_parent = tmp.path().join("dst");
        fs::create_dir_all(dest_parent.join("proj/sub")).unwrap();
        fs::write(dest_parent.join("proj/a.txt"), b"old").unwrap();
        fs::write(dest_parent.join("proj/kept.txt"), b"kept").unwrap();
        fs::write(dest_parent.join("proj/sub/b.txt"), b"old").unwrap();

        assert_success(&run_overwriting(LocalCopyWorker::new(
            vec![source.clone()],
            dest_parent.clone(),
            true,
        )));

        let merged = dest_parent.join("proj");
        assert_eq!(fs::read(merged.join("a.txt")).unwrap(), b"a");
        assert_eq!(fs::read(merged.join("sub/b.txt")).unwrap(), b"bb");
        assert_eq!(fs::read(merged.join("sub/deeper/c.txt")).unwrap(), b"ccc");
        assert_eq!(fs::read(merged.join("kept.txt")).unwrap(), b"kept");
        assert!(!source.exists(), "the moved folder is gone from its place");
    }

    /// When the merge cannot finish, the source stays whole.
    #[test]
    fn a_failed_merge_keeps_the_source() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("src/proj");
        tree(&source);
        let dest_parent = tmp.path().join("dst");
        // A file where the source has a folder: the copy cannot put it there.
        fs::create_dir_all(dest_parent.join("proj")).unwrap();
        fs::write(dest_parent.join("proj/sub"), b"file").unwrap();

        let result = run_overwriting(LocalCopyWorker::new(
            vec![source.clone()],
            dest_parent.clone(),
            true,
        ));

        assert!(!result.is_success(), "{result:?}");
        assert_eq!(fs::read(source.join("sub/deeper/c.txt")).unwrap(), b"ccc");
        assert_eq!(fs::read(source.join("a.txt")).unwrap(), b"a");
    }

    #[test]
    fn directory_into_its_own_subtree_is_refused() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("proj");
        tree(&source);

        for is_move in [false, true] {
            let result = run_overwriting(LocalCopyWorker::new(
                vec![source.clone()],
                source.join("sub"),
                is_move,
            ));
            assert!(matches!(result, OperationResult::Failed(_)), "{result:?}");
        }

        assert!(!source.join("sub/proj").exists());
        assert_eq!(fs::read(source.join("sub/deeper/c.txt")).unwrap(), b"ccc");
    }

    #[test]
    fn overlap_classification() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("proj");
        tree(&dir);
        let file = dir.join("a.txt");

        assert_eq!(
            destination_overlap(&file, &file),
            DestinationOverlap::SameAsSource
        );
        assert_eq!(
            destination_overlap(&dir, &dir.join("new/proj")),
            DestinationOverlap::InsideSource
        );
        assert_eq!(
            destination_overlap(&dir, &tmp.path().join("proj2")),
            DestinationOverlap::None
        );
        assert_eq!(
            destination_overlap(&file, &dir.join("b.txt")),
            DestinationOverlap::None
        );
    }

    /// A destination reached through a symlink into the source is still
    /// inside the source.
    #[cfg(unix)]
    #[test]
    fn overlap_sees_through_symlinked_ancestors() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path().join("proj");
        tree(&dir);
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(dir.join("sub"), &link).unwrap();

        assert_eq!(
            destination_overlap(&dir, &link.join("proj")),
            DestinationOverlap::InsideSource
        );
        assert_eq!(
            destination_overlap(&dir.join("a.txt"), &tmp.path().join("proj/../proj/a.txt")),
            DestinationOverlap::SameAsSource
        );
    }

    /// A failed copy over an existing file must leave the original intact
    /// and no temporary sibling behind. A FIFO source fails deterministically:
    /// it is refused as a special file, and must not be opened — the writer
    /// would otherwise feed the copy, and without one the open would block.
    #[cfg(unix)]
    #[test]
    fn failed_overwrite_keeps_the_original() {
        let tmp = TempDir::new().unwrap();
        let fifo = tmp.path().join("src");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(status.success());
        let writer = {
            let fifo = fifo.clone();
            std::thread::spawn(move || fs::write(fifo, b"surprise").unwrap())
        };
        let dest_dir = tmp.path().join("dest");
        fs::create_dir(&dest_dir).unwrap();
        fs::write(dest_dir.join("src"), b"original").unwrap();

        let result = run_overwriting(LocalCopyWorker::new(
            vec![fifo.clone()],
            dest_dir.clone(),
            false,
        ));
        // The copy left the FIFO alone; drain it so the writer finishes.
        assert_eq!(fs::read(&fifo).unwrap(), b"surprise");
        writer.join().unwrap();

        assert!(matches!(result, OperationResult::Failed(_)), "{result:?}");
        assert_eq!(fs::read(dest_dir.join("src")).unwrap(), b"original");
        assert_eq!(
            fs::read_dir(&dest_dir).unwrap().count(),
            1,
            "temp left behind"
        );
    }

    /// Overwriting a destination that is a symlink replaces the link; the
    /// file it points to is never written.
    #[cfg(unix)]
    #[test]
    fn overwrite_replaces_a_destination_symlink_instead_of_writing_through_it() {
        let tmp = TempDir::new().unwrap();
        let victim = tmp.path().join("victim");
        fs::write(&victim, b"keep").unwrap();
        let source = tmp.path().join("new.txt");
        fs::write(&source, b"new").unwrap();
        let dest = tmp.path().join("dest.txt");
        std::os::unix::fs::symlink(&victim, &dest).unwrap();

        assert_success(&run_overwriting(LocalCopyWorker::new(
            vec![source],
            dest.clone(),
            false,
        )));

        assert!(!fs::symlink_metadata(&dest).unwrap().is_symlink());
        assert_eq!(fs::read(&dest).unwrap(), b"new");
        assert_eq!(fs::read(&victim).unwrap(), b"keep");
    }

    /// Overwriting an existing entry with a symlink used to fail with EEXIST.
    #[cfg(unix)]
    #[test]
    fn overwrite_with_a_symlink_replaces_the_destination() {
        let tmp = TempDir::new().unwrap();
        let src_dir = tmp.path().join("src");
        let dest_dir = tmp.path().join("dest");
        fs::create_dir(&src_dir).unwrap();
        fs::create_dir(&dest_dir).unwrap();
        std::os::unix::fs::symlink("target.txt", src_dir.join("link")).unwrap();
        fs::write(dest_dir.join("link"), b"old").unwrap();

        assert_success(&run_overwriting(LocalCopyWorker::new(
            vec![src_dir.join("link")],
            dest_dir.clone(),
            false,
        )));

        assert_eq!(
            fs::read_link(dest_dir.join("link")).unwrap(),
            Path::new("target.txt")
        );
        assert_eq!(fs::read_dir(&dest_dir).unwrap().count(), 1);
    }

    /// Copies keep modification and access times on files, directories and
    /// links, and the permission bits of directories.
    #[test]
    fn copy_preserves_times_and_directory_permissions() {
        use filetime::{set_file_times, FileTime};
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("proj");
        tree(&source);
        let old = FileTime::from_unix_time(1_600_000_000, 0);
        let older = FileTime::from_unix_time(1_500_000_000, 0);
        set_file_times(source.join("a.txt"), older, old).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("a.txt", source.join("link")).unwrap();
            filetime::set_symlink_file_times(source.join("link"), older, old).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(source.join("sub"), fs::Permissions::from_mode(0o700)).unwrap();
        }
        set_file_times(source.join("sub"), older, old).unwrap();
        set_file_times(&source, older, old).unwrap();
        let dest_parent = tmp.path().join("dest");
        fs::create_dir(&dest_parent).unwrap();

        let (result, _) = run(LocalCopyWorker::new(
            vec![source],
            dest_parent.clone(),
            false,
        ));
        assert_success(&result);

        let copy = dest_parent.join("proj");
        for rel in ["a.txt", "sub", ""] {
            let meta = fs::metadata(copy.join(rel)).unwrap();
            assert_eq!(FileTime::from_last_modification_time(&meta), old, "{rel}");
        }
        // A file carries the access time it had before the copy read it.
        // (Directory access times move while the walk lists them.)
        let file = fs::metadata(copy.join("a.txt")).unwrap();
        assert_eq!(FileTime::from_last_access_time(&file), older);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let link = fs::symlink_metadata(copy.join("link")).unwrap();
            assert_eq!(FileTime::from_last_modification_time(&link), old);
            let mode = fs::metadata(copy.join("sub")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn cross_device_rename_errors_are_recognised() {
        use std::io::{Error, ErrorKind};
        assert!(is_cross_device(&Error::from(ErrorKind::CrossesDevices)));
        assert!(!is_cross_device(&Error::from(ErrorKind::PermissionDenied)));
        assert!(!is_cross_device(&Error::from(ErrorKind::NotFound)));
        #[cfg(unix)]
        assert!(is_cross_device(&Error::from_raw_os_error(18)));
        #[cfg(windows)]
        assert!(is_cross_device(&Error::from_raw_os_error(17))); // ERROR_NOT_SAME_DEVICE
    }

    #[test]
    fn delete_removes_the_whole_tree() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("target");
        tree(&target);

        let (result, updates) = run(LocalDeleteWorker::new(vec![target.clone()]));

        assert!(
            matches!(
                result,
                OperationResult::Success | OperationResult::SuccessWithPath(_)
            ),
            "{result:?}"
        );
        assert!(!target.exists());
        // 3 files + 3 directories (target, sub, deeper).
        let last = updates.last().expect("at least one progress update");
        assert_eq!(last.files_completed, 6);
        assert_eq!(last.total_files, 6);
    }

    /// Progress must not be one message per file: that allocated a path string
    /// per entry on the worker and cloned it again on the UI thread.
    #[test]
    fn delete_throttles_progress_updates() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("many");
        fs::create_dir_all(&target).unwrap();
        for i in 0..500 {
            fs::write(target.join(format!("f{i}.txt")), b"x").unwrap();
        }

        let (result, updates) = run(LocalDeleteWorker::new(vec![target.clone()]));

        assert!(
            matches!(
                result,
                OperationResult::Success | OperationResult::SuccessWithPath(_)
            ),
            "{result:?}"
        );
        assert!(!target.exists());
        assert!(
            updates.len() < 50,
            "expected a handful of throttled updates, got {} for 500 files",
            updates.len()
        );
    }

    /// A symlink to a directory is one entry to unlink, never a subtree to
    /// descend into — `DirEntry::file_type` must be read without following it.
    #[cfg(unix)]
    #[test]
    fn delete_does_not_follow_directory_symlinks() {
        let tmp = TempDir::new().unwrap();
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), b"keep").unwrap();

        let target = tmp.path().join("target");
        fs::create_dir_all(&target).unwrap();
        std::os::unix::fs::symlink(&outside, target.join("link")).unwrap();

        let (result, _) = run(LocalDeleteWorker::new(vec![target.clone()]));

        assert!(
            matches!(
                result,
                OperationResult::Success | OperationResult::SuccessWithPath(_)
            ),
            "{result:?}"
        );
        assert!(!target.exists());
        assert!(
            outside.join("keep.txt").exists(),
            "delete followed the symlink out of the tree"
        );
    }

    /// A move inside one filesystem is a rename per source, so it must not walk
    /// the tree first: the scan phase used to cost more than the whole move.
    #[test]
    fn move_within_filesystem_skips_the_scan_phase() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("source");
        tree(&source);
        let dest_parent = tmp.path().join("dest");
        fs::create_dir_all(&dest_parent).unwrap();

        let (result, updates) = run(LocalCopyWorker::new(
            vec![source.clone()],
            dest_parent.clone(),
            true,
        ));

        assert!(
            matches!(
                result,
                OperationResult::Success | OperationResult::SuccessWithPath(_)
            ),
            "{result:?}"
        );
        assert!(!source.exists(), "source should have been renamed away");
        assert!(dest_parent.join("source/sub/deeper/c.txt").exists());
        assert!(
            !updates
                .iter()
                .any(|u| matches!(u.phase, OperationPhase::Scanning)),
            "move scanned the tree before renaming it"
        );
    }

    /// Copying still needs the scan: the byte total drives the progress bar.
    #[test]
    fn copy_still_scans_for_totals() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("source");
        tree(&source);
        let dest_parent = tmp.path().join("dest");
        fs::create_dir_all(&dest_parent).unwrap();

        let (result, updates) = run(LocalCopyWorker::new(
            vec![source.clone()],
            dest_parent.clone(),
            false,
        ));

        assert!(
            matches!(
                result,
                OperationResult::Success | OperationResult::SuccessWithPath(_)
            ),
            "{result:?}"
        );
        assert!(source.exists(), "copy must leave the source in place");
        assert!(dest_parent.join("source/sub/deeper/c.txt").exists());
        // `scanning_details` reports the running count in `files_completed`.
        let scanned = updates
            .iter()
            .rfind(|u| matches!(u.phase, OperationPhase::Scanning))
            .expect("copy reports scanned totals");
        assert_eq!(scanned.files_completed, 3, "3 files in the fixture");
        assert_eq!(scanned.total_bytes, 1 + 2 + 3);
    }

    /// A tree of empty files and folders carries no chunk of data, yet the
    /// copy reports it under way rather than leaving the scan shown to its
    /// end; throttled, as the delete is.
    #[test]
    fn a_copy_of_empty_files_reports_the_transfer() {
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("empty");
        for i in 0..500 {
            let dir = source.join(format!("d{i}"));
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("f.txt"), b"").unwrap();
        }
        let dest_parent = tmp.path().join("dest");
        fs::create_dir_all(&dest_parent).unwrap();

        let (result, updates) = run(LocalCopyWorker::new(
            vec![source.clone()],
            dest_parent.clone(),
            false,
        ));

        assert!(
            matches!(
                result,
                OperationResult::Success | OperationResult::SuccessWithPath(_)
            ),
            "{result:?}"
        );
        assert!(dest_parent.join("empty/d499/f.txt").exists());
        let transfers = updates
            .iter()
            .filter(|u| matches!(u.phase, OperationPhase::Transferring))
            .count();
        assert!(transfers > 0, "the copy never left the scan");
        assert!(
            transfers < 50,
            "expected a handful of throttled updates, got {transfers} for 1000 entries"
        );
    }

    /// Cross-device moves fall back to copy+delete, and only then does the
    /// source get scanned — the totals must still add up for the progress bar.
    #[cfg(unix)]
    #[test]
    fn cross_device_move_falls_back_and_reports_totals() {
        // /dev/shm is a separate tmpfs on Linux; skip where it is missing.
        let other_fs = Path::new("/dev/shm");
        if !other_fs.is_dir() {
            return;
        }
        let source_root = other_fs.join(format!("termide-xdev-{}", std::process::id()));
        let _ = fs::remove_dir_all(&source_root);
        let source = source_root.join("source");
        tree(&source);

        let tmp = TempDir::new().unwrap();
        let dest_parent = tmp.path().join("dest");
        fs::create_dir_all(&dest_parent).unwrap();

        let (result, updates) = run(LocalCopyWorker::new(
            vec![source.clone()],
            dest_parent.clone(),
            true,
        ));
        let moved = dest_parent.join("source/sub/deeper/c.txt").exists();
        let source_gone = !source.exists();
        let _ = fs::remove_dir_all(&source_root);

        assert!(
            matches!(
                result,
                OperationResult::Success | OperationResult::SuccessWithPath(_)
            ),
            "{result:?}"
        );
        assert!(moved, "cross-device move did not copy the tree");
        assert!(source_gone, "cross-device move left the source behind");
        let last = updates.last().expect("progress updates");
        assert_eq!(last.total_files, 3, "placeholder count was not replaced");
    }

    /// A socket (like a pipe or a device) is refused with a clear error
    /// rather than opened: a FIFO would block the copy forever, /dev/zero
    /// would never end.
    #[cfg(unix)]
    #[test]
    fn special_files_are_refused() {
        let tmp = TempDir::new().unwrap();
        let socket = tmp.path().join("s.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let dest = tmp.path().join("dest");
        fs::create_dir(&dest).unwrap();

        let (result, _) = run(LocalCopyWorker::new(vec![socket], dest.clone(), false));
        match result {
            OperationResult::Failed(message) => {
                assert!(message.contains("not a regular file"), "{message}")
            }
            other => panic!("socket copy was not refused: {other:?}"),
        }
        assert!(fs::symlink_metadata(dest.join("s.sock")).is_err());
    }

    /// A dangling symlink at the destination is a conflict: with "skip all"
    /// it stays, and an auto-renamed copy does not take its name.
    #[cfg(unix)]
    #[test]
    fn a_dangling_destination_link_is_a_conflict() {
        use crate::types::{ConflictMode, OperationId};
        let tmp = TempDir::new().unwrap();
        let link = tmp.path().join("a.txt");
        std::os::unix::fs::symlink(tmp.path().join("gone"), &link).unwrap();
        let (event_tx, _events) = mpsc::channel();
        let (_resolution_tx, resolution_rx) = mpsc::channel();
        let mut ctx = ConflictContext {
            operation_id: OperationId::new(1),
            conflict_mode: ConflictMode::SkipAll,
            event_tx,
            resolution_rx,
        };
        assert!(matches!(
            ctx.check_conflict(Path::new("/src/a.txt"), &link, 0),
            Ok(ConflictAction::Skip)
        ));

        std::os::unix::fs::symlink(tmp.path().join("gone"), tmp.path().join("a (1).txt")).unwrap();
        assert_eq!(generate_unique_path(&link), tmp.path().join("a (2).txt"));
    }

    /// A conflict answered Rename with a name copies the item under that
    /// name beside the taken one, which keeps its content.
    #[test]
    fn a_conflict_answered_with_a_name_copies_under_it() {
        use crate::types::{ConflictMode, ConflictResolution, OperationEvent, OperationId};
        let tmp = TempDir::new().unwrap();
        let source = tmp.path().join("a.txt");
        fs::write(&source, b"new").unwrap();
        let dest = tmp.path().join("dest");
        fs::create_dir(&dest).unwrap();
        fs::write(dest.join("a.txt"), b"old").unwrap();

        let (event_tx, events) = mpsc::channel();
        let (resolution_tx, resolution_rx) = mpsc::channel();
        // Answers the conflict the way the app does once the name is typed.
        let answerer = std::thread::spawn(move || {
            let event = events.recv().unwrap();
            assert!(matches!(event, OperationEvent::ConflictDetected(..)));
            resolution_tx
                .send(ConflictResolution::Rename("a_new.txt".to_string()))
                .unwrap();
        });
        let mut ctx = ConflictContext {
            operation_id: OperationId::new(1),
            conflict_mode: ConflictMode::Ask,
            event_tx,
            resolution_rx,
        };
        let control = OperationControl::new();
        let (tx, _rx) = mpsc::channel();
        let mut worker = LocalCopyWorker::new(vec![source], dest.clone(), false);
        assert_success(&worker.execute_with_conflicts(&control, &tx, Some(&mut ctx)));
        answerer.join().unwrap();

        assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"old");
        assert_eq!(fs::read(dest.join("a_new.txt")).unwrap(), b"new");
    }

    /// A dangling symlink source is copied as the link itself.
    #[cfg(unix)]
    #[test]
    fn a_dangling_source_link_is_copied_as_a_link() {
        let tmp = TempDir::new().unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink("nowhere", &link).unwrap();
        let dest = tmp.path().join("dest");
        fs::create_dir(&dest).unwrap();

        let (result, _) = run(LocalCopyWorker::new(vec![link], dest.clone(), false));
        assert_success(&result);
        assert_eq!(
            fs::read_link(dest.join("link")).unwrap(),
            Path::new("nowhere")
        );
    }
}
