//! Looking up a remote editor's file on its server without waiting for it.
//!
//! An editor of a remote file asks the server for the file's modification
//! time twice around each save: before the upload, to ask before
//! overwriting a newer version someone else wrote, and after it, to take
//! the time of the upload as the base of the next check. Each lookup is a
//! network round trip, so it runs as a [`VfsOperation`] the tick polls
//! instead of one the UI thread waits for.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use termide_vfs::{VfsManager, VfsMetadata, VfsOperation, VfsPath};

/// The upload a save is waiting to start once its check is done.
pub struct SaveUpload {
    /// The local copy the editor saved, to upload.
    pub temp_path: PathBuf,
    /// Where it goes on the server.
    pub remote_path: VfsPath,
    pub vfs_manager: Arc<VfsManager>,
    /// The editor to close once the upload succeeds ("save and close").
    pub close_after: Option<PathBuf>,
}

/// What a finished lookup is for.
pub enum StatThen {
    /// After an upload: the time becomes the base of the next save's check.
    Rebase,
    /// Before an upload: ask first when the file changed on the server,
    /// otherwise upload.
    Upload(SaveUpload),
}

/// A lookup that ended: the server's modification time, `None` when it
/// could not tell (or the file is gone, which a save writes anew).
pub struct FinishedStat {
    pub editor_path: PathBuf,
    pub server_mtime: Option<SystemTime>,
    pub then: StatThen,
}

struct RemoteStat {
    /// The editor's file path (its local copy), which finds its panel.
    editor_path: PathBuf,
    /// `None` while it waits behind an earlier lookup for the same editor,
    /// so a check never reads the server before the time of the upload
    /// before it is recorded.
    op: Option<VfsOperation<VfsMetadata>>,
    then: StatThen,
}

/// The lookups in flight, in the order they were asked for.
#[derive(Default)]
pub struct RemoteStats {
    stats: Vec<RemoteStat>,
}

impl std::fmt::Debug for RemoteStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteStats")
            .field("in_flight", &self.stats.len())
            .finish()
    }
}

impl RemoteStats {
    /// Whether nothing is in flight.
    pub fn is_empty(&self) -> bool {
        self.stats.is_empty()
    }

    /// Whether any lookup for the editor of `editor_path` is in flight.
    pub fn has_editor(&self, editor_path: &Path) -> bool {
        self.stats.iter().any(|s| s.editor_path == editor_path)
    }

    /// A save of an editor whose earlier save is still being checked: that
    /// check will upload the local copy as it is by then, this save's
    /// included, so the save joins it instead of checking twice; a "save
    /// and close" makes it close the editor too. Returns whether it joined.
    pub fn join_save(&mut self, editor_path: &Path, close_after: Option<PathBuf>) -> bool {
        let Some(upload) = self
            .stats
            .iter_mut()
            .filter(|s| s.editor_path == editor_path)
            .find_map(|s| match &mut s.then {
                StatThen::Upload(upload) => Some(upload),
                StatThen::Rebase => None,
            })
        else {
            return false;
        };
        if close_after.is_some() {
            upload.close_after = close_after;
        }
        true
    }

    /// Track a lookup for the editor of `editor_path`. With an earlier one
    /// for the same editor in flight, `start` is not called until that one
    /// ends ([`Self::start_waiting`]).
    pub fn push(
        &mut self,
        editor_path: PathBuf,
        then: StatThen,
        start: impl FnOnce() -> Option<VfsOperation<VfsMetadata>>,
    ) {
        let op = if self.has_editor(&editor_path) {
            None
        } else {
            Some(start().unwrap_or_else(no_answer))
        };
        self.stats.push(RemoteStat {
            editor_path,
            op,
            then,
        });
    }

    /// Take the lookups that ended, in order.
    pub fn take_finished(&mut self) -> Vec<FinishedStat> {
        let mut finished = Vec::new();
        let mut index = 0;
        while index < self.stats.len() {
            let result = self.stats[index].op.as_ref().and_then(|op| op.poll());
            let Some(result) = result else {
                index += 1;
                continue;
            };
            let stat = self.stats.remove(index);
            let server_mtime = match result {
                Ok(metadata) => metadata.modified,
                Err(error) => {
                    log::warn!(
                        "cannot stat {} on the server: {error}",
                        stat.editor_path.display()
                    );
                    None
                }
            };
            finished.push(FinishedStat {
                editor_path: stat.editor_path,
                server_mtime,
                then: stat.then,
            });
        }
        finished
    }

    /// Start the lookups that waited behind one that ended: the first left
    /// for each editor. `start` gives the lookup for an editor's path;
    /// `None` (the editor closed meanwhile) ends it unanswered.
    pub fn start_waiting(
        &mut self,
        mut start: impl FnMut(&Path) -> Option<VfsOperation<VfsMetadata>>,
    ) {
        let mut seen: Vec<PathBuf> = Vec::new();
        for stat in &mut self.stats {
            if seen.contains(&stat.editor_path) {
                continue;
            }
            seen.push(stat.editor_path.clone());
            if stat.op.is_none() {
                stat.op = Some(start(&stat.editor_path).unwrap_or_else(no_answer));
            }
        }
    }

    /// Whether a lookup waits to be started by [`Self::start_waiting`].
    pub fn has_waiting(&self) -> bool {
        self.stats.iter().any(|s| s.op.is_none())
    }
}

