//! Cross-protocol copy/move worker.

use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;

use termide_vfs::{VfsManager, VfsPath};

use super::conflict::unique_path_where;
use super::{DestinationOverlap, DownloadWorker, OperationWorker, UploadWorker};
use crate::retry::RetryPolicy;
use crate::types::{
    OperationControl, OperationError, OperationPath, OperationPhase, OperationProgress,
    OperationResult,
};
/// Direction of cross-protocol transfer.
#[derive(Debug, Clone, Copy)]
pub enum CrossProtocolDirection {
    /// Download: Remote → Local
    Download,
    /// Upload: Local → Remote
    Upload,
    /// Remote to Remote (via temp file)
    RemoteToRemote,
}

/// Worker for cross-protocol copy/move operations.
///
/// Handles transfers between local and remote filesystems:
/// - Remote → Local: uses VFS download
/// - Local → Remote: uses VFS upload
/// - Remote → Remote: download to temp, then upload
pub struct CrossProtocolWorker {
    /// VFS manager for remote operations.
    vfs_manager: std::sync::Arc<VfsManager>,
    /// Source path.
    source: OperationPath,
    /// Destination path.
    destination: OperationPath,
    /// Whether to delete source after copy (move).
    is_move: bool,
    /// Transfer direction.
    direction: CrossProtocolDirection,
    /// Retry policy for network errors.
    retry_policy: RetryPolicy,
}

impl CrossProtocolWorker {
    /// Create a new cross-protocol worker.
    ///
    /// Automatically determines the transfer direction based on source/destination types.
    pub fn new(
        vfs_manager: std::sync::Arc<VfsManager>,
        source: OperationPath,
        destination: OperationPath,
        is_move: bool,
    ) -> Result<Self, OperationError> {
        let direction = match (&source, &destination) {
            (OperationPath::Remote(_), OperationPath::Local(_)) => CrossProtocolDirection::Download,
            (OperationPath::Local(_), OperationPath::Remote(_)) => CrossProtocolDirection::Upload,
            (OperationPath::Remote(_), OperationPath::Remote(_)) => {
                CrossProtocolDirection::RemoteToRemote
            }
            (OperationPath::Local(_), OperationPath::Local(_)) => {
                return Err(OperationError::Invalid(
                    "Use LocalCopyWorker for local-to-local transfers".to_string(),
                ));
            }
        };

        Ok(Self {
            vfs_manager,
            source,
            destination,
            is_move,
            direction,
            retry_policy: RetryPolicy::network(),
        })
    }

    /// Create with custom retry policy.
    pub fn with_retry_policy(
        vfs_manager: std::sync::Arc<VfsManager>,
        source: OperationPath,
        destination: OperationPath,
        is_move: bool,
        retry_policy: RetryPolicy,
    ) -> Result<Self, OperationError> {
        let mut worker = Self::new(vfs_manager, source, destination, is_move)?;
        worker.retry_policy = retry_policy;
        Ok(worker)
    }
}

impl OperationWorker for CrossProtocolWorker {
    fn execute(
        &mut self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
    ) -> OperationResult {
        match self.direction {
            CrossProtocolDirection::Download => self.execute_download(control, progress_tx),
            CrossProtocolDirection::Upload => self.execute_upload(control, progress_tx),
            CrossProtocolDirection::RemoteToRemote => {
                self.execute_remote_to_remote(control, progress_tx)
            }
        }
    }
}

impl CrossProtocolWorker {
    /// Execute download (remote → local).
    fn execute_download(
        &self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
    ) -> OperationResult {
        let remote_path = match &self.source {
            OperationPath::Remote(p) => p.clone(),
            _ => return OperationResult::Failed("Source must be remote for download".to_string()),
        };

        let local_path = match &self.destination {
            OperationPath::Local(p) => p.clone(),
            _ => {
                return OperationResult::Failed(
                    "Destination must be local for download".to_string(),
                )
            }
        };

        // Use DownloadWorker (pass false for is_move - we handle move ourselves)
        let mut worker = DownloadWorker::with_retry_policy(
            std::sync::Arc::clone(&self.vfs_manager),
            vec![remote_path.clone()],
            local_path,
            false, // is_move handled by CrossProtocolWorker
            self.retry_policy.clone(),
        );

        let result = worker.execute(control, progress_tx);

        // If move and successful, delete source
        if self.is_move && result.is_success() {
            if let Err(e) = self.delete_remote_source(&remote_path, control) {
                return OperationResult::Failed(
                    termide_i18n::t().op_move_source_not_deleted_fmt(&e.to_string()),
                );
            }
        }

        result
    }

