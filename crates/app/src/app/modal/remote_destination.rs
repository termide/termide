//! Where a copy or move lands on a server, found out off the UI thread.
//!
//! Before an item goes to a remote destination the server is asked whether
//! the destination is a directory and whether something already has the
//! item's name there: one or two round trips, which over a slow link or to
//! a server that stopped answering froze the screen. They now run on a
//! thread of their own; the tick takes the answer and carries on with what
//! was waiting for it ([`AfterResolve`]), while the panels showing the
//! server say so in their title.

use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use termide_file_ops::{OperationId, OperationPath};
use termide_vfs::{VfsManager, VfsPath};

use super::super::App;
use super::batch_handler::RemoteBatchTarget;
use crate::state::{BatchOperation, BatchOperationType, PendingBatchUpload};
use crate::PanelExt;

/// The error when the resolving thread ended without an answer, which only
/// a bug in it can cause.
const RESOLVE_FAILED: &str = "the destination could not be resolved";

/// What waits for a destination on a server.
pub(in crate::app::modal) enum AfterResolve {
    /// The first file of an upload from the local disk: ask about a taken
    /// name, or start the upload.
    FirstUpload {
        operation_type: BatchOperationType,
        sources: Vec<PathBuf>,
        remote_url: String,
        vfs_manager: Arc<VfsManager>,
    },
    /// A single entry copied or moved between servers, or on one.
    RemoteToRemote(RemoteToRemoteCopy),
    /// The current item of the running batch:
    /// with `ask`, a taken name is settled as the batch's conflict mode
    /// says; without, the user already chose to overwrite it.
    BatchItem {
        target: RemoteBatchTarget,
        source: PathBuf,
        ask: bool,
    },
    /// The next file of a batch upload, its predecessor done.
    NextUpload {
        upload: PendingBatchUpload,
        next_source: PathBuf,
    },
}

/// A single entry copied or moved between servers, or on one, waiting for
/// its destination to be resolved.
pub(in crate::app::modal) struct RemoteToRemoteCopy {
    pub(in crate::app::modal) operation_type: BatchOperationType,
    pub(in crate::app::modal) sources: Vec<PathBuf>,
    pub(in crate::app::modal) remote_url: String,
    /// Reaches both ends.
    pub(in crate::app::modal) vfs_manager: Arc<VfsManager>,
    pub(in crate::app::modal) source_manager: Arc<VfsManager>,
    pub(in crate::app::modal) source_directory: VfsPath,
    pub(in crate::app::modal) vfs_source: VfsPath,
}

/// A destination being resolved.
struct DestinationResolve {
    /// The connection asked, whose panels show the wait.
    connection_key: String,
    /// The destination and whether something is there already.
    result: mpsc::Receiver<(VfsPath, bool)>,
    then: AfterResolve,
}

/// The destinations being resolved, in the order they were asked for.
#[derive(Default)]
pub(in crate::app) struct DestinationResolves {
    resolves: Vec<DestinationResolve>,
}

impl DestinationResolves {
    pub(in crate::app) fn is_empty(&self) -> bool {
        self.resolves.is_empty()
    }

    /// Whether the running batch waits for one: until
    /// it is answered nothing else may take the batch on.
    pub(in crate::app) fn holds_batch(&self) -> bool {
        self.resolves
            .iter()
            .any(|r| matches!(r.then, AfterResolve::BatchItem { .. }))
    }

    /// Forget the one the running batch waits for, the batch cancelled.
    fn drop_batch(&mut self) {
        self.resolves
            .retain(|r| !matches!(r.then, AfterResolve::BatchItem { .. }));
    }

    /// Forget the one the upload with the card `card` goes on after;
    /// `false` when there is none.
    fn drop_next_upload(&mut self, card: OperationId) -> bool {
        let before = self.resolves.len();
        self.resolves.retain(
            |r| !matches!(&r.then, AfterResolve::NextUpload { upload, .. } if upload.card == card),
        );
        self.resolves.len() < before
    }

