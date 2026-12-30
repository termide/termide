//! Virtual File System (VFS) abstraction for Termide.
//!
//! This crate provides a unified interface for accessing local and remote filesystems,
//! enabling seamless file operations across different protocols (SFTP, FTP, SMB, NFS).
//!
//! # Architecture
//!
//! The VFS is built around the [`VfsProvider`] trait, which defines the common interface
//! for all filesystem implementations. Operations are asynchronous via channels to avoid
//! blocking the UI thread during network operations.
//!
//! # URL Format
//!
//! Remote paths are specified using URLs:
//! - `sftp://user@host:port/path` - SFTP (SSH File Transfer Protocol)
//! - `ftp://host/path` - FTP
//! - `smb://server/share/path` - SMB2/3
//! - `nfs://server/export/path` - NFSv3
//! - `archive:///local/a.zip!/inner/path` - inside a zip or tar archive (read-only)
//! - `/local/path` - Local filesystem
//!
//! # Example
//!
//! ```ignore
//! use termide_vfs::{VfsManager, parse_vfs_url};
//!
//! let manager = VfsManager::new();
//!
//! // Parse a URL and get the appropriate provider
//! let path = parse_vfs_url("sftp://user@host/home/user")?;
//! let provider = manager.provider_for(&path)?;
//!
//! // List directory contents
//! let entries = provider.list_dir(&path).recv()?;
//! for entry in entries {
//!     println!("{}: {:?}", entry.name, entry.metadata.file_type);
//! }
//! ```

pub mod cache;
pub mod error;
pub mod local;
pub mod traits;
pub mod types;
pub mod url;

#[cfg(feature = "sftp")]
pub mod sftp;
#[cfg(feature = "sftp")]
pub mod ssh_config;

#[cfg(feature = "ftp")]
pub mod ftp;

#[cfg(any(feature = "sftp", feature = "ftp", feature = "smb", feature = "nfs"))]
mod local_part;
#[cfg(any(feature = "sftp", feature = "ftp", feature = "smb", feature = "nfs"))]
mod remote_part;

#[cfg(any(feature = "smb", feature = "nfs"))]
mod chunked;
#[cfg(any(feature = "smb", feature = "nfs"))]
mod rt;

#[cfg(feature = "smb")]
pub mod smb;

#[cfg(feature = "nfs")]
pub mod nfs;

#[cfg(feature = "archive")]
pub mod archive;

// Re-exports for convenience
pub use cache::DirCache;
pub use error::{VfsError, VfsResult};
pub use local::{drive_roots, is_drive_root, LocalFileSystem};
pub use traits::VfsProvider;
pub use types::{
    remote_path_text, AuthMethod, ConnectOptions, ConnectionState, CopyProgress, DownloadProgress,
    HostKey, UploadProgress, VfsCopyOperation, VfsDownloadOperation, VfsEntry, VfsFileType,
    VfsMetadata, VfsOperation, VfsPath, VfsProtocol, VfsUploadOperation,
};
pub use url::{encode_url_path, is_vfs_url, parse_vfs_url, UrlComponents};

/// Whether an entry inside a folder sent to a server is sent: a name that
/// is not valid UTF-8 could not be kept there — `a\xff` and `a\xfe` would
/// both land as `a\u{fffd}`, one overwriting the other — so the walks
/// leave it out, as they leave out links, and a move leaves it in place.
pub fn uploadable_name(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some()
}

#[cfg(all(test, unix))]
mod uploadable_name_tests {
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn a_name_that_is_not_utf8_is_not_uploaded() {
        assert!(super::uploadable_name("café.txt".as_ref()));
        assert!(!super::uploadable_name(std::ffi::OsStr::from_bytes(
            b"a\xff"
        )));
    }
}

/// Maximum directory nesting depth for recursive operations (safety guard).
pub const MAX_RECURSION_DEPTH: usize = 100;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, RwLock};