    /// Execute upload (local → remote).
    fn execute_upload(
        &self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
    ) -> OperationResult {
        let local_path = match &self.source {
            OperationPath::Local(p) => p.clone(),
            _ => return OperationResult::Failed("Source must be local for upload".to_string()),
        };

        let remote_path = match &self.destination {
            OperationPath::Remote(p) => p.clone(),
            _ => {
                return OperationResult::Failed("Destination must be remote for upload".to_string())
            }
        };

        // It removes the source of a move itself: it knows what it left out.
        let mut worker = UploadWorker::with_retry_policy(
            std::sync::Arc::clone(&self.vfs_manager),
            vec![local_path],
            remote_path,
            self.is_move,
            self.retry_policy.clone(),
        );
        worker.execute(control, progress_tx)
    }

    /// Execute remote-to-remote transfer via temp file.
    fn execute_remote_to_remote(
        &self,
        control: &OperationControl,
        progress_tx: &mpsc::Sender<OperationProgress>,
    ) -> OperationResult {
        let source_path = match &self.source {
            OperationPath::Remote(p) => p.clone(),
            _ => return OperationResult::Failed("Source must be remote".to_string()),
        };

        let mut dest_path = match &self.destination {
            OperationPath::Remote(p) => p.clone(),
            _ => return OperationResult::Failed("Destination must be remote".to_string()),
        };

        // As `LocalCopyWorker` does. Without it a move whose rename the
        // server refuses would upload the item onto itself, then delete it.
        match remote_overlap(&source_path, &dest_path) {
            DestinationOverlap::None => {}
            DestinationOverlap::InsideSource => {
                return OperationResult::Failed(
                    OperationError::DestinationInsideSource(source_path.path).to_string(),
                );
            }
            DestinationOverlap::SameAsSource if self.is_move => return OperationResult::Success,
            DestinationOverlap::SameAsSource => {
                let source = source_path.with_path(normalized(&source_path.path));
                let free = unique_path_where(&source.path, |path| {
                    self.vfs_manager.exists(&source.with_path(path)).recv()
                });
                match free {
                    Ok(path) => dest_path = source.with_path(path),
                    Err(e) => return OperationResult::Failed(e.to_string()),
                }
            }
        }

        // Fast path: same connection move = server-side rename, no
        // bytes transferred. Renaming a 5 GB file shouldn't take any
        // longer than renaming a 5-byte one, so try this first whenever
        // it applies — fall back to download+upload only on error.
        if self.is_move && source_path.same_connection(&dest_path) {
            let _ = progress_tx.send(OperationProgress {
                phase: OperationPhase::Transferring,
                current_item: Some(format!(
                    "{} {}",
                    termide_i18n::t().op_activity_renaming(),
                    source_path
                        .path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                )),
                ..Default::default()
            });
            match self.vfs_manager.rename(&source_path, &dest_path).recv() {
                Ok(()) => return OperationResult::Success,
                // On a server that ignores case both names may be one file,
                // which the copy and delete below would lose.
                Err(e) if same_but_for_case(&source_path.path, &dest_path.path) => {
                    return OperationResult::Failed(e.to_string());
                }
                Err(e) => {
                    log::warn!(
                        "Server-side rename failed ({}), falling back to copy+delete",
                        e
                    );
                    // fall through to download+upload+delete path
                }
            }
        }

        // The intermediate copy lives in a directory of its own, removed
        // when `temp_dir` drops (also on early return and panic).
        let temp_dir = match transfer_temp_dir() {
            Ok(dir) => dir,
            Err(e) => {
                return OperationResult::Failed(
                    termide_i18n::t().op_temp_dir_failed_fmt(&e.to_string()),
                )
            }
        };

        let file_name = source_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("transfer_file");
        let temp_file = temp_dir.path().join(file_name);

        // Phase 1: Download to temp
        let _ = progress_tx.send(OperationProgress {
            phase: OperationPhase::Transferring,
            current_item: Some(format!(
                "{} {} (1/2)",
                termide_i18n::t().op_activity_downloading(),
                file_name
            )),
            ..Default::default()
        });

        let mut download_worker = DownloadWorker::with_retry_policy(
            std::sync::Arc::clone(&self.vfs_manager),
            vec![source_path.clone()],
            temp_file.clone(),
            false, // is_move handled by CrossProtocolWorker
            self.retry_policy.clone(),
        );

        let download_result = download_worker.execute(control, progress_tx);
        if !download_result.is_success() {
            return download_result;
        }

        if control.is_cancelled() {
            return OperationResult::Cancelled;
        }

        // Phase 2: Upload from temp
        let _ = progress_tx.send(OperationProgress {
            phase: OperationPhase::Transferring,
            current_item: Some(format!(
                "{} {} (2/2)",
                termide_i18n::t().op_activity_uploading(),
                file_name
            )),
            ..Default::default()
        });

        let mut upload_worker = UploadWorker::with_retry_policy(
            std::sync::Arc::clone(&self.vfs_manager),
            vec![temp_file],
            dest_path,
            false, // is_move handled by CrossProtocolWorker (temp files deleted separately)
            self.retry_policy.clone(),
        );

        let upload_result = upload_worker.execute(control, progress_tx);

        if !upload_result.is_success() {
            return upload_result;
        }

        // If move and successful, delete remote source
        if self.is_move {
            if let Err(e) = self.delete_remote_source(&source_path, control) {
                return OperationResult::Failed(
                    termide_i18n::t().op_move_source_not_deleted_fmt(&e.to_string()),
                );
            }
        }

        OperationResult::Success
    }