    /// The connections asked, each once.
    fn connection_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        for resolve in &self.resolves {
            if !keys.contains(&resolve.connection_key) {
                keys.push(resolve.connection_key.clone());
            }
        }
        keys
    }

    /// Run `resolve` (blocking calls to the server) on a thread of its own;
    /// its answer goes to `then`.
    fn spawn(
        &mut self,
        connection_key: String,
        resolve: impl FnOnce() -> (VfsPath, bool) + Send + 'static,
        then: AfterResolve,
    ) {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("remote-destination".into())
            .spawn(move || {
                let _ = tx.send(resolve());
            });
        if let Err(e) = spawned {
            // The receiver reports the channel closed: the item fails.
            log::error!("Could not start resolving a remote destination: {e}");
        }
        self.resolves.push(DestinationResolve {
            connection_key,
            result: rx,
            then,
        });
    }

    /// Take the resolves that ended, in order: the destination, `None`
    /// when the resolving thread ended without one.
    fn take_finished(&mut self) -> Vec<(Option<(VfsPath, bool)>, AfterResolve)> {
        let mut finished = Vec::new();
        let mut index = 0;
        while index < self.resolves.len() {
            let answer = match self.resolves[index].result.try_recv() {
                Ok(answer) => Some(answer),
                Err(mpsc::TryRecvError::Empty) => {
                    index += 1;
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => None,
            };
            finished.push((answer, self.resolves.remove(index).then));
        }
        finished
    }
}

/// Where on the server an entry named `source_name` lands when sent to
/// `remote_dest`, and whether something is there already. Blocking: run it
/// through [`DestinationResolves`], never on the UI thread.
///
/// Mirrors the local `resolve_batch_destination_path`:
/// 1. `into_directory` (several sources, or a URL ending in `/`): the entry
///    goes into `remote_dest` under its name.
/// 2. Otherwise the server is asked what `remote_dest` is:
///    - a directory: the entry goes into it;
///    - a file or a dangling symlink: it is replaced (a conflict);
///    - nothing: the entry takes that name.
pub(in crate::app::modal) fn resolve_remote_dest(
    vfs_manager: &VfsManager,
    remote_dest: &VfsPath,
    source_name: &str,
    into_directory: bool,
) -> (VfsPath, bool) {
    let exists = |path: &VfsPath| {
        vfs_manager.exists(path).recv().unwrap_or_else(|e| {
            log::error!("resolve_remote_dest: VFS channel error: {}", e);
            false
        })
    };
    if into_directory {
        let final_path = remote_dest.join(source_name);
        let taken = exists(&final_path);
        return (final_path, taken);
    }
    match vfs_manager.metadata(remote_dest).recv() {
        Ok(meta) if meta.file_type.is_dir() => {
            let final_path = remote_dest.join(source_name);
            let taken = exists(&final_path);
            (final_path, taken)
        }
        Ok(_) => (remote_dest.clone(), true),
        // stat follows links, so a dangling symlink lands here too;
        // `exists` does not follow it, and the link is a conflict.
        Err(_) => (remote_dest.clone(), exists(remote_dest)),
    }
}

impl App {
    /// Resolve where an entry named `source_name` lands under `remote_dest`
    /// in the background (see [`resolve_remote_dest`]); `then` carries on.
    pub(in crate::app::modal) fn resolve_remote_dest_then(
        &mut self,
        vfs_manager: Arc<VfsManager>,
        remote_dest: VfsPath,
        source_name: String,
        into_directory: bool,
        then: AfterResolve,
    ) {
        let key = remote_dest.connection_key();
        self.destination_resolves.spawn(
            key,
            move || resolve_remote_dest(&vfs_manager, &remote_dest, &source_name, into_directory),
            then,
        );
        self.show_destination_waits();
    }

    /// Ask in the background whether something is at `dest` already;
    /// `then` carries on with `dest` and the answer.
    pub(in crate::app::modal) fn check_remote_dest_then(
        &mut self,
        vfs_manager: Arc<VfsManager>,
        dest: VfsPath,
        then: AfterResolve,
    ) {
        let key = dest.connection_key();
        self.destination_resolves.spawn(
            key,
            move || {
                let taken = vfs_manager.exists(&dest).recv().unwrap_or(false);
                (dest, taken)
            },
            then,
        );
        self.show_destination_waits();
    }