/// Run each provider's disconnect on a thread of its own, off every lock.
fn disconnect_in_background(providers: Vec<Box<dyn VfsProvider>>) {
    for mut provider in providers {
        let spawned = std::thread::Builder::new()
            .name("vfs-disconnect".into())
            .spawn(move || provider.disconnect());
        if let Err(e) = spawned {
            log::warn!("VfsManager: could not spawn a disconnect thread: {e}");
        }
    }
}

/// Connected providers by connection key.
type Providers = Arc<RwLock<HashMap<String, Box<dyn VfsProvider>>>>;

/// Central manager for VFS providers.
///
/// The VfsManager maintains a pool of connected providers and handles
/// connection caching, authentication, and provider lifecycle.
pub struct VfsManager {
    /// Local filesystem provider (always available).
    local: LocalFileSystem,
    /// Connected remote providers, keyed by connection string.
    remote_providers: Providers,
    /// The providers of a second manager this one reaches as well; see
    /// [`Self::joined`].
    joined_providers: Option<Providers>,
    /// Directory cache for all providers.
    cache: DirCache,
    /// The connection each view (a panel sharing this manager) shows, by
    /// view id: a panel cloned from a remote one shares its manager, so a
    /// connection is only closed when no other view still shows it.
    views: std::sync::Mutex<HashMap<u64, String>>,
    next_view: std::sync::atomic::AtomicU64,
}

impl std::fmt::Debug for VfsManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VfsManager")
            .field(
                "remote_providers_count",
                &self.remote_providers.read().map(|p| p.len()).unwrap_or(0),
            )
            .finish_non_exhaustive()
    }
}

impl Default for VfsManager {
    fn default() -> Self {
        Self::new()
    }
}

