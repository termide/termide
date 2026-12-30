//! Async SFTP actor: command/reply protocol and the message loop that
//! owns the `SftpSession`, plus the low-level per-command operation
//! primitives it dispatches to.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use russh_sftp::client::{RawSftpSession, SftpSession};
use russh_sftp::protocol::{
    FileAttributes, FileType as SftpFileType, OpenFlags, Packet, StatusCode,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc as async_mpsc, oneshot};

use crate::error::{VfsError, VfsResult};
use crate::types::{remote_path_text, ConnectionState, VfsFileType, VfsMetadata};

use super::{block_on, SftpInner, CHUNK_SIZE, SHUTDOWN_TIMEOUT};

// ============================================================================
// Actor: commands, replies, task loop
// ============================================================================

pub(super) type Reply<T> = oneshot::Sender<VfsResult<T>>;

/// SFTP entry as crossed-over from the actor to the sync side.
/// Decoupled from russh_sftp's `DirEntry` so callers don't carry the dep.
pub(super) struct ActorEntry {
    pub(super) name: String,
    pub(super) metadata: VfsMetadata,
}

pub(super) enum SftpCommand {
    ListDir {
        path: PathBuf,
        reply: Reply<Vec<ActorEntry>>,
    },
    Stat {
        path: PathBuf,
        reply: Reply<VfsMetadata>,
    },
    /// Like `Stat`, but a symlink reports itself instead of its target.
    Lstat {
        path: PathBuf,
        reply: Reply<VfsMetadata>,
    },
    Exists {
        path: PathBuf,
        reply: Reply<bool>,
    },
    Mkdir {
        path: PathBuf,
        reply: Reply<()>,
    },
    MkdirRecursive {
        path: PathBuf,
        reply: Reply<()>,
    },
    Rename {
        from: PathBuf,
        to: PathBuf,
        reply: Reply<()>,
    },
    /// Rename `from` onto `to` in one step, replacing what `to` holds, with
    /// `posix-rename@openssh.com`. `Ok(false)`, with nothing done, when
    /// the server does not offer the extension.
    RenameOver {
        from: PathBuf,
        to: PathBuf,
        reply: Reply<bool>,
    },
    Read {
        path: PathBuf,
        reply: Reply<Vec<u8>>,
    },
    Write {
        path: PathBuf,
        data: Vec<u8>,
        reply: Reply<()>,
    },
    /// Create an empty file that must not exist yet (CREATE | EXCLUDE).
    CreateNew {
        path: PathBuf,
        reply: Reply<()>,
    },
    /// Recursive delete (file or directory), with depth limit.
    DeleteRecursive {
        path: PathBuf,
        depth_limit: usize,
        reply: Reply<()>,
    },
    /// SFTP-side copy via streaming (no temp file).
    CopyFile {
        from: PathBuf,
        to: PathBuf,
        reply: Reply<()>,
    },
    // Atomic chunk-as-command primitives. Transfers and recursive walks
    // live on the sync (worker) side so the actor never sits in a long
    // loop — pause and cross-panel work stay responsive.
    /// Open a remote file for reading. Returns an opaque handle id
    /// that subsequent ReadChunk / CloseHandle commands target.
    OpenRead {
        path: PathBuf,
        reply: Reply<u64>,
    },
    /// Open a remote file for writing (CREATE | WRITE | TRUNCATE), or
    /// with `exclusive` one that must not exist yet (CREATE | EXCLUDE).
    /// A file created gets `mode`, as the server's umask leaves it.
    OpenWrite {
        path: PathBuf,
        exclusive: bool,
        mode: Option<u32>,
        reply: Reply<u64>,
    },
    /// Set the permission bits of `path`.
    SetMode {
        path: PathBuf,
        mode: u32,
        reply: Reply<()>,
    },
    /// Read up to `max_bytes` from the file at `handle`. Empty Vec = EOF.
    ReadChunk {
        handle: u64,
        max_bytes: usize,
        reply: Reply<Vec<u8>>,
    },
    /// Append `data` to the file at `handle`.
    WriteChunk {
        handle: u64,
        data: Vec<u8>,
        reply: Reply<()>,
    },
    /// Shut down the file at `handle` (flush + close) and drop it.
    CloseHandle {
        handle: u64,
        reply: Reply<()>,
    },
    /// Tear down the actor cleanly.
    Shutdown,
}