    /// Carry on with the destinations resolved since the last tick.
    pub(in crate::app) fn check_destination_resolves(&mut self) {
        if self.destination_resolves.is_empty() {
            return;
        }
        let finished = self.destination_resolves.take_finished();
        if finished.is_empty() {
            return;
        }
        self.state.needs_redraw = true;
        self.show_destination_waits();
        for (answer, then) in finished {
            self.after_destination_resolve(answer, then);
        }
    }

    /// The running batch was cancelled while it waited for the server.
    pub(in crate::app) fn drop_batch_resolve(&mut self) {
        self.destination_resolves.drop_batch();
        self.show_destination_waits();
    }

    /// The upload with the card `card` was cancelled between two files;
    /// `false` when it is not there.
    pub(in crate::app) fn drop_next_upload(&mut self, card: OperationId) -> bool {
        let dropped = self.destination_resolves.drop_next_upload(card);
        if dropped {
            self.show_destination_waits();
        }
        dropped
    }

    /// Mark the file managers showing a server a destination is being
    /// resolved on, and unmark the rest.
    fn show_destination_waits(&mut self) {
        let keys = self.destination_resolves.connection_keys();
        let note = termide_i18n::t().status_resolving_destination();
        for panel in self.layout_manager.iter_all_panels_mut() {
            if let Some(fm) = panel.as_file_manager_mut() {
                let waits = fm.is_remote()
                    && keys.contains(&fm.vfs_state().current_path().connection_key());
                if fm.busy_note().is_some() != waits {
                    fm.set_busy_note(waits.then(|| note.to_string()));
                    self.state.needs_redraw = true;
                }
            }
        }
    }

    fn after_destination_resolve(&mut self, answer: Option<(VfsPath, bool)>, then: AfterResolve) {
        match then {
            AfterResolve::FirstUpload {
                operation_type,
                sources,
                remote_url,
                vfs_manager,
            } => {
                let Some((final_remote, dest_exists)) = answer else {
                    self.show_error_modal(termide_i18n::t().op_upload_failed_fmt(RESOLVE_FAILED));
                    return;
                };
                self.continue_upload_operation(
                    operation_type,
                    sources,
                    &remote_url,
                    vfs_manager,
                    final_remote,
                    dest_exists,
                );
            }
            AfterResolve::RemoteToRemote(copy) => {
                let Some((vfs_dest, dest_exists)) = answer else {
                    self.show_error_modal(termide_i18n::t().remote_copy_failed_fmt(RESOLVE_FAILED));
                    return;
                };
                self.continue_remote_to_remote_operation(copy, vfs_dest, dest_exists);
            }
            AfterResolve::BatchItem {
                target,
                source,
                ask,
            } => {
                let Some(operation) = self.state.batch.running.take() else {
                    // Nothing lets the batch go while it waits; should it
                    // be gone, the item is too.
                    log::warn!(
                        "The batch waiting on the destination of {} is gone",
                        source.display()
                    );
                    return;
                };
                self.continue_remote_batch_item(operation, target, source, answer, ask);
            }
            AfterResolve::NextUpload {
                upload,
                next_source,
            } => match answer {
                Some((final_remote, true)) => {
                    // From here on it is a batch, with a card of its own.
                    self.state.untrack_operation(upload.card);
                    self.ask_about_upload_conflict(upload, next_source, &final_remote);
                }
                Some((final_remote, false)) => {
                    self.start_next_batch_upload(upload, next_source, final_remote);
                }
                None => {
                    self.state.untrack_operation(upload.card);
                    self.show_error_modal(termide_i18n::t().op_upload_failed_fmt(RESOLVE_FAILED));
                }
            },
        }
    }