impl VfsManager {
    /// Create a new VFS manager.
    pub fn new() -> Self {
        Self {
            local: LocalFileSystem::new(),
            remote_providers: Providers::default(),
            joined_providers: None,
            cache: DirCache::new(),
            views: std::sync::Mutex::new(HashMap::new()),
            next_view: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// A new view id for a panel using this manager; it shows no
    /// connection until [`VfsManager::set_view_connection`].
    pub fn register_view(&self) -> u64 {
        self.next_view
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    /// Record the connection `view` shows, `None` for a local directory.
    pub fn set_view_connection(&self, view: u64, connection_key: Option<String>) {
        if let Ok(mut views) = self.views.lock() {
            match connection_key {
                Some(key) => views.insert(view, key),
                None => views.remove(&view),
            };
        }
    }

    /// Stop showing a connection in `view` and close it unless another view
    /// still shows it. Returns whether it was closed.
    pub fn release_view_connection(&self, view: u64, connection_key: &str) -> bool {
        let shared = self.views.lock().is_ok_and(|mut views| {
            if views.get(&view).is_some_and(|key| key == connection_key) {
                views.remove(&view);
            }
            views.values().any(|key| key == connection_key)
        });
        if !shared {
            self.disconnect(connection_key);
        }
        !shared
    }

    /// Register a provider that is already connected for `path`'s
    /// connection, replacing any there: what a `connect_*` call does once
    /// its provider has connected. Lets a caller (or a test) bring its own
    /// provider.
    pub fn insert_provider(&self, path: &VfsPath, provider: Box<dyn VfsProvider>) {
        if let Ok(mut providers) = self.remote_providers.write() {
            providers.insert(path.connection_key(), provider);
        }
    }

    /// A manager reaching the connections of both, for a transfer from one
    /// server to another. The connections stay theirs: one they close is
    /// gone here too.
    pub fn joined(first: &VfsManager, second: &VfsManager) -> Self {
        Self {
            remote_providers: Arc::clone(&first.remote_providers),
            joined_providers: Some(Arc::clone(&second.remote_providers)),
            ..Self::new()
        }
    }

    /// The providers holding the connection `key`, its own when none does.
    fn providers_with(&self, key: &str) -> &Providers {
        let holds = |providers: &Providers| providers.read().is_ok_and(|p| p.contains_key(key));
        match &self.joined_providers {
            Some(joined) if !holds(&self.remote_providers) && holds(joined) => joined,
            _ => &self.remote_providers,
        }
    }

    /// Get the local filesystem provider.
    pub fn local(&self) -> &LocalFileSystem {
        &self.local
    }

    /// Get the directory cache.
    pub fn cache(&self) -> &DirCache {
        &self.cache
    }

    /// Check if a path is local.
    pub fn is_local(path: &VfsPath) -> bool {
        path.is_local()
    }

    /// Get or create a provider for the given path.
    ///
    /// Spawn a background thread that builds a provider, connects it, and on
    /// success stores it under `key`. Shared by every remote `connect_*`
    /// method — only the provider constructor differs.
    #[cfg(any(
        feature = "sftp",
        feature = "ftp",
        feature = "smb",
        feature = "nfs",
        feature = "archive"
    ))]
    fn spawn_connect<P, F>(
        &self,
        options: ConnectOptions,
        path: &VfsPath,
        make: F,
    ) -> VfsOperation<()>
    where
        P: VfsProvider + 'static,
        F: FnOnce() -> P + Send + 'static,
    {
        let providers = Arc::clone(&self.remote_providers);
        let (tx, rx) = std::sync::mpsc::channel();

        // `connection_key` embeds the username so providers can be looked up
        // per account; it must never reach a log. Diagnostics use the redacted
        // `log_safe_key` instead.
        let key = path.connection_key();
        let log_key = path.log_safe_key();

        std::thread::spawn(move || {
            let mut provider = make();
            let result = provider.connect(options).recv();

            if let Err(e) = &result {
                log::error!("VfsManager: connection failed for {log_key}: {e}");
            }
            if result.is_ok() {
                if let Ok(mut providers) = providers.write() {
                    providers.insert(key, Box::new(provider));
                }
            }
            if let Err(e) = tx.send(result) {
                log::error!("VfsManager: failed to send result for {log_key}: {e:?}");
            }
        });

        VfsOperation::new(rx)
    }

    /// For local paths, returns the local provider.
    /// Get a mutable reference to create/connect a provider.
    ///
    /// This method handles the creation and connection of remote providers.
    #[cfg(feature = "sftp")]
    pub fn connect_sftp(&self, path: &VfsPath, options: ConnectOptions) -> VfsOperation<()> {
        use crate::sftp::SftpProvider;

        if !matches!(path.protocol, VfsProtocol::Sftp) {
            return VfsOperation::error(VfsError::InvalidPath("Expected SFTP path".to_string()));
        }

        let host = match &path.host {
            Some(h) => h.clone(),
            None => {
                return VfsOperation::error(VfsError::InvalidPath(
                    "Missing host in SFTP path".to_string(),
                ))
            }
        };

        // Port and user only as given: `~/.ssh/config` fills in the rest.
        let port = path.port;
        let username = path.username.clone();

        self.spawn_connect(options, path, move || {
            SftpProvider::new(&host, port, username.as_deref())
        })
    }

    /// Trust an SSH server key that a connection refused with
    /// [`VfsError::UnknownHostKey`], so the next connection accepts it:
    /// until termide exits, and with `remember` also in
    /// `~/.ssh/known_hosts`.
    #[cfg(feature = "sftp")]
    pub fn trust_host_key(&self, key: &HostKey, remember: bool) -> VfsResult<()> {
        crate::sftp::trust_host_key(key, remember)
    }