/// Handle to the long-lived SFTP actor task.
pub(super) struct SftpHandle {
    pub(super) cmd_tx: async_mpsc::Sender<SftpCommand>,
}

/// Per-command timeout for sync dispatches. The actor only processes
/// one command at a time, so if a previous transfer left it stuck on
/// the server (e.g. an open file handle that the server hasn't closed
/// yet after a cancel), all subsequent UI calls — `metadata`,
/// `exists`, `list_dir` — would otherwise block the UI thread
/// forever. This is a safety net, not the happy path.
const DISPATCH_TIMEOUT: Duration = Duration::from_secs(30);

impl SftpHandle {
    /// Send a command and block for the reply on the SFTP runtime.
    pub(super) fn dispatch<T, F>(&self, build: F) -> VfsResult<T>
    where
        F: FnOnce(Reply<T>) -> SftpCommand,
    {
        let (tx, rx) = oneshot::channel();
        let cmd = build(tx);
        // Outer `?`: the SFTP runtime is unavailable. Inner result: the
        // command's own outcome.
        block_on(async move {
            self.cmd_tx.send(cmd).await.map_err(|e| {
                log::debug!("sftp dispatch send failed (actor gone): {e}");
                VfsError::NotConnected
            })?;
            match tokio::time::timeout(DISPATCH_TIMEOUT, rx).await {
                Ok(Ok(res)) => res,
                Ok(Err(_)) => Err(VfsError::NotConnected),
                // Avoid the substring "timed out" — file-ops retry
                // policy treats that as a transient network failure and
                // would auto-retry the operation that just bailed out.
                Err(_) => Err(VfsError::RemoteError {
                    message: "SFTP backend not responding within deadline".into(),
                }),
            }
        })?
    }
}

/// Opens a second SFTP session on the connection, uninitialised. The
/// actor's `SftpSession` (russh-sftp 2.x) neither tells which extensions
/// the server offers nor sends extended requests; a raw session does both.
pub(super) type RawSessionOpener =
    Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = Option<RawSftpSession>> + Send>> + Send>;

/// The extension that renames onto a taken name, replacing it in one step.
const POSIX_RENAME: &str = "posix-rename@openssh.com";

/// How long opening the raw session may take before the replace falls
/// back to the two-step rename.
const RAW_SESSION_TIMEOUT: Duration = Duration::from_secs(10);