/// A lookup that ends at once without a time, for an editor the server
/// cannot be asked about.
fn no_answer() -> VfsOperation<VfsMetadata> {
    VfsOperation::error(termide_vfs::VfsError::NotConnected)
}

/// The server's time of a file whose recorded time is `recorded`, when the
/// file changed there since: `None` when it did not, or when either time is
/// unknown.
pub fn changed_on_server(
    recorded: Option<SystemTime>,
    server: Option<SystemTime>,
) -> Option<SystemTime> {
    let recorded = recorded?;
    server.filter(|now| *now != recorded)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use termide_vfs::{VfsError, VfsResult};

    use super::*;

    fn upload(close_after: Option<&str>) -> StatThen {
        StatThen::Upload(SaveUpload {
            temp_path: PathBuf::from("/tmp/copy.txt"),
            remote_path: VfsPath::local("/srv/file.txt"),
            vfs_manager: Arc::new(VfsManager::new()),
            close_after: close_after.map(PathBuf::from),
        })
    }

    fn metadata(mtime: SystemTime) -> VfsMetadata {
        VfsMetadata {
            modified: Some(mtime),
            ..VfsMetadata::file(1)
        }
    }

    /// A lookup the test answers when it likes, as a slow server would.
    fn slow() -> (
        mpsc::Sender<VfsResult<VfsMetadata>>,
        VfsOperation<VfsMetadata>,
    ) {
        let (tx, rx) = mpsc::channel();
        (tx, VfsOperation::new(rx))
    }

    #[test]
    fn a_lookup_is_polled_not_waited_for() {
        let mut stats = RemoteStats::default();
        let (server, op) = slow();
        stats.push(PathBuf::from("/tmp/a"), upload(None), || Some(op));

        // The server has not answered: nothing ends, nothing blocks.
        assert!(stats.take_finished().is_empty());
        assert!(stats.has_editor(Path::new("/tmp/a")));

        let when = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        server.send(Ok(metadata(when))).unwrap();
        let finished = stats.take_finished();
        assert_eq!(finished.len(), 1);
        assert_eq!(finished[0].server_mtime, Some(when));
        assert!(matches!(finished[0].then, StatThen::Upload(_)));
        assert!(stats.is_empty());
    }

    #[test]
    fn a_failed_lookup_ends_without_a_time() {
        let mut stats = RemoteStats::default();
        stats.push(PathBuf::from("/tmp/a"), StatThen::Rebase, || {
            Some(VfsOperation::error(VfsError::NotConnected))
        });
        let finished = stats.take_finished();
        assert_eq!(finished.len(), 1);
        assert_eq!(finished[0].server_mtime, None);

        // An editor that cannot ask (`None`) ends unanswered, too.
        stats.push(PathBuf::from("/tmp/b"), StatThen::Rebase, || None);
        assert_eq!(stats.take_finished()[0].server_mtime, None);
    }

    #[test]
    fn a_second_save_joins_the_check_in_flight() {
        let mut stats = RemoteStats::default();
        let (_server, op) = slow();
        let editor = Path::new("/tmp/a");
        assert!(!stats.join_save(editor, None));
        stats.push(editor.to_path_buf(), upload(None), || Some(op));

        // Ctrl+S again, then "save and close": one check, which now closes.
        assert!(stats.join_save(editor, None));
        assert!(stats.join_save(editor, Some(PathBuf::from("/tmp/a"))));
        assert!(!stats.join_save(Path::new("/tmp/other"), None));
        assert_eq!(stats.stats.len(), 1);
        let StatThen::Upload(upload) = &stats.stats[0].then else {
            panic!("not an upload");
        };
        assert_eq!(upload.close_after.as_deref(), Some(Path::new("/tmp/a")));
    }

    #[test]
    fn a_check_waits_for_the_time_of_the_upload_before_it() {
        let mut stats = RemoteStats::default();
        let editor = PathBuf::from("/tmp/a");
        let (rebase_server, rebase_op) = slow();
        stats.push(editor.clone(), StatThen::Rebase, || Some(rebase_op));

        // A save while the last upload's time is still being read: its
        // check is not started yet, so it cannot compare against the time
        // from before that upload.
        let mut started = false;
        stats.push(editor.clone(), upload(None), || {
            started = true;
            None
        });
        assert!(!started);
        assert!(stats.has_waiting());
        stats.start_waiting(|_| panic!("started behind a lookup in flight"));

        let uploaded = SystemTime::UNIX_EPOCH + Duration::from_secs(2000);
        rebase_server.send(Ok(metadata(uploaded))).unwrap();
        let finished = stats.take_finished();
        assert_eq!(finished.len(), 1);
        assert!(matches!(finished[0].then, StatThen::Rebase));

        let (check_server, check_op) = slow();
        let mut check_op = Some(check_op);
        stats.start_waiting(|path| {
            assert_eq!(path, editor.as_path());
            check_op.take()
        });
        assert!(!stats.has_waiting());
        assert!(stats.take_finished().is_empty());
        check_server.send(Ok(metadata(uploaded))).unwrap();
        assert!(matches!(stats.take_finished()[0].then, StatThen::Upload(_)));
    }

    #[test]
    fn only_a_different_known_time_is_a_change() {
        let t = |s| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(changed_on_server(t(1), t(1)), None);
        assert_eq!(changed_on_server(t(1), t(2)), t(2));
        assert_eq!(changed_on_server(None, t(2)), None);
        assert_eq!(changed_on_server(t(1), None), None);
    }
}