    /// Connect to an FTP or FTPS server.
    #[cfg(feature = "ftp")]
    pub fn connect_ftp(&self, path: &VfsPath, options: ConnectOptions) -> VfsOperation<()> {
        use crate::ftp::FtpProvider;

        let use_tls = matches!(path.protocol, VfsProtocol::Ftps);

        if !matches!(path.protocol, VfsProtocol::Ftp | VfsProtocol::Ftps) {
            return VfsOperation::error(VfsError::InvalidPath(
                "Expected FTP or FTPS path".to_string(),
            ));
        }

        let host = match &path.host {
            Some(h) => h.clone(),
            None => {
                return VfsOperation::error(VfsError::InvalidPath(
                    "Missing host in FTP path".to_string(),
                ))
            }
        };

        let port = path.effective_port();
        let username = path.username.clone();

        self.spawn_connect(options, path, move || {
            FtpProvider::new(&host, port, username.as_deref(), use_tls)
        })
    }

    /// Connect to an SMB server. The provider is the server's: the share is
    /// the first component of each path, `smb://host/` lists the shares.
    #[cfg(feature = "smb")]
    pub fn connect_smb(&self, path: &VfsPath, options: ConnectOptions) -> VfsOperation<()> {
        use crate::smb::SmbProvider;

        if !matches!(path.protocol, VfsProtocol::Smb) {
            return VfsOperation::error(VfsError::InvalidPath("Expected SMB path".to_string()));
        }
        let Some(host) = path.host.clone() else {
            return VfsOperation::error(VfsError::InvalidPath(
                "Missing host in SMB path".to_string(),
            ));
        };
        let port = path.effective_port();
        let username = path.username.clone();
        self.spawn_connect(options, path, move || {
            SmbProvider::new(&host, port, username.as_deref())
        })
    }

    /// Connect to an NFSv3 server. The provider is the server's: it mounts
    /// each export the first time a path on it is used, starting with the
    /// one `path` is on, so a refused export fails the connection.
    #[cfg(feature = "nfs")]
    pub fn connect_nfs(&self, path: &VfsPath, options: ConnectOptions) -> VfsOperation<()> {
        use crate::nfs::NfsProvider;

        if !matches!(path.protocol, VfsProtocol::Nfs) {
            return VfsOperation::error(VfsError::InvalidPath("Expected NFS path".to_string()));
        }
        let Some(host) = path.host.clone() else {
            return VfsOperation::error(VfsError::InvalidPath(
                "Missing host in NFS path".to_string(),
            ));
        };
        let port = path.port;
        let initial = path.path.clone();
        self.spawn_connect(options, path, move || {
            NfsProvider::new(&host, port, &initial)
        })
    }