/// Async actor task: owns the SftpSession and serves commands until the
/// channel closes or `Shutdown` is received. `inner` lets the actor
/// publish state transitions (Disconnected) so the rest of the VFS
/// sees a coherent picture on teardown. `raw_opener` is used the first
/// time a `RenameOver` comes, so a connection that never replaces a file
/// opens no second session.
pub(super) async fn sftp_actor(
    initial: SftpSession,
    mut rx: async_mpsc::Receiver<SftpCommand>,
    inner: Arc<Mutex<SftpInner>>,
    mut raw_opener: Option<RawSessionOpener>,
) {
    // Held as Option so a Reconnect attempt can take the old session
    // out by value (close() consumes it) and put a fresh one back.
    let mut sftp_opt: Option<SftpSession> = Some(initial);
    // The raw session for `posix-rename@openssh.com`, once opened and only
    // when the server offers the extension.
    let mut posix_rename: Option<RawSftpSession> = None;

    // Open remote file handles, keyed by an opaque u64 the sync worker
    // refers to. Held inside the actor task — single owner, no Mutex.
    let mut open_files: HashMap<u64, russh_sftp::client::fs::File> = HashMap::new();
    let mut next_handle_id: u64 = 1;

    // Convenience: pull the live session reference for a command. Today
    // `sftp_opt` is `Some` for the whole loop, but a future teardown or
    // reconnect path could leave it empty — so skip the command rather
    // than unwrap. Dropping `reply` closes the oneshot, and
    // `SftpHandle::dispatch` maps a closed channel to `NotConnected`, so
    // the caller gets a connection error instead of the process aborting.
    macro_rules! sftp {
        () => {
            match sftp_opt.as_ref() {
                Some(session) => session,
                None => {
                    log::debug!("sftp actor: command arrived with no live session");
                    continue;
                }
            }
        };
    }

    while let Some(cmd) = rx.recv().await {
        match cmd {
            SftpCommand::ListDir { path, reply } => {
                let _ = reply.send(actor_list_dir(sftp!(), &path).await);
            }
            SftpCommand::Stat { path, reply } => {
                let _ = reply.send(actor_stat(sftp!(), &path).await);
            }
            SftpCommand::Lstat { path, reply } => {
                let _ = reply.send(actor_lstat(sftp!(), &path).await);
            }
            SftpCommand::Exists { path, reply } => {
                let _ = reply.send(Ok(actor_exists(sftp!(), &path).await));
            }
            SftpCommand::Mkdir { path, reply } => {
                let _ = reply.send(map_sftp_unit(
                    sftp!().create_dir(remote_path_text(&path)).await,
                ));
            }
            SftpCommand::MkdirRecursive { path, reply } => {
                let _ = reply.send(actor_mkdir_recursive(sftp!(), &path).await);
            }
            SftpCommand::Rename { from, to, reply } => {
                let _ = reply.send(map_sftp_unit(
                    sftp!()
                        .rename(remote_path_text(&from), remote_path_text(&to))
                        .await,
                ));
            }
            SftpCommand::RenameOver { from, to, reply } => {
                if let Some(open) = raw_opener.take() {
                    posix_rename = open_posix_rename(open).await;
                }
                let result = match &posix_rename {
                    Some(raw) => actor_posix_rename(raw, &from, &to).await.map(|()| true),
                    None => Ok(false),
                };
                let _ = reply.send(result);
            }
            SftpCommand::Read { path, reply } => {
                let _ = reply.send(actor_read_file(sftp!(), &path).await);
            }
            SftpCommand::Write { path, data, reply } => {
                let _ = reply.send(actor_write_file(sftp!(), &path, &data).await);
            }
            SftpCommand::CreateNew { path, reply } => {
                let _ = reply.send(actor_create_new(sftp!(), &path).await);
            }
            SftpCommand::DeleteRecursive {
                path,
                depth_limit,
                reply,
            } => {
                let _ = reply.send(actor_delete_recursive(sftp!(), &path, depth_limit).await);
            }
            SftpCommand::CopyFile { from, to, reply } => {
                let _ = reply.send(actor_copy_file(sftp!(), &from, &to).await);
            }
            SftpCommand::OpenRead { path, reply } => {
                let res = sftp!()
                    .open(remote_path_text(&path))
                    .await
                    .map_err(map_sftp_err);
                match res {
                    Ok(file) => {
                        let id = next_handle_id;
                        next_handle_id += 1;
                        open_files.insert(id, file);
                        let _ = reply.send(Ok(id));
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            SftpCommand::SetMode { path, mode, reply } => {
                let attrs = FileAttributes {
                    permissions: Some(mode),
                    ..FileAttributes::empty()
                };
                let _ = reply.send(map_sftp_unit(
                    sftp!().set_metadata(remote_path_text(&path), attrs).await,
                ));
            }
            SftpCommand::OpenWrite {
                path,
                exclusive,
                mode,
                reply,
            } => {
                let flags = if exclusive {
                    OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE
                } else {
                    OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::TRUNCATE
                };
                let attrs = FileAttributes {
                    permissions: mode,
                    ..FileAttributes::empty()
                };
                let res = sftp!()
                    .open_with_flags_and_attributes(remote_path_text(&path), flags, attrs)
                    .await
                    .map_err(map_sftp_err);
                match res {
                    Ok(file) => {
                        let id = next_handle_id;
                        next_handle_id += 1;
                        open_files.insert(id, file);
                        let _ = reply.send(Ok(id));
                    }
                    Err(e) => {
                        let _ = reply.send(Err(e));
                    }
                }
            }
            SftpCommand::ReadChunk {
                handle,
                max_bytes,
                reply,
            } => {
                let result = match open_files.get_mut(&handle) {
                    Some(file_ref) => {
                        // Reborrow into a fresh mutable binding — tokio's
                        // AsyncReadExt::read takes &mut self, so the
                        // binding has to be declared mut to allow the
                        // implicit reborrow inside the await.
                        let mut buf = vec![0u8; max_bytes];
                        let res = file_ref.read(&mut buf).await;
                        match res {
                            Ok(n) => {
                                buf.truncate(n);
                                Ok(buf)
                            }
                            Err(e) => Err(map_sftp_err(e)),
                        }
                    }
                    None => Err(VfsError::RemoteError {
                        message: format!("unknown SFTP handle {handle}"),
                    }),
                };
                let _ = reply.send(result);
            }
            SftpCommand::WriteChunk {
                handle,
                data,
                reply,
            } => {
                let result = match open_files.get_mut(&handle) {
                    Some(file_ref) => file_ref.write_all(&data).await.map_err(map_sftp_err),
                    None => Err(VfsError::RemoteError {
                        message: format!("unknown SFTP handle {handle}"),
                    }),
                };
                let _ = reply.send(result);
            }
            SftpCommand::CloseHandle { handle, reply } => {
                let result = if let Some(mut file) = open_files.remove(&handle) {
                    match tokio::time::timeout(SHUTDOWN_TIMEOUT, file.shutdown()).await {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(e)) => Err(map_sftp_err(e)),
                        Err(_) => Err(VfsError::RemoteError {
                            message: "SFTP close took too long".into(),
                        }),
                    }
                } else {
                    // Closing an unknown handle is benign — likely a
                    // double-close from worker cleanup.
                    Ok(())
                };
                let _ = reply.send(result);
            }
            SftpCommand::Shutdown => break,
        }
    }
    // Tear down any handles the worker forgot to close. shutdown() is
    // best-effort with a bounded timeout — we still want to call it so
    // the server releases the handle promptly.
    for (_id, mut file) in open_files.drain() {
        let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, file.shutdown()).await;
    }
    if let Some(s) = sftp_opt.take() {
        let _ = s.close().await;
    }
    if let Some(raw) = posix_rename.take() {
        let _ = raw.close_session();
    }
    if let Ok(mut g) = inner.lock() {
        g.state = ConnectionState::Disconnected;
        g.handle = None;
        g.home_dir = None;
    }
}

// ============================================================================
// Actor operation primitives
// ============================================================================

fn map_sftp_err<E: std::fmt::Display>(e: E) -> VfsError {
    VfsError::Sftp(e.to_string())
}

fn map_sftp_unit<T, E: std::fmt::Display>(r: Result<T, E>) -> VfsResult<()> {
    r.map(|_| ()).map_err(map_sftp_err)
}

fn attrs_to_metadata(attrs: &FileAttributes) -> VfsMetadata {
    let file_type = match attrs.file_type() {
        SftpFileType::Dir => VfsFileType::Directory,
        SftpFileType::Symlink => VfsFileType::Symlink,
        SftpFileType::File => VfsFileType::File,
        _ => VfsFileType::Other,
    };

    let modified = attrs
        .mtime
        .map(|secs| UNIX_EPOCH + Duration::from_secs(secs as u64));

    VfsMetadata {
        file_type,
        size: attrs.size.unwrap_or(0),
        modified,
        created: None,
        accessed: attrs
            .atime
            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs as u64)),
        readonly: attrs.permissions.is_some_and(|p| p & 0o200 == 0),
        permissions: attrs.permissions,
    }
}