    /// The current item of a batch to a remote destination, its
    /// destination resolved: settle a taken name when `ask`, then start it.
    fn continue_remote_batch_item(
        &mut self,
        mut operation: BatchOperation,
        target: RemoteBatchTarget,
        source: PathBuf,
        answer: Option<(VfsPath, bool)>,
        ask: bool,
    ) {
        let Some((dest, exists)) = answer else {
            log::error!(
                "No destination on the server for {}: resolving it failed",
                source.display()
            );
            operation.increment_error();
            operation.advance();
            self.state.batch.running = Some(operation);
            return;
        };
        // Onto itself is no conflict: the worker gives a copy a fresh name.
        let onto_itself = matches!(&target.source, OperationPath::Remote(path) if *path == dest);
        if ask && exists && !onto_itself {
            let shown = PathBuf::from(dest.to_url_string());
            match self.settle_batch_conflict(operation, &source, &shown) {
                Some(proceed) => operation = proceed,
                None => return,
            }
        }
        let is_move = operation.operation_type == BatchOperationType::Move;
        let request = target.request(dest, is_move);
        self.start_batch_sub_operation(request, target.manager, operation);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn wait_for(resolves: &mut DestinationResolves) -> Option<(VfsPath, bool)> {
        termide_test_support::wait_for(
            Duration::from_secs(5),
            "the destination is resolved",
            || resolves.take_finished().pop().map(|(answer, _)| answer),
        )
    }

    fn next_upload() -> AfterResolve {
        AfterResolve::NextUpload {
            upload: PendingBatchUpload {
                all_sources: Vec::new(),
                current_index: 0,
                dest_base_url: String::new(),
                vfs_manager: Arc::new(VfsManager::new()),
                is_move: false,
                current_remote_target: None,
                card: OperationId::new(7),
            },
            next_source: PathBuf::new(),
        }
    }

    #[test]
    fn an_upload_cancelled_between_two_files_goes_no_further() {
        let mut resolves = DestinationResolves::default();
        let answer = || (VfsPath::local("/srv/b.txt"), false);
        resolves.spawn("sftp://host".into(), answer, next_upload());

        assert!(!resolves.drop_next_upload(OperationId::new(8)));
        assert!(!resolves.is_empty());
        assert!(resolves.drop_next_upload(OperationId::new(7)));
        assert!(resolves.is_empty());
    }

    #[test]
    fn a_slow_server_is_waited_for_off_the_caller() {
        let mut resolves = DestinationResolves::default();
        let (release, held) = mpsc::channel::<()>();
        let dest = VfsPath::local("/srv/a.txt");
        let answer = dest.clone();
        resolves.spawn(
            "sftp://host".into(),
            move || {
                let _ = held.recv();
                (answer, true)
            },
            next_upload(),
        );

        // The server has not answered: this returned, and nothing ended.
        assert!(resolves.take_finished().is_empty());
        assert!(!resolves.is_empty());
        assert_eq!(resolves.connection_keys(), ["sftp://host"]);
        assert!(!resolves.holds_batch());

        release.send(()).unwrap();
        assert_eq!(wait_for(&mut resolves), Some((dest, true)));
        assert!(resolves.is_empty());
        assert!(resolves.connection_keys().is_empty());
    }

    #[test]
    fn a_resolve_that_dies_ends_without_a_destination() {
        let mut resolves = DestinationResolves::default();
        resolves.spawn("k".into(), || panic!("lost the server"), next_upload());
        assert_eq!(wait_for(&mut resolves), None);
    }

    #[test]
    fn the_destination_follows_what_the_server_has() {
        let dir = tempfile::tempdir().unwrap();
        let vfs = VfsManager::new();
        let path = |name: &str| VfsPath::local(dir.path().join(name));
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        std::fs::write(dir.path().join("taken.txt"), "x").unwrap();
        std::fs::write(dir.path().join("folder/a.txt"), "x").unwrap();

        // Into a directory, by the caller's word or the server's.
        assert_eq!(
            resolve_remote_dest(&vfs, &path("folder"), "b.txt", true),
            (path("folder").join("b.txt"), false)
        );
        assert_eq!(
            resolve_remote_dest(&vfs, &path("folder"), "a.txt", false),
            (path("folder").join("a.txt"), true)
        );
        // Onto a file: replace it. Onto nothing: take the name.
        assert_eq!(
            resolve_remote_dest(&vfs, &path("taken.txt"), "a.txt", false),
            (path("taken.txt"), true)
        );
        assert_eq!(
            resolve_remote_dest(&vfs, &path("new.txt"), "a.txt", false),
            (path("new.txt"), false)
        );
    }
}