    /// Open an archive: read its table of contents on a background thread.
    /// An archive that is not a local file (on a connected remote host, or
    /// inside an open archive) is first copied to a temporary directory
    /// through its own provider; the copy is removed with the archive's
    /// provider.
    #[cfg(feature = "archive")]
    pub fn connect_archive(&self, path: &VfsPath, options: ConnectOptions) -> VfsOperation<()> {
        use crate::archive::ArchiveProvider;

        let Some(container) = path.container().cloned() else {
            return VfsOperation::error(VfsError::InvalidPath(
                "Expected an archive path".to_string(),
            ));
        };
        if container.is_local() {
            return self.spawn_connect(options, path, move || ArchiveProvider::new(container));
        }
        let dir = match tempfile::Builder::new()
            .prefix("termide-archive-")
            .tempdir()
        {
            Ok(dir) => dir,
            Err(e) => return VfsOperation::error(e.into()),
        };
        let name = container
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| "archive".into());
        let copy = dir.path().join(name);
        let fetch = self.download(&container, &copy);
        self.spawn_connect(options, path, move || {
            ArchiveProvider::from_copy(container, fetch, dir, copy)
        })
    }

    /// Open an archive (stub when the archive feature is disabled).
    #[cfg(not(feature = "archive"))]
    pub fn connect_archive(&self, _path: &VfsPath, _options: ConnectOptions) -> VfsOperation<()> {
        VfsOperation::error(VfsError::NotSupported(
            "Archive support not compiled. Enable the 'archive' feature.".to_string(),
        ))
    }

    /// Disconnect and remove a provider for the given connection key.
    ///
    /// The provider leaves the map at once; its own disconnect (a goodbye
    /// to the server, which may wait for a transfer in flight or a dead
    /// peer) runs on a background thread, so neither the caller nor anyone
    /// waiting for the providers lock is held up by it.
    pub fn disconnect(&self, connection_key: &str) {
        let removed = self
            .remote_providers
            .write()
            .ok()
            .and_then(|mut providers| providers.remove(connection_key));
        if let Some(provider) = removed {
            disconnect_in_background(vec![provider]);
        }

        // Invalidate cache for this connection
        self.cache.invalidate_connection(connection_key);
    }

    /// Get list of active connections.
    pub fn active_connections(&self) -> Vec<String> {
        self.remote_providers
            .read()
            .map(|p| p.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Check if a remote path is connected.
    pub fn is_connected(&self, path: &VfsPath) -> bool {
        if path.is_local() {
            return true;
        }

        let key = path.connection_key();

        self.providers_with(&key)
            .read()
            .map(|p| p.contains_key(&key))
            .unwrap_or(false)
    }

    /// Get the home directory for a connected remote path.
    ///
    /// For local paths, returns the user's home directory.
    /// For remote paths, returns the home directory from the connected provider.
    pub fn get_home_dir(&self, path: &VfsPath) -> Option<VfsPath> {
        if path.is_local() {
            return dirs::home_dir().map(VfsPath::local);
        }

        let key = path.connection_key();
        if let Ok(providers) = self.providers_with(&key).read() {
            if let Some(provider) = providers.get(&key) {
                return provider.home_dir();
            }
        }
        None
    }

    // === Convenience methods for common operations ===

    /// Dispatch an operation to the connected remote provider keyed by `path`.
    ///
    /// Returns `on_not_connected()` if no provider is registered for that connection
    /// or if the read lock is poisoned. The read guard is held while `on_remote`
    /// runs, matching the existing per-method behaviour.
    fn dispatch_remote<R, F, E>(&self, path: &VfsPath, on_remote: F, on_not_connected: E) -> R
    where
        F: FnOnce(&dyn VfsProvider) -> R,
        E: FnOnce() -> R,
    {
        let key = path.connection_key();
        let remote_providers = self.providers_with(&key);

        // Fast read path: if the cached provider is still healthy, run
        // the op against it directly. The actor publishes Disconnected
        // / Failed on `SftpInner` when its session is dead — in that
        // case we evict the zombie provider and report NotConnected so
        // the UI re-runs Connect.
        if let Ok(providers) = remote_providers.read() {
            if let Some(provider) = providers.get(&key) {
                match provider.connection_state() {
                    ConnectionState::Connected | ConnectionState::Connecting => {
                        return on_remote(&**provider);
                    }
                    ConnectionState::Disconnected | ConnectionState::Failed => {
                        // Drop the guard before taking the write lock.
                    }
                }
            } else {
                return on_not_connected();
            }
        } else {
            return on_not_connected();
        }

        if let Ok(mut providers) = remote_providers.write() {
            if let Some(provider) = providers.get(&key) {
                if matches!(
                    provider.connection_state(),
                    ConnectionState::Disconnected | ConnectionState::Failed
                ) {
                    providers.remove(&key);
                }
            }
        }
        on_not_connected()
    }

    /// List directory contents with caching.
    pub fn list_dir(&self, path: &VfsPath) -> VfsOperation<Vec<VfsEntry>> {
        // Check cache first
        if let Some(entries) = self.cache.get(path) {
            return VfsOperation::ready(Ok(entries));
        }

        // Use local provider for local paths
        if path.is_local() {
            // Cache will be updated when result is received by caller
            return self.local.list_dir(path);
        }

        self.dispatch_remote(
            path,
            |p| p.list_dir(path),
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Read a file.
    pub fn read_file(&self, path: &VfsPath) -> VfsOperation<Vec<u8>> {
        if path.is_local() {
            return self.local.read_file(path);
        }

        self.dispatch_remote(
            path,
            |p| p.read_file(path),
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Write a file.
    pub fn write_file(&self, path: &VfsPath, data: &[u8]) -> VfsOperation<()> {
        if path.is_local() {
            self.cache.invalidate_with_parent(path);
            return self.local.write_file(path, data);
        }

        self.dispatch_remote(
            path,
            |p| {
                self.cache.invalidate_with_parent(path);
                p.write_file(path, data)
            },
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Create an empty file where nothing has the name yet; see
    /// [`VfsProvider::create_file`].
    pub fn create_file(&self, path: &VfsPath) -> VfsOperation<()> {
        if path.is_local() {
            self.cache.invalidate_with_parent(path);
            return self.local.create_file(path);
        }

        self.dispatch_remote(
            path,
            |p| {
                self.cache.invalidate_with_parent(path);
                p.create_file(path)
            },
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Create a directory.
    pub fn create_dir(&self, path: &VfsPath) -> VfsOperation<()> {
        if path.is_local() {
            self.cache.invalidate_with_parent(path);
            return self.local.create_dir(path);
        }

        self.dispatch_remote(
            path,
            |p| {
                self.cache.invalidate_with_parent(path);
                p.create_dir(path)
            },
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Check if a path exists.
    pub fn exists(&self, path: &VfsPath) -> VfsOperation<bool> {
        if path.is_local() {
            return self.local.exists(path);
        }

        self.dispatch_remote(
            path,
            |p| p.exists(path),
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Get metadata for a path.
    pub fn metadata(&self, path: &VfsPath) -> VfsOperation<VfsMetadata> {
        if path.is_local() {
            return self.local.metadata(path);
        }

        self.dispatch_remote(
            path,
            |p| p.metadata(path),
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Get metadata for a path without following a final symlink.
    pub fn symlink_metadata(&self, path: &VfsPath) -> VfsOperation<VfsMetadata> {
        if path.is_local() {
            return self.local.symlink_metadata(path);
        }

        self.dispatch_remote(
            path,
            |p| p.symlink_metadata(path),
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Delete a file or directory.
    pub fn delete(&self, path: &VfsPath) -> VfsOperation<()> {
        if path.is_local() {
            self.cache.invalidate_with_parent(path);
            return self.local.delete(path);
        }

        self.dispatch_remote(
            path,
            |p| {
                self.cache.invalidate_with_parent(path);
                p.delete(path)
            },
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Delete a file, or a directory with everything in it. A symlink is
    /// removed as a link, what it points to is left alone.
    pub fn delete_recursive(&self, path: &VfsPath) -> VfsOperation<()> {
        if path.is_local() {
            self.cache.invalidate_with_parent(path);
            return self.local.delete_recursive(path);
        }

        self.dispatch_remote(
            path,
            |p| {
                self.cache.invalidate_with_parent(path);
                p.delete_recursive(path)
            },
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Rename / move a file or directory within the same provider.
    ///
    /// On SFTP and FTP this is an atomic server-side operation (no
    /// data is transferred), so this should be preferred over
    /// download+upload whenever source and destination share the same
    /// connection.
    pub fn rename(&self, from: &VfsPath, to: &VfsPath) -> VfsOperation<()> {
        if from.is_local() && to.is_local() {
            self.cache.invalidate_with_parent(from);
            self.cache.invalidate_with_parent(to);
            return self.local.rename(from, to);
        }

        self.dispatch_remote(
            from,
            |p| {
                self.cache.invalidate_with_parent(from);
                self.cache.invalidate_with_parent(to);
                p.rename(from, to)
            },
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Download a remote file to a local path.
    ///
    /// Returns the path to the downloaded local file.
    pub fn download(&self, remote: &VfsPath, local: &Path) -> VfsOperation<std::path::PathBuf> {
        if remote.is_local() {
            // For local paths, just copy
            return self.local.download(remote, local);
        }

        self.dispatch_remote(
            remote,
            |p| p.download(remote, local),
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Upload a local file to remote path.
    pub fn upload(&self, local: &Path, remote: &VfsPath) -> VfsOperation<()> {
        if remote.is_local() {
            // Just copy locally
            return self.local.upload(local, remote);
        }

        self.dispatch_remote(
            remote,
            |p| {
                self.cache.invalidate_with_parent(remote);
                p.upload(local, remote)
            },
            || VfsOperation::error(VfsError::NotConnected),
        )
    }

    /// Upload a local file to remote path with progress reporting.
    pub fn upload_with_progress(&self, local: &Path, remote: &VfsPath) -> VfsUploadOperation {
        if remote.is_local() {
            // For local, use default implementation (no progress)
            return self.local.upload_with_progress(local, remote);
        }

        self.dispatch_remote(
            remote,
            |p| {
                self.cache.invalidate_with_parent(remote);
                p.upload_with_progress(local, remote)
            },
            || VfsUploadOperation::error(VfsError::NotConnected),
        )
    }

    /// Download a remote file/directory to local path with progress and pause/cancel support.
    pub fn download_with_progress(&self, remote: &VfsPath, local: &Path) -> VfsDownloadOperation {
        if remote.is_local() {
            // For local, use default implementation
            return self.local.download_with_progress(remote, local);
        }

        self.dispatch_remote(
            remote,
            |p| p.download_with_progress(remote, local),
            || VfsDownloadOperation::error(VfsError::NotConnected),
        )
    }

    /// Copy a file/directory with progress and pause/cancel support.
    /// Works for both local and remote paths.
    pub fn copy_with_progress(&self, from: &VfsPath, to: &VfsPath) -> VfsCopyOperation {
        // Both must be local OR both must be on the same remote connection
        if from.is_local() && to.is_local() {
            return self.local.copy_with_progress(from, to);
        }

        if from.is_local() != to.is_local() {
            // Cross-protocol copy - not directly supported, use download/upload instead
            return VfsCopyOperation::error(VfsError::NotSupported(
                "Cross-protocol copy not supported. Use download/upload instead.".to_string(),
            ));
        }

        // Both remote - must be same connection
        let from_key = from.connection_key();
        let to_key = to.connection_key();
        if from_key != to_key {
            return VfsCopyOperation::error(VfsError::NotSupported(
                "Copy between different remote connections not supported".to_string(),
            ));
        }

        // Use the remote provider
        if let Ok(providers) = self.providers_with(&from_key).read() {
            if let Some(provider) = providers.get(&from_key) {
                return provider.copy_with_progress(from, to);
            }
        }

        VfsCopyOperation::error(VfsError::NotConnected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_vfs_manager_creation() {
        let manager = VfsManager::new();
        assert!(manager.local().is_connected());
        assert!(manager.active_connections().is_empty());
    }

    #[test]
    fn test_local_path_detection() {
        let local = VfsPath::local("/home/user");
        let remote = VfsPath::remote(VfsProtocol::Sftp, "host", "/path");

        assert!(VfsManager::is_local(&local));
        assert!(!VfsManager::is_local(&remote));
    }

    #[test]
    fn test_is_connected() {
        let manager = VfsManager::new();

        let local = VfsPath::local("/home/user");
        assert!(manager.is_connected(&local));

        let remote = VfsPath::remote(VfsProtocol::Sftp, "host", "/path");
        assert!(!manager.is_connected(&remote));
    }

    /// A provider whose disconnect waits until the test lets it go, as an
    /// FTP goodbye waits behind a transfer or a dead server.
    struct StuckOnDisconnect {
        release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
        disconnected: std::sync::mpsc::Sender<()>,
    }

    impl VfsProvider for StuckOnDisconnect {
        fn name(&self) -> &'static str {
            "stuck"
        }
        fn connection_state(&self) -> ConnectionState {
            ConnectionState::Connected
        }
        fn connect(&mut self, _: ConnectOptions) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn disconnect(&mut self) {
            let _ = self.release.lock().unwrap().recv();
            let _ = self.disconnected.send(());
        }
        fn list_dir(&self, _: &VfsPath) -> VfsOperation<Vec<VfsEntry>> {
            VfsOperation::ready(Ok(Vec::new()))
        }
        fn create_dir(&self, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn create_dir_all(&self, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn exists(&self, _: &VfsPath) -> VfsOperation<bool> {
            VfsOperation::ready(Ok(false))
        }
        fn metadata(&self, p: &VfsPath) -> VfsOperation<VfsMetadata> {
            VfsOperation::error(VfsError::NotFound {
                path: p.path.clone(),
            })
        }
        fn read_file(&self, _: &VfsPath) -> VfsOperation<Vec<u8>> {
            VfsOperation::ready(Ok(Vec::new()))
        }
        fn write_file(&self, _: &VfsPath, _: &[u8]) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn create_file(&self, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn delete(&self, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn delete_recursive(&self, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn rename(&self, _: &VfsPath, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn copy(&self, _: &VfsPath, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
        fn download(&self, _: &VfsPath, l: &Path) -> VfsOperation<std::path::PathBuf> {
            VfsOperation::ready(Ok(l.to_path_buf()))
        }
        fn upload(&self, _: &Path, _: &VfsPath) -> VfsOperation<()> {
            VfsOperation::ready(Ok(()))
        }
    }

    #[test]
    fn disconnect_returns_and_frees_the_lock_before_the_provider_says_goodbye() {
        let manager = VfsManager::new();
        let path = VfsPath::remote(VfsProtocol::Ftp, "host", "/");
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        manager.insert_provider(
            &path,
            Box::new(StuckOnDisconnect {
                release: std::sync::Mutex::new(release_rx),
                disconnected: done_tx,
            }),
        );
        assert!(manager.is_connected(&path));

        // The provider's disconnect is still stuck, yet this returns and
        // the providers lock is free for others.
        manager.disconnect(&path.connection_key());
        assert!(!manager.is_connected(&path));
        assert!(manager.active_connections().is_empty());
        assert!(done_rx.try_recv().is_err());

        // The disconnect still runs, once the provider is let go.
        release_tx.send(()).unwrap();
        done_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("the provider's disconnect ran");
    }

    /// A transfer between two servers reaches both, each through the
    /// manager that holds it.
    #[test]
    fn a_joined_manager_reaches_both_connections() {
        let connected = |host: &str| {
            let manager = VfsManager::new();
            let path = VfsPath::remote(VfsProtocol::Ftp, host, "/");
            manager.insert_provider(
                &path,
                Box::new(StuckOnDisconnect {
                    release: std::sync::Mutex::new(std::sync::mpsc::channel().1),
                    disconnected: std::sync::mpsc::channel().0,
                }),
            );
            (manager, path)
        };
        let (first, one) = connected("one");
        let (second, two) = connected("two");
        let joined = VfsManager::joined(&first, &second);
        for path in [&one, &two] {
            assert!(joined.is_connected(path));
            assert!(joined.list_dir(path).recv().is_ok());
        }

        second.disconnect(&two.connection_key());
        assert!(!joined.is_connected(&two));
        assert!(joined.is_connected(&one));
    }

    #[test]
    fn test_list_local_dir() {
        let manager = VfsManager::new();
        let path = VfsPath::local(std::env::temp_dir());

        let result = manager.list_dir(&path).recv();
        assert!(result.is_ok());
    }
}