async fn actor_list_dir(sftp: &SftpSession, path: &Path) -> VfsResult<Vec<ActorEntry>> {
    let entries = sftp
        .read_dir(remote_path_text(path))
        .await
        .map_err(map_sftp_err)?;
    let mut out = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        if name == "." || name == ".." {
            continue;
        }
        out.push(ActorEntry {
            metadata: attrs_to_metadata(&entry.metadata()),
            name,
        });
    }
    Ok(out)
}

async fn actor_stat(sftp: &SftpSession, path: &Path) -> VfsResult<VfsMetadata> {
    let attrs = sftp
        .metadata(remote_path_text(path))
        .await
        .map_err(map_sftp_err)?;
    Ok(attrs_to_metadata(&attrs))
}

async fn actor_lstat(sftp: &SftpSession, path: &Path) -> VfsResult<VfsMetadata> {
    let attrs = sftp
        .symlink_metadata(remote_path_text(path))
        .await
        .map_err(map_sftp_err)?;
    Ok(attrs_to_metadata(&attrs))
}

/// Whether anything is at `path`. lstat, not stat: a symlink whose target
/// is missing still occupies the name, and an overwrite check that
/// followed it would write through the link to wherever it points.
async fn actor_exists(sftp: &SftpSession, path: &Path) -> bool {
    sftp.symlink_metadata(remote_path_text(path)).await.is_ok()
}