    /// Delete the remote source of a move, all of it transferred: a download
    /// that left entries out fails.
    fn delete_remote_source(
        &self,
        path: &VfsPath,
        control: &OperationControl,
    ) -> Result<(), OperationError> {
        super::poll_vfs_delete(self.vfs_manager.delete_recursive(path), control)
    }
}

/// `path` without `.`, `..` and trailing slashes, from its spelling alone:
/// the server is not asked about links on the way.
fn normalized(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other),
        }
    }
    result
}

/// Classify `dest` against `source` on a server, by name.
fn remote_overlap(source: &VfsPath, dest: &VfsPath) -> DestinationOverlap {
    if !source.same_connection(dest) {
        return DestinationOverlap::None;
    }
    let (source, dest) = (normalized(&source.path), normalized(&dest.path));
    if source == dest {
        DestinationOverlap::SameAsSource
    } else if dest.starts_with(&source) {
        DestinationOverlap::InsideSource
    } else {
        DestinationOverlap::None
    }
}

fn same_but_for_case(a: &Path, b: &Path) -> bool {
    let folded = |path: &Path| normalized(path).to_string_lossy().to_lowercase();
    folded(a) == folded(b)
}

/// A fresh, private (0700 on Unix), unpredictably named directory for one
/// remote-to-remote transfer. The manager runs several operations at
/// once, so a directory shared per process would be removed under the
/// others by whichever finishes first.
fn transfer_temp_dir() -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("termide_xfer_");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use termide_vfs::{
        ConnectOptions, ConnectionState, LocalFileSystem, VfsEntry, VfsError, VfsMetadata,
        VfsOperation, VfsProtocol, VfsProvider,
    };

    use super::*;

    #[test]
    fn every_transfer_gets_its_own_private_temp_dir() {
        let a = transfer_temp_dir().unwrap();
        let b = transfer_temp_dir().unwrap();
        assert_ne!(a.path(), b.path());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(a.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        let kept = b.path().to_path_buf();
        drop(a);
        assert!(kept.is_dir(), "dropping one leaves the other alone");
    }

    /// A server without a working rename whose files are local ones, at the
    /// same paths.
    struct NoRename;

    fn copy_tree(from: &Path, to: &Path) -> termide_vfs::VfsResult<()> {
        if !from.is_dir() {
            fs::copy(from, to)?;
            return Ok(());
        }
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    }

    fn at(path: &VfsPath) -> VfsPath {
        VfsPath::local(&path.path)
    }

    impl VfsProvider for NoRename {
        fn name(&self) -> &'static str {
            "no-rename"
        }
        fn connection_state(&self) -> ConnectionState {
            ConnectionState::Connected
        }
        fn connect(&mut self, _: ConnectOptions) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn disconnect(&mut self) {}
        fn list_dir(&self, p: &VfsPath) -> VfsOperation<Vec<VfsEntry>> {
            LocalFileSystem::new().list_dir(&at(p))
        }
        fn create_dir(&self, p: &VfsPath) -> VfsOperation<()> {
            LocalFileSystem::new().create_dir(&at(p))
        }
        fn create_dir_all(&self, p: &VfsPath) -> VfsOperation<()> {
            LocalFileSystem::new().create_dir_all(&at(p))
        }
        fn exists(&self, p: &VfsPath) -> VfsOperation<bool> {
            LocalFileSystem::new().exists(&at(p))
        }
        fn metadata(&self, p: &VfsPath) -> VfsOperation<VfsMetadata> {
            LocalFileSystem::new().metadata(&at(p))
        }
        fn read_file(&self, p: &VfsPath) -> VfsOperation<Vec<u8>> {
            LocalFileSystem::new().read_file(&at(p))
        }
        fn write_file(&self, p: &VfsPath, data: &[u8]) -> VfsOperation<()> {
            LocalFileSystem::new().write_file(&at(p), data)
        }
        fn create_file(&self, p: &VfsPath) -> VfsOperation<()> {
            LocalFileSystem::new().create_file(&at(p))
        }
        fn delete(&self, p: &VfsPath) -> VfsOperation<()> {
            LocalFileSystem::new().delete(&at(p))
        }
        fn delete_recursive(&self, p: &VfsPath) -> VfsOperation<()> {
            LocalFileSystem::new().delete_recursive(&at(p))
        }
        fn rename(&self, _: &VfsPath, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::error(VfsError::NotSupported("rename".into()))
        }
        fn copy(&self, from: &VfsPath, to: &VfsPath) -> VfsOperation<()> {
            LocalFileSystem::new().copy(&at(from), &at(to))
        }
        fn download(&self, p: &VfsPath, local: &Path) -> VfsOperation<PathBuf> {
            VfsOperation::ready(copy_tree(&p.path, local).map(|()| local.to_path_buf()))
        }
        fn upload(&self, local: &Path, p: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(copy_tree(local, &p.path))
        }
    }

    fn no_rename(connection: &VfsPath) -> std::sync::Arc<VfsManager> {
        let manager = std::sync::Arc::new(VfsManager::new());
        manager.insert_provider(connection, Box::new(NoRename));
        manager
    }

    /// A transfer between two spellings of paths under `dir` on [`NoRename`].
    fn transfer(source: VfsPath, dest: VfsPath, is_move: bool) -> OperationResult {
        let manager = no_rename(&source);
        run(
            manager,
            OperationPath::Remote(source),
            OperationPath::Remote(dest),
            is_move,
        )
    }

    fn run(
        manager: std::sync::Arc<VfsManager>,
        source: OperationPath,
        dest: OperationPath,
        is_move: bool,
    ) -> OperationResult {
        let mut worker = CrossProtocolWorker::with_retry_policy(
            manager,
            source,
            dest,
            is_move,
            RetryPolicy::no_retry(),
        )
        .unwrap();
        worker.execute(&OperationControl::new(), &mpsc::channel().0)
    }

    fn remote(path: impl AsRef<Path>) -> VfsPath {
        VfsPath::remote(VfsProtocol::Sftp, "host", path.as_ref()).with_username("me")
    }

    #[test]
    fn a_move_onto_itself_leaves_the_item_there() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "data").unwrap();
        let source = remote(&file);
        let mut spelled_out = source.clone();
        spelled_out.port = Some(22);
        spelled_out.host = Some("HOST".into());
        let mut no_user = source.clone();
        no_user.username = None;
        for dest in [
            source.clone(),
            remote(dir.path().join("./a.txt")),
            remote(dir.path().join("sub/../a.txt")),
            remote(format!("{}/", file.display())),
            spelled_out,
            no_user,
        ] {
            let result = transfer(source.clone(), dest.clone(), true);
            assert!(matches!(result, OperationResult::Success), "{dest:?}");
            assert_eq!(fs::read(&file).unwrap(), b"data", "{dest:?}");
        }
    }

    #[test]
    fn nothing_goes_into_itself() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.txt"), "data").unwrap();
        for is_move in [true, false] {
            for dest in ["folder/folder", "x/../folder/./sub/folder"] {
                let result = transfer(remote(&folder), remote(dir.path().join(dest)), is_move);
                let expected = OperationError::DestinationInsideSource(folder.clone()).to_string();
                assert!(
                    matches!(&result, OperationResult::Failed(e) if *e == expected),
                    "{dest}: {result:?}"
                );
                assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
            }
        }
    }

    #[test]
    fn a_copy_onto_itself_takes_the_next_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "data").unwrap();
        fs::write(dir.path().join("a (1).txt"), "other").unwrap();
        let result = transfer(remote(&file), remote(&file), false);
        assert!(result.is_success(), "{result:?}");
        assert_eq!(fs::read(&file).unwrap(), b"data");
        assert_eq!(fs::read(dir.path().join("a (1).txt")).unwrap(), b"other");
        assert_eq!(fs::read(dir.path().join("a (2).txt")).unwrap(), b"data");
    }

    /// `A.txt` may be `a.txt` to the server: a rename it refuses is an
    /// error, not a copy over the file and its deletion.
    #[test]
    fn a_refused_change_of_case_is_not_copied_and_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "data").unwrap();
        let result = transfer(remote(&file), remote(dir.path().join("A.txt")), true);
        assert!(matches!(result, OperationResult::Failed(_)), "{result:?}");
        assert_eq!(fs::read(&file).unwrap(), b"data");
    }

    /// Neighbours sharing a prefix are different items: the move falls back
    /// to a copy and a delete.
    #[test]
    fn a_move_elsewhere_still_goes_without_a_rename() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        fs::write(&file, "data").unwrap();
        let result = transfer(remote(&file), remote(dir.path().join("a.txt.old")), true);
        assert!(result.is_success(), "{result:?}");
        assert!(!file.exists());
        assert_eq!(fs::read(dir.path().join("a.txt.old")).unwrap(), b"data");
    }

    fn folder_at(path: &Path) {
        fs::create_dir_all(path.join("sub")).unwrap();
        fs::write(path.join("sub/a.txt"), "data").unwrap();
    }

    /// A server's plain delete refuses a directory that holds something.
    #[test]
    fn a_folder_moved_off_a_server_is_gone_from_it() {
        let dir = tempfile::tempdir().unwrap();
        let (source, there) = (dir.path().join("folder"), dir.path().join("there"));

        folder_at(&source);
        let result = transfer(remote(&source), remote(&there), true);
        assert!(result.is_success(), "{result:?}");
        assert!(!source.exists());
        assert_eq!(fs::read(there.join("sub/a.txt")).unwrap(), b"data");

        folder_at(&source);
        let here = dir.path().join("here");
        let result = run(
            no_rename(&remote(&source)),
            OperationPath::Remote(remote(&source)),
            OperationPath::local(&here),
            true,
        );
        assert!(result.is_success(), "{result:?}");
        assert!(!source.exists());
        assert_eq!(fs::read(here.join("sub/a.txt")).unwrap(), b"data");

        folder_at(&source);
        let mut worker = DownloadWorker::new(
            no_rename(&remote(&source)),
            vec![remote(&source)],
            dir.path().join("downloaded"),
            true,
        );
        let result = worker.execute(&OperationControl::new(), &mpsc::channel().0);
        assert!(result.is_success(), "{result:?}");
        assert!(!source.exists());
    }

    /// Deleting recursively must not take what the download left behind.
    #[test]
    fn a_folder_that_did_not_arrive_whole_stays_on_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("folder");
        folder_at(&source);
        // A folder where the file goes: the copy fails half way.
        let there = dir.path().join("there");
        fs::create_dir_all(there.join("sub/a.txt")).unwrap();

        let result = transfer(remote(&source), remote(&there), true);

        assert!(matches!(result, OperationResult::Failed(_)), "{result:?}");
        assert_eq!(fs::read(source.join("sub/a.txt")).unwrap(), b"data");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_moved_to_a_server_is_gone_from_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (source, there) = (dir.path().join("folder"), dir.path().join("there"));
        let outside = dir.path().join("outside");
        folder_at(&outside);
        let upload = || {
            run(
                no_rename(&remote(&there)),
                OperationPath::local(&source),
                OperationPath::Remote(remote(&there)),
                true,
            )
        };

        folder_at(&source);
        let result = upload();
        assert!(matches!(result, OperationResult::Success), "{result:?}");
        assert!(!source.exists());
        assert_eq!(fs::read(there.join("sub/a.txt")).unwrap(), b"data");

        // A link in it stays, and the move says so.
        folder_at(&source);
        std::os::unix::fs::symlink(&outside, source.join("link")).unwrap();
        let result = upload();
        assert!(
            matches!(&result, OperationResult::PartialSuccess { failed_files, .. }
                if failed_files[0].contains("1 entries stay")),
            "{result:?}"
        );
        assert!(source.join("link").is_symlink());
        assert_eq!(fs::read(outside.join("sub/a.txt")).unwrap(), b"data");
    }
}