/// Open and initialise the raw session; keep it only when the server
/// offers `posix-rename@openssh.com`.
async fn open_posix_rename(open: RawSessionOpener) -> Option<RawSftpSession> {
    let raw = match tokio::time::timeout(RAW_SESSION_TIMEOUT, open()).await {
        Ok(Some(raw)) => raw,
        _ => {
            log::debug!("sftp: no second session for {POSIX_RENAME}");
            return None;
        }
    };
    let offered = match tokio::time::timeout(RAW_SESSION_TIMEOUT, raw.init()).await {
        Ok(Ok(version)) => version
            .extensions
            .get(POSIX_RENAME)
            .is_some_and(|v| v == "1"),
        _ => false,
    };
    if offered {
        Some(raw)
    } else {
        log::debug!("sftp: the server does not offer {POSIX_RENAME}");
        let _ = raw.close_session();
        None
    }
}

/// `posix-rename@openssh.com`: `rename(2)` on the server, which puts
/// `from` at `to` in one step, replacing what `to` holds.
async fn actor_posix_rename(raw: &RawSftpSession, from: &Path, to: &Path) -> VfsResult<()> {
    let mut data = Vec::new();
    for path in [from, to] {
        let path = remote_path_text(path);
        data.extend_from_slice(&(path.len() as u32).to_be_bytes());
        data.extend_from_slice(path.as_bytes());
    }
    match raw
        .extended(POSIX_RENAME, data)
        .await
        .map_err(map_sftp_err)?
    {
        Packet::Status(status) if status.status_code == StatusCode::Ok => Ok(()),
        Packet::Status(status) => Err(map_sftp_err(russh_sftp::client::error::Error::Status(
            status,
        ))),
        _ => Err(VfsError::Sftp(format!(
            "unexpected reply to {POSIX_RENAME}"
        ))),
    }
}

/// Create directory and all parents, ignoring "already exists" errors.
async fn actor_mkdir_recursive(sftp: &SftpSession, path: &Path) -> VfsResult<()> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if component == Component::RootDir {
            continue;
        }
        match sftp.create_dir(remote_path_text(&current)).await {
            Ok(_) => {}
            Err(_) => {
                // Check whether it already exists as a directory.
                match sftp.metadata(remote_path_text(&current)).await {
                    Ok(attrs) if matches!(attrs.file_type(), SftpFileType::Dir) => {}
                    Ok(_) => {
                        return Err(VfsError::Sftp(format!(
                            "Path '{}' exists but is not a directory",
                            remote_path_text(&current)
                        )));
                    }
                    Err(e) => {
                        return Err(VfsError::Sftp(format!(
                            "Failed to create remote directory '{}': {}",
                            remote_path_text(&current),
                            e
                        )));
                    }
                }
            }
        }
    }
    Ok(())
}

async fn actor_read_file(sftp: &SftpSession, path: &Path) -> VfsResult<Vec<u8>> {
    let mut file = sftp
        .open(remote_path_text(path))
        .await
        .map_err(map_sftp_err)?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).await.map_err(map_sftp_err)?;
    Ok(buf)
}

async fn actor_write_file(sftp: &SftpSession, path: &Path, data: &[u8]) -> VfsResult<()> {
    let mut file = sftp
        .open_with_flags(
            remote_path_text(path),
            OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::TRUNCATE,
        )
        .await
        .map_err(map_sftp_err)?;
    file.write_all(data).await.map_err(map_sftp_err)?;
    file.flush().await.map_err(map_sftp_err)?;
    file.shutdown().await.map_err(map_sftp_err)?;
    Ok(())
}

/// Create `path` empty, refused by the server itself when the name is
/// taken: EXCLUDE is `O_EXCL`, which neither truncates nor follows a final
/// symlink. SFTP v3 reports a taken name as a bare failure, so a refusal
/// with something at the name is reported as `AlreadyExists`.
async fn actor_create_new(sftp: &SftpSession, path: &Path) -> VfsResult<()> {
    let opened = sftp
        .open_with_flags(
            remote_path_text(path),
            OpenFlags::CREATE | OpenFlags::EXCLUDE | OpenFlags::WRITE,
        )
        .await;
    match opened {
        Ok(mut file) => file.shutdown().await.map_err(map_sftp_err),
        Err(_) if actor_exists(sftp, path).await => Err(VfsError::AlreadyExists {
            path: remote_path_text(path).into(),
        }),
        Err(e) => Err(map_sftp_err(e)),
    }
}

async fn actor_delete_recursive(
    sftp: &SftpSession,
    path: &Path,
    depth_limit: usize,
) -> VfsResult<()> {
    if depth_limit == 0 {
        return Err(VfsError::Sftp(format!(
            "delete recursion limit reached at {}",
            remote_path_text(path)
        )));
    }
    // lstat, not stat: a symlink to a directory is removed as a link.
    // Following it would delete the contents of the link's target.
    let attrs = sftp
        .symlink_metadata(remote_path_text(path))
        .await
        .map_err(map_sftp_err)?;
    if delete_descends(attrs.file_type()) {
        let entries = sftp
            .read_dir(remote_path_text(path))
            .await
            .map_err(map_sftp_err)?;
        for entry in entries {
            let name = entry.file_name();
            if name == "." || name == ".." {
                continue;
            }
            let child = path.join(&name);
            Box::pin(actor_delete_recursive(sftp, &child, depth_limit - 1)).await?;
        }
        sftp.remove_dir(remote_path_text(path))
            .await
            .map_err(map_sftp_err)?;
    } else {
        sftp.remove_file(remote_path_text(path))
            .await
            .map_err(map_sftp_err)?;
    }
    Ok(())
}

/// Whether a recursive delete descends into an entry of this type. Only
/// real directories do; a symlink is unlinked like a file.
fn delete_descends(file_type: SftpFileType) -> bool {
    matches!(file_type, SftpFileType::Dir)
}

/// SFTP has no native copy — stream read + write through chunks.
async fn actor_copy_file(sftp: &SftpSession, from: &Path, to: &Path) -> VfsResult<()> {
    let mut src = sftp
        .open(remote_path_text(from))
        .await
        .map_err(map_sftp_err)?;
    let mut dst = sftp
        .open_with_flags(
            remote_path_text(to),
            OpenFlags::CREATE | OpenFlags::WRITE | OpenFlags::TRUNCATE,
        )
        .await
        .map_err(map_sftp_err)?;
    let mut buf = vec![0u8; CHUNK_SIZE];
    loop {
        let n = src.read(&mut buf).await.map_err(map_sftp_err)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).await.map_err(map_sftp_err)?;
    }
    dst.flush().await.map_err(map_sftp_err)?;
    dst.shutdown().await.map_err(map_sftp_err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_never_descends_through_a_symlink() {
        assert!(delete_descends(SftpFileType::Dir));
        assert!(!delete_descends(SftpFileType::Symlink));
        assert!(!delete_descends(SftpFileType::File));
    }

    /// A server holding one dangling symlink, `/link`: stat follows it to
    /// nothing, lstat reports the link itself.
    struct DanglingLinkServer;

    impl russh_sftp::server::Handler for DanglingLinkServer {
        type Error = russh_sftp::protocol::StatusCode;

        fn unimplemented(&self) -> Self::Error {
            russh_sftp::protocol::StatusCode::OpUnsupported
        }

        async fn stat(
            &mut self,
            _id: u32,
            _path: String,
        ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
            Err(russh_sftp::protocol::StatusCode::NoSuchFile)
        }

        async fn lstat(
            &mut self,
            id: u32,
            path: String,
        ) -> Result<russh_sftp::protocol::Attrs, Self::Error> {
            if path != "/link" {
                return Err(russh_sftp::protocol::StatusCode::NoSuchFile);
            }
            let attrs = FileAttributes {
                permissions: Some(0o120777),
                ..Default::default()
            };
            Ok(russh_sftp::protocol::Attrs { id, attrs })
        }
    }

    #[tokio::test]
    async fn a_dangling_symlink_exists() {
        let (client, server) = tokio::io::duplex(64 * 1024);
        russh_sftp::server::run(server, DanglingLinkServer).await;
        let sftp = SftpSession::new(client).await.unwrap();
        assert!(actor_exists(&sftp, Path::new("/link")).await);
        assert!(!actor_exists(&sftp, Path::new("/missing")).await);
    }

    #[test]
    fn lstat_attributes_keep_the_symlink_type() {
        let attrs = FileAttributes {
            permissions: Some(0o120777),
            ..Default::default()
        };
        assert!(attrs_to_metadata(&attrs).file_type.is_symlink());
    }
}
