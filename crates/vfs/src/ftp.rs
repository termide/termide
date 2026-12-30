//! FTP (File Transfer Protocol) VFS provider.
//!
//! Uses the `suppaftp` crate for FTP connectivity.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use suppaftp::{FtpError, RustlsConnector, RustlsFtpStream, Status};

use crate::error::{VfsError, VfsResult};
use crate::local_part::LocalPart;
use crate::remote_part::{upload_whole, Dest, NotWritten, Swap, Uploading};
use crate::traits::VfsProvider;
use crate::types::{
    AuthMethod, ConnectOptions, ConnectionState, DownloadProgress, UploadProgress,
    VfsDownloadOperation, VfsEntry, VfsFileType, VfsMetadata, VfsOperation, VfsPath, VfsProtocol,
    VfsUploadOperation,
};

/// Default FTP port.
const DEFAULT_PORT: u16 = 21;

/// How long a connection attempt, or any read or write on the control or a
/// data connection, may stall before it fails, when the connect options
/// give no `timeout_secs`.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Open a TCP connection to `addr` (each address it resolves to, in turn)
/// within `timeout`, with reads and writes that fail after stalling as
/// long: without them a server that stops answering blocks the caller,
/// and everyone waiting for the connection's lock, for good.
fn connect_with_timeouts<A: ToSocketAddrs + ?Sized>(
    addr: &A,
    timeout: Duration,
) -> std::io::Result<TcpStream> {
    let mut last_error = None;
    for candidate in addr.to_socket_addrs()? {
        match TcpStream::connect_timeout(&candidate, timeout) {
            Ok(stream) => {
                stream.set_read_timeout(Some(timeout))?;
                stream.set_write_timeout(Some(timeout))?;
                return Ok(stream);
            }
            Err(e) => last_error = Some(e),
        }
    }
    Err(last_error.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "address resolved to nothing",
        )
    }))
}

/// Acquire FTP stream mutex lock, converting poison error to VfsError.
fn lock_ftp(
    stream: &Arc<Mutex<RustlsFtpStream>>,
) -> VfsResult<std::sync::MutexGuard<'_, RustlsFtpStream>> {
    stream.lock().map_err(|e| VfsError::RemoteError {
        message: format!("Failed to acquire FTP stream lock: {e}"),
    })
}

/// Run `f` on a thread of its own; the operation hears its result.
fn spawn<T, F>(f: F) -> VfsOperation<T>
where
    T: Send + 'static,
    F: FnOnce() -> VfsResult<T> + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    VfsOperation::new(rx)
}

/// FTP filesystem provider.
pub struct FtpProvider {
    /// FTP host.
    host: String,
    /// FTP port.
    port: u16,
    /// Username.
    username: Option<String>,
    /// Password (stored in memory for reconnection).
    password: Option<String>,
    /// Whether to use TLS (FTPS).
    use_tls: bool,
    /// Current connection state.
    state: ConnectionState,
    /// FTP stream (shared for thread safety).
    stream: Option<Arc<Mutex<RustlsFtpStream>>>,
}

impl FtpProvider {
    /// Create a new FTP provider.
    pub fn new(host: &str, port: Option<u16>, username: Option<&str>, use_tls: bool) -> Self {
        Self {
            host: host.to_string(),
            port: port.unwrap_or(if use_tls { 990 } else { DEFAULT_PORT }),
            username: username.map(String::from),
            password: None,
            use_tls,
            state: ConnectionState::Disconnected,
            stream: None,
        }
    }

    /// Convert VfsPath to remote path string.
    fn to_remote_path(path: &VfsPath) -> VfsResult<String> {
        if !matches!(path.protocol, VfsProtocol::Ftp | VfsProtocol::Ftps) {
            return Err(VfsError::InvalidPath(format!(
                "Expected FTP/FTPS path, got: {}",
                path
            )));
        }
        Ok(path.path.display().to_string())
    }

    /// Check if connected and return the stream.
    fn get_stream(&self) -> VfsResult<Arc<Mutex<RustlsFtpStream>>> {
        match &self.stream {
            Some(stream) => Ok(Arc::clone(stream)),
            None => Err(VfsError::NotConnected),
        }
    }

    /// Run `f` on the control connection on a thread of its own, holding
    /// the connection's lock for the whole call.
    fn run<T, F>(&self, f: F) -> VfsOperation<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut RustlsFtpStream) -> VfsResult<T> + Send + 'static,
    {
        let stream = match self.get_stream() {
            Ok(s) => s,
            Err(e) => return VfsOperation::error(e),
        };
        spawn(move || f(&mut *lock_ftp(&stream)?))
    }

    /// [`run`](Self::run) on the remote form of `path`.
    fn run_at<T, F>(&self, path: &VfsPath, f: F) -> VfsOperation<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut RustlsFtpStream, &str) -> VfsResult<T> + Send + 'static,
    {
        if self.stream.is_none() {
            return VfsOperation::error(VfsError::NotConnected);
        }
        match Self::to_remote_path(path) {
            Ok(remote) => self.run(move |ftp| f(ftp, &remote)),
            Err(e) => VfsOperation::error(e),
        }
    }

    /// Parse FTP LIST line into VfsEntry.
    fn parse_list_line(line: &str, parent_path: &VfsPath) -> Option<VfsEntry> {
        let (file_type, size, name) = list_line_entry(line)?;

        // Skip . and ..
        if name == "." || name == ".." {
            return None;
        }

        let path = parent_path.join(name);

        let metadata = VfsMetadata {
            file_type,
            size,
            modified: None,
            created: None,
            accessed: None,
            readonly: false,
            permissions: None,
        };

        Some(VfsEntry::new(name, path, metadata))
    }

    /// Extract password from ConnectOptions.
    fn extract_password(options: &ConnectOptions) -> String {
        match &options.auth {
            AuthMethod::Password(pwd) => pwd.clone(),
            AuthMethod::None => "anonymous@".to_string(),
            _ => "anonymous@".to_string(),
        }
    }

    /// Download the file `remote` to `local` on a thread of its own: a
    /// piece at a time, with progress, pause and cancel, into a sibling of
    /// `local` that takes its place once whole.
    fn start_download(&self, remote: &VfsPath, local: &Path) -> Started<PathBuf, DownloadProgress> {
        let (done_tx, done) = std::sync::mpsc::channel();
        let (progress_tx, progress) = std::sync::mpsc::channel();
        let pause = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let target = self
            .get_stream()
            .and_then(|stream| Ok((stream, Self::to_remote_path(remote)?)));
        let (local, flags) = (local.to_path_buf(), (pause.clone(), cancel.clone()));
        thread::spawn(move || {
            let result = target.and_then(|(stream, remote)| {
                let mut ftp = lock_ftp(&stream)?;
                download_file(&mut ftp, &remote, &local, &flags.0, &flags.1, &progress_tx)
                    .map(|()| local)
            });
            let _ = done_tx.send(result);
        });
        Started {
            done,
            progress,
            pause,
            cancel,
        }
    }

    /// Upload the file `local` to `remote` on a thread of its own, a piece
    /// at a time, with progress, pause and cancel.
    fn start_upload(&self, local: &Path, remote: &VfsPath) -> Started<(), UploadProgress> {
        let (done_tx, done) = std::sync::mpsc::channel();
        let (progress_tx, progress) = std::sync::mpsc::channel();
        let pause = Arc::new(AtomicBool::new(false));
        let cancel = Arc::new(AtomicBool::new(false));
        let target = self
            .get_stream()
            .and_then(|stream| Ok((stream, Self::to_remote_path(remote)?)));
        let (local, flags) = (local.to_path_buf(), (pause.clone(), cancel.clone()));
        thread::spawn(move || {
            let result = target.and_then(|(stream, remote)| {
                let mut ftp = lock_ftp(&stream)?;
                upload_file(&mut ftp, &local, &remote, &flags.0, &flags.1, &progress_tx)
            });
            let _ = done_tx.send(result);
        });
        Started {
            done,
            progress,
            pause,
            cancel,
        }
    }
}

/// Size of the pieces a transfer moves between checks for pause and cancel.
const PIECE: usize = 256 * 1024;

/// A transfer started on its thread.
struct Started<T, P> {
    done: Receiver<VfsResult<T>>,
    progress: Receiver<P>,
    pause: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
}

/// Copy `from` into `to` a piece at a time, waiting out a pause and
/// stopping with `Cancelled` on a cancel between pieces; `moved` hears of
/// each piece through.
fn pump(
    from: &mut dyn Read,
    to: &mut dyn Write,
    pause: &AtomicBool,
    cancel: &AtomicBool,
    mut moved: impl FnMut(u64),
) -> VfsResult<()> {
    let mut buf = vec![0; PIECE];
    loop {
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(VfsError::Cancelled);
            }
            if !pause.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(50));
        }
        let n = match from.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(VfsError::Io(e)),
        };
        if n == 0 {
            to.flush()?;
            return Ok(());
        }
        to.write_all(&buf[..n])?;
        moved(n as u64);
    }
}

fn download_file(
    ftp: &mut RustlsFtpStream,
    remote: &str,
    local: &Path,
    pause: &AtomicBool,
    cancel: &AtomicBool,
    progress: &Sender<DownloadProgress>,
) -> VfsResult<()> {
    let total = ftp.size(remote).map(|s| s as u64).unwrap_or(0);
    let mut report = DownloadProgress {
        bytes_downloaded: 0,
        total_bytes: total,
        current_file: Path::new(remote)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned()),
        files_downloaded: 0,
        total_files: 1,
        current_file_bytes: 0,
        current_file_total: total,
    };
    let _ = progress.send(report.clone());
    let mut part = LocalPart::create(local)?;
    let mut data = ftp
        .retr_as_stream(remote)
        .map_err(|e| VfsError::Ftp(format!("retr {remote}: {e}")))?;
    let pumped = pump(&mut data, &mut part, pause, cancel, |n| {
        report.bytes_downloaded += n;
        report.current_file_bytes += n;
        let _ = progress.send(report.clone());
    });
    match pumped {
        Ok(()) => ftp
            .finalize_retr_stream(data)
            .map_err(|e| VfsError::Ftp(format!("retr {remote}: {e}")))?,
        Err(e) => {
            // The part goes with `part`; the control channel is told.
            let _ = ftp.abort(data);
            return Err(e);
        }
    }
    part.persist(local)?;
    report.files_downloaded = 1;
    let _ = progress.send(report);
    Ok(())
}

/// One file on its way up.
struct Upload<'a> {
    ftp: &'a mut RustlsFtpStream,
    source: std::fs::File,
    pause: &'a AtomicBool,
    cancel: &'a AtomicBool,
    progress: &'a Sender<UploadProgress>,
    report: UploadProgress,
}

/// A path as an FTP command takes it.
fn command_path(path: &Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text
    }
}

/// Whether `e` is the server saying no, rather than the connection failing.
fn is_refusal(e: &FtpError) -> bool {
    matches!(e, FtpError::UnexpectedResponse(_))
}

impl Swap for Upload<'_> {
    fn rename(&mut self, from: &Path, to: &Path) -> VfsResult<()> {
        self.ftp
            .rename(command_path(from), command_path(to))
            .map_err(|e| VfsError::Ftp(format!("rename to {}: {e}", to.display())))
    }

    /// Most servers replace the file on `RNTO`; some, IIS among them,
    /// refuse a taken name.
    fn rename_over(&mut self, from: &Path, to: &Path) -> VfsResult<bool> {
        match self.ftp.rename(command_path(from), command_path(to)) {
            Ok(()) => Ok(true),
            Err(e) if is_refusal(&e) => Ok(false),
            Err(e) => Err(VfsError::Ftp(format!("rename to {}: {e}", to.display()))),
        }
    }

    fn remove(&mut self, file: &Path) -> VfsResult<()> {
        TreeOps::remove_file(self.ftp, &command_path(file))
    }
}

impl Uploading for Upload<'_> {
    /// `SIZE` tells whether a file is there; the listing, asked for only
    /// then, whether it is a link and what its mode is. A file the listing
    /// leaves out, as some servers do hidden ones, is taken for a regular one.
    fn existing(&mut self, target: &Path) -> VfsResult<Option<VfsMetadata>> {
        match self.ftp.size(command_path(target)) {
            Ok(_) => Ok(Some(
                listed(self.ftp, target).unwrap_or_else(|| VfsMetadata::file(0)),
            )),
            Err(FtpError::UnexpectedResponse(reply)) if reply.status == Status::FileUnavailable => {
                Ok(None)
            }
            // A server without `SIZE`.
            Err(e) if is_refusal(&e) => Ok(listed(self.ftp, target)),
            Err(e) => Err(VfsError::Ftp(format!("size {}: {e}", target.display()))),
        }
    }

    fn write(&mut self, path: &Path, _: Dest) -> Result<(), NotWritten> {
        let path = command_path(path);
        let failed = |e: FtpError| VfsError::Ftp(format!("stor {path}: {e}"));
        let mut data = self.ftp.put_with_stream(&path).map_err(|e| match &e {
            FtpError::UnexpectedResponse(reply)
                if matches!(reply.status, Status::FileUnavailable | Status::BadFilename) =>
            {
                NotWritten::Refused(failed(e))
            }
            _ => NotWritten::NotOpened(failed(e)),
        })?;
        let (report, progress) = (&mut self.report, self.progress);
        let pumped = pump(&mut self.source, &mut data, self.pause, self.cancel, |n| {
            report.bytes_uploaded += n;
            report.current_file_bytes += n;
            let _ = progress.send(report.clone());
        });
        // Closing the data channel ends the upload either way; the reply is
        // what tells a whole one.
        let finished = self.ftp.finalize_put_stream(data).map_err(failed);
        pumped.and(finished).map_err(NotWritten::Cut)
    }

    /// `SITE CHMOD`, which not every server has. One refusing it is forgiven
    /// unless its listing shows that the part got another mode.
    fn set_mode(&mut self, part: &Path, mode: u32) -> VfsResult<()> {
        let path = command_path(part);
        let Err(e) = self.ftp.site(format!("CHMOD {mode:o} {path}")) else {
            return Ok(());
        };
        let has = listed(self.ftp, part).and_then(|meta| meta.permissions);
        if is_refusal(&e) && has.is_none_or(|has| has == mode) {
            log::info!("{path}: mode {mode:o} not set: {e}");
            return Ok(());
        }
        Err(VfsError::Ftp(format!("chmod {path}: {e}")))
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// `path` as its directory's listing shows it, a link not followed.
fn listed(ftp: &mut RustlsFtpStream, path: &Path) -> Option<VfsMetadata> {
    let name = path.file_name()?.to_string_lossy();
    let lines = TreeOps::list(ftp, &command_path(path.parent()?)).ok()?;
    lines.iter().find_map(|line| {
        let (file_type, size, listed) = list_line_entry(line)?;
        (listed == name).then(|| VfsMetadata {
            file_type,
            permissions: line.split_whitespace().next().and_then(list_line_mode),
            ..VfsMetadata::file(size)
        })
    })
}

/// The permission bits of a Unix-style listing's first field, `-rwxr-xr-x`.
fn list_line_mode(perms: &str) -> Option<u32> {
    let flags = perms.as_bytes().get(1..10)?;
    let mut mode = 0;
    for (i, flag) in flags.iter().enumerate() {
        let bit = 1 << (8 - i);
        // setuid, setgid and sticky show in place of the three `x`.
        let special = 0o4000 >> (i / 3);
        mode |= match (i % 3, flag) {
            (_, b'-') => 0,
            (0, b'r') | (1, b'w') | (2, b'x') => bit,
            (2, b's' | b't') => bit | special,
            (2, b'S' | b'T') => special,
            _ => return None,
        };
    }
    Some(mode)
}

/// Upload `local` to `remote`, through a part beside it: STOR itself writes
/// the file in place, and a cut one would cost what it held.
fn upload_file(
    ftp: &mut RustlsFtpStream,
    local: &Path,
    remote: &str,
    pause: &AtomicBool,
    cancel: &AtomicBool,
    progress: &Sender<UploadProgress>,
) -> VfsResult<()> {
    let source = std::fs::File::open(local)?;
    let total = source.metadata().map(|m| m.len()).unwrap_or(0);
    let report = UploadProgress {
        bytes_uploaded: 0,
        total_bytes: total,
        current_file: local.file_name().map(|n| n.to_string_lossy().into_owned()),
        files_uploaded: 0,
        total_files: 1,
        current_file_bytes: 0,
        current_file_total: total,
    };
    let _ = progress.send(report.clone());
    let mut upload = Upload {
        ftp,
        source,
        pause,
        cancel,
        progress,
        report,
    };
    upload_whole(&mut upload, Path::new(remote))?;
    let mut report = upload.report;
    report.files_uploaded = 1;
    let _ = progress.send(report);
    Ok(())
}

impl Drop for FtpProvider {
    fn drop(&mut self) {
        // Zero out password bytes in memory before deallocation
        if let Some(ref mut pw) = self.password {
            // SAFETY: zeroing owned String bytes that are valid for pw.len()
            unsafe {
                std::ptr::write_bytes(pw.as_mut_vec().as_mut_ptr(), 0, pw.len());
            }
        }
    }
}

impl VfsProvider for FtpProvider {
    fn name(&self) -> &'static str {
        if self.use_tls {
            "ftps"
        } else {
            "ftp"
        }
    }

    fn connection_state(&self) -> ConnectionState {
        self.state
    }

    fn connect(&mut self, options: ConnectOptions) -> VfsOperation<()> {
        let host = self.host.clone();
        let port = self.port;
        let use_tls = self.use_tls;
        let username = self
            .username
            .clone()
            .unwrap_or_else(|| "anonymous".to_string());
        let password = Self::extract_password(&options);
        let timeout = options
            .timeout_secs
            .map_or(DEFAULT_TIMEOUT, Duration::from_secs);

        // Store password for potential reconnection
        self.password = Some(password.clone());

        let (tx, rx) = std::sync::mpsc::channel();

        thread::spawn(move || {
            let result = (|| -> VfsResult<RustlsFtpStream> {
                // Connect to FTP server
                let addr = format!("{}:{}", host, port);
                log::info!(
                    "FTP: Connecting to {} (TLS: {})",
                    addr,
                    if use_tls { "yes" } else { "no" }
                );

                let control = connect_with_timeouts(&addr, timeout).map_err(|e| {
                    VfsError::ConnectionFailed(format!("FTP connection failed: {}", e))
                })?;
                let mut stream = RustlsFtpStream::connect_with_stream(control)
                    .map_err(|e| {
                        VfsError::ConnectionFailed(format!("FTP connection failed: {}", e))
                    })?
                    .passive_stream_builder(move |data_addr| {
                        connect_with_timeouts(&data_addr, timeout)
                            .map_err(suppaftp::FtpError::ConnectionError)
                    });

                // Upgrade to TLS if requested (explicit FTPS / STARTTLS),
                // trusting the roots termide's HTTP clients do.
                if use_tls {
                    let tls_connector = RustlsConnector::from(termide_http::tls_config());
                    stream = stream.into_secure(tls_connector, &host).map_err(|e| {
                        VfsError::ConnectionFailed(format!("TLS upgrade failed: {}", e))
                    })?;
                    log::info!("FTP: TLS connection established to {}", addr);
                }

                // Login
                stream.login(&username, &password).map_err(|e| {
                    VfsError::AuthenticationFailed(format!("FTP login failed: {}", e))
                })?;

                // Set binary transfer mode
                stream.transfer_type(suppaftp::types::FileType::Binary).ok();

                log::info!("FTP: Connected and logged in to {}", addr);
                Ok(stream)
            })();

            let _ = tx.send(result);
        });

        // Wait for connection result
        match rx.recv() {
            Ok(Ok(stream)) => {
                self.stream = Some(Arc::new(Mutex::new(stream)));
                self.state = ConnectionState::Connected;
                VfsOperation::ready(Ok(()))
            }
            Ok(Err(e)) => {
                self.state = ConnectionState::Failed;
                VfsOperation::ready(Err(e))
            }
            Err(_) => {
                self.state = ConnectionState::Failed;
                VfsOperation::error(VfsError::RemoteError {
                    message: "Connection thread failed".to_string(),
                })
            }
        }
    }

    fn disconnect(&mut self) {
        if let Some(stream) = self.stream.take() {
            if let Ok(mut ftp) = stream.lock() {
                let _ = ftp.quit();
            }
        }
        self.state = ConnectionState::Disconnected;
    }

    fn list_dir(&self, path: &VfsPath) -> VfsOperation<Vec<VfsEntry>> {
        let parent_path = path.clone();
        self.run_at(path, move |ftp, remote_path| {
            // Change to directory
            ftp.cwd(remote_path)
                .map_err(|e| VfsError::Ftp(format!("cwd to {remote_path}: {e}")))?;

            // Get directory listing
            let listing = ftp.list(None).map_err(|e| VfsError::RemoteError {
                message: format!("Failed to list directory: {}", e),
            })?;

            Ok(listing
                .iter()
                .filter_map(|line| Self::parse_list_line(line, &parent_path))
                .collect())
        })
    }

    fn create_dir(&self, path: &VfsPath) -> VfsOperation<()> {
        self.run_at(path, |ftp, remote_path| {
            ftp.mkdir(remote_path).map_err(|e| VfsError::RemoteError {
                message: format!("Failed to create directory: {}", e),
            })
        })
    }

    fn create_dir_all(&self, path: &VfsPath) -> VfsOperation<()> {
        // FTP doesn't have mkdir -p, so we need to create each level
        // For simplicity, just try to create the final directory
        self.create_dir(path)
    }

    fn exists(&self, path: &VfsPath) -> VfsOperation<bool> {
        self.run_at(path, |ftp, remote_path| {
            // Try to get size - if it works, file exists
            if ftp.size(remote_path).is_ok() {
                return Ok(true);
            }

            // Try to CWD - if it works, directory exists
            let cwd = ftp.pwd().ok();
            if ftp.cwd(remote_path).is_ok() {
                // Restore original directory
                if let Some(dir) = cwd {
                    let _ = ftp.cwd(&dir);
                }
                return Ok(true);
            }

            Ok(false)
        })
    }

    fn metadata(&self, path: &VfsPath) -> VfsOperation<VfsMetadata> {
        self.run_at(path, |ftp, remote_path| {
            // Try to get file size first
            if let Ok(size) = ftp.size(remote_path) {
                // Try to get modification time
                let modified = ftp.mdtm(remote_path).ok().map(|dt| {
                    SystemTime::UNIX_EPOCH
                        + std::time::Duration::from_secs(dt.and_utc().timestamp() as u64)
                });

                return Ok(VfsMetadata {
                    file_type: VfsFileType::File,
                    size: size as u64,
                    modified,
                    created: None,
                    accessed: None,
                    readonly: false,
                    permissions: None,
                });
            }

            // Check if it's a directory
            let cwd = ftp.pwd().ok();
            if ftp.cwd(remote_path).is_ok() {
                // Restore original directory
                if let Some(dir) = cwd {
                    let _ = ftp.cwd(&dir);
                }
                return Ok(VfsMetadata::directory());
            }

            Err(VfsError::NotFound {
                path: PathBuf::from(remote_path),
            })
        })
    }

    /// FTP has no lstat: `SIZE` and `CWD` both follow a link. The parent's
    /// listing marks a link with `l`, so a link found there is reported as
    /// one; anything else falls back to `metadata`.
    fn symlink_metadata(&self, path: &VfsPath) -> VfsOperation<VfsMetadata> {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return self.metadata(path);
        };
        let name = name.to_string_lossy().into_owned();
        let listing = self.list_dir(&parent);
        let followed = self.metadata(path);

        spawn(move || {
            let link = listing.recv().ok().and_then(|entries| {
                entries.into_iter().find(|entry| {
                    entry.name == name && entry.metadata.file_type == VfsFileType::Symlink
                })
            });
            match link {
                Some(entry) => Ok(entry.metadata),
                None => followed.recv(),
            }
        })
    }

    fn read_file(&self, path: &VfsPath) -> VfsOperation<Vec<u8>> {
        self.run_at(path, |ftp, remote_path| {
            let mut data = Vec::new();
            let mut reader = ftp
                .retr_as_buffer(remote_path)
                .map_err(|e| VfsError::Ftp(format!("retr {remote_path}: {e}")))?;

            reader.read_to_end(&mut data).map_err(VfsError::Io)?;

            Ok(data)
        })
    }

    fn write_file(&self, path: &VfsPath, data: &[u8]) -> VfsOperation<()> {
        let data = data.to_vec();
        self.run_at(path, move |ftp, remote_path| {
            let mut reader = std::io::Cursor::new(data);
            ftp.put_file(remote_path, &mut reader)
                .map_err(|e| VfsError::RemoteError {
                    message: format!("Failed to upload file: {}", e),
                })?;
            Ok(())
        })
    }

    /// FTP has no exclusive create (`STOU` picks a name of its own), so the
    /// name is looked up first — the parent's listing too, which shows a
    /// dangling link — and written only when free. A name another client
    /// takes between the two is still replaced.
    fn create_file(&self, path: &VfsPath) -> VfsOperation<()> {
        let stream = match self.get_stream() {
            Ok(s) => s,
            Err(e) => return VfsOperation::error(e),
        };
        let remote_path = match Self::to_remote_path(path) {
            Ok(p) => p,
            Err(e) => return VfsOperation::error(e),
        };
        // The lookup takes the connection's lock itself, so this waits for
        // it before locking rather than going through `run`.
        let lookup = self.symlink_metadata(path);
        let shown = path.path.clone();

        spawn(move || {
            match lookup.recv() {
                Ok(_) => return Err(VfsError::AlreadyExists { path: shown }),
                Err(VfsError::NotFound { .. }) => {}
                Err(e) => return Err(e),
            }
            let mut ftp = lock_ftp(&stream)?;
            ftp.put_file(&remote_path, &mut std::io::empty())
                .map_err(|e| VfsError::RemoteError {
                    message: format!("Failed to upload file: {}", e),
                })?;
            Ok(())
        })
    }

    fn delete(&self, path: &VfsPath) -> VfsOperation<()> {
        self.run_at(path, |ftp, remote_path| {
            // Try to delete as file first
            if ftp.rm(remote_path).is_ok() {
                return Ok(());
            }

            // Try to delete as directory
            ftp.rmdir(remote_path).map_err(|e| VfsError::RemoteError {
                message: format!("Failed to delete: {}", e),
            })
        })
    }

    /// FTP has no recursive delete, so the tree is walked: a directory's
    /// listing first, its entries depth-first, then the directory itself.
    /// The path is looked up as `symlink_metadata` does, so a link to a
    /// directory is removed as a link and its target kept.
    fn delete_recursive(&self, path: &VfsPath) -> VfsOperation<()> {
        let stream = match self.get_stream() {
            Ok(s) => s,
            Err(e) => return VfsOperation::error(e),
        };
        let remote_path = match Self::to_remote_path(path) {
            Ok(p) => p,
            Err(e) => return VfsOperation::error(e),
        };
        // The lookup takes the connection's lock itself, as in `create_file`.
        let lookup = self.symlink_metadata(path);

        spawn(move || {
            let is_dir = lookup.recv()?.file_type == VfsFileType::Directory;
            let mut ftp = lock_ftp(&stream)?;
            if is_dir {
                delete_tree(&mut *ftp, &remote_path, 0)
            } else {
                TreeOps::remove_file(&mut *ftp, &remote_path)
            }
        })
    }

    fn rename(&self, from: &VfsPath, to: &VfsPath) -> VfsOperation<()> {
        let to_path = match Self::to_remote_path(to) {
            Ok(p) => p,
            Err(e) => return VfsOperation::error(e),
        };
        self.run_at(from, move |ftp, from_path| {
            ftp.rename(from_path, &to_path)
                .map_err(|e| VfsError::RemoteError {
                    message: format!("Failed to rename: {}", e),
                })
        })
    }

    fn copy(&self, from: &VfsPath, to: &VfsPath) -> VfsOperation<()> {
        // FTP doesn't support server-side copy
        // Would need to download and re-upload
        let _ = (from, to);
        VfsOperation::error(VfsError::NotSupported(
            "FTP does not support server-side copy".to_string(),
        ))
    }

    fn download(&self, remote: &VfsPath, local: &Path) -> VfsOperation<PathBuf> {
        VfsOperation::new(self.start_download(remote, local).done)
    }

    fn download_with_progress(&self, remote: &VfsPath, local: &Path) -> VfsDownloadOperation {
        let started = self.start_download(remote, local);
        VfsDownloadOperation::new(
            started.done,
            started.progress,
            started.pause,
            started.cancel,
        )
    }

    fn upload(&self, local: &Path, remote: &VfsPath) -> VfsOperation<()> {
        VfsOperation::new(self.start_upload(local, remote).done)
    }

    fn upload_with_progress(&self, local: &Path, remote: &VfsPath) -> VfsUploadOperation {
        let started = self.start_upload(local, remote);
        VfsUploadOperation::new(
            started.done,
            started.progress,
            started.pause,
            started.cancel,
        )
    }

    fn supported_auth_methods(&self) -> Vec<AuthMethod> {
        vec![AuthMethod::Password(String::new()), AuthMethod::None]
    }

    fn supports_recursive(&self) -> bool {
        false
    }

    fn home_dir(&self) -> Option<VfsPath> {
        None
    }
}

/// The calls a recursive delete makes, apart so the walk can be tested
/// without a server.
trait TreeOps {
    fn remove_file(&mut self, path: &str) -> VfsResult<()>;
    fn remove_dir(&mut self, path: &str) -> VfsResult<()>;
    /// The `LIST` lines of the directory `dir`.
    fn list(&mut self, dir: &str) -> VfsResult<Vec<String>>;
}

impl TreeOps for RustlsFtpStream {
    fn remove_file(&mut self, path: &str) -> VfsResult<()> {
        self.rm(path)
            .map_err(|e| VfsError::Ftp(format!("dele {path}: {e}")))
    }

    fn remove_dir(&mut self, path: &str) -> VfsResult<()> {
        self.rmdir(path)
            .map_err(|e| VfsError::Ftp(format!("rmd {path}: {e}")))
    }

    fn list(&mut self, dir: &str) -> VfsResult<Vec<String>> {
        // As `list_dir`: some servers take no path with spaces after LIST.
        self.cwd(dir)
            .map_err(|e| VfsError::Ftp(format!("cwd to {dir}: {e}")))?;
        RustlsFtpStream::list(self, None).map_err(|e| VfsError::Ftp(format!("list {dir}: {e}")))
    }
}

/// Delete the directory `dir` with everything under it, children first.
/// Only what the listing marks as a directory is descended into; a link
/// is removed as a link.
fn delete_tree(ops: &mut impl TreeOps, dir: &str, depth: usize) -> VfsResult<()> {
    if depth > crate::MAX_RECURSION_DEPTH {
        return Err(VfsError::RemoteError {
            message: format!("{dir}: nested too deep to delete"),
        });
    }
    for line in ops.list(dir)? {
        let Some((file_type, _, name)) = list_line_entry(&line) else {
            continue;
        };
        if name == "." || name == ".." {
            continue;
        }
        let child = format!("{}/{name}", dir.trim_end_matches('/'));
        if file_type == VfsFileType::Directory {
            delete_tree(ops, &child, depth + 1)?;
        } else {
            ops.remove_file(&child)?;
        }
    }
    ops.remove_dir(dir)
}

/// The type, size and name a Unix-style `LIST` line gives, or `None` for
/// a line of another shape.
fn list_line_entry(line: &str) -> Option<(VfsFileType, u64, &str)> {
    // drwxr-xr-x  2 user group  4096 Jan 01 12:00 dirname
    // -rw-r--r--  1 user group 12345 Jan 01 12:00 filename
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 9 {
        return None;
    }
    let perms = parts[0];
    let size: u64 = parts[4].parse().unwrap_or(0);
    let file_type = if perms.starts_with('d') {
        VfsFileType::Directory
    } else if perms.starts_with('l') {
        VfsFileType::Symlink
    } else {
        VfsFileType::File
    };
    Some((file_type, size, list_line_name(line, file_type)?))
}

/// The name in a Unix-style `LIST` line: everything after the eighth field,
/// spaces inside it kept as they are. A symlink's line ends in
/// `name -> target`; the target is not part of the name.
fn list_line_name(line: &str, file_type: VfsFileType) -> Option<&str> {
    let mut rest = line.trim_end_matches(['\r', '\n']);
    for _ in 0..8 {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace)?;
        rest = &rest[end..];
    }
    let mut name = rest.trim_start();
    if file_type == VfsFileType::Symlink {
        if let Some((link, _target)) = name.split_once(" -> ") {
            name = link;
        }
    }
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connect_gives_up_on_a_server_that_never_greets() {
        // Accepts the connection and then says nothing, as a hung server.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let _server = thread::spawn(move || {
            let held: Vec<_> = listener.incoming().take(1).collect();
            thread::sleep(Duration::from_secs(10));
            drop(held);
        });

        let mut provider = FtpProvider::new("127.0.0.1", Some(port), None, false);
        let started = std::time::Instant::now();
        let result = provider
            .connect(ConnectOptions::default().with_timeout(1))
            .recv();
        assert!(result.is_err(), "connected to a mute server");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "waited {:?} for the greeting",
            started.elapsed()
        );
        assert_eq!(provider.connection_state(), ConnectionState::Failed);
    }

    #[test]
    fn list_line_name_keeps_inner_spaces() {
        assert_eq!(
            list_line_name(
                "-rw-r--r--  1 user group 12 Jan 01 12:00 two  spaces.txt\r",
                VfsFileType::File
            ),
            Some("two  spaces.txt")
        );
    }

    #[test]
    fn list_line_name_drops_a_symlink_target() {
        let line = "lrwxrwxrwx  1 user group 4 Jan 01 12:00 www -> /var/www";
        assert_eq!(list_line_name(line, VfsFileType::Symlink), Some("www"));
        let parent = VfsPath::remote(VfsProtocol::Ftp, "host", "/home");
        let entry = FtpProvider::parse_list_line(line, &parent).unwrap();
        assert_eq!(entry.name, "www");
        assert_eq!(entry.metadata.file_type, VfsFileType::Symlink);
        assert_eq!(entry.path, parent.join("www"));
    }

    #[test]
    fn list_line_name_needs_nine_fields() {
        assert_eq!(
            list_line_name("-rw-r--r-- 1 user group 12 Jan 01 12:00", VfsFileType::File),
            None
        );
    }

    #[test]
    fn a_transfer_moves_in_pieces_and_stops_on_a_cancel() {
        let data = vec![7u8; PIECE * 2 + 10];
        let (pause, cancel) = (AtomicBool::new(false), AtomicBool::new(false));
        let mut out = Vec::new();
        let mut pieces = Vec::new();
        pump(&mut &data[..], &mut out, &pause, &cancel, |n| {
            pieces.push(n)
        })
        .unwrap();
        assert_eq!(out, data);
        assert_eq!(pieces.iter().sum::<u64>(), data.len() as u64);
        assert!(pieces.len() >= 3, "{pieces:?}");

        // A cancel during the transfer stops it after the piece in hand.
        let mut out = Vec::new();
        let result = pump(&mut &data[..], &mut out, &pause, &cancel, |_| {
            cancel.store(true, Ordering::Relaxed)
        });
        assert!(matches!(result, Err(VfsError::Cancelled)), "{result:?}");
        assert_eq!(out.len(), PIECE);
    }

    /// A server's tree as `LIST` lines per directory; records the calls.
    #[derive(Default)]
    struct FakeTree {
        dirs: std::collections::HashMap<String, Vec<String>>,
        calls: Vec<String>,
    }

    impl TreeOps for FakeTree {
        fn remove_file(&mut self, path: &str) -> VfsResult<()> {
            self.calls.push(format!("dele {path}"));
            Ok(())
        }
        fn remove_dir(&mut self, path: &str) -> VfsResult<()> {
            self.calls.push(format!("rmd {path}"));
            Ok(())
        }
        fn list(&mut self, dir: &str) -> VfsResult<Vec<String>> {
            self.calls.push(format!("list {dir}"));
            Ok(self.dirs.get(dir).cloned().unwrap_or_default())
        }
    }

    #[test]
    fn a_tree_is_deleted_children_first_and_a_link_is_not_followed() {
        let line = |kind: &str, name: &str| format!("{kind}rwxr-xr-x 1 u g 4 Jan 01 12:00 {name}");
        let mut tree = FakeTree::default();
        tree.dirs.insert(
            "/srv/x".into(),
            vec![
                line("d", "."),
                line("d", ".."),
                line("-", "a file"),
                line("d", "sub"),
                line("l", "www -> /var/www"),
            ],
        );
        tree.dirs
            .insert("/srv/x/sub".into(), vec![line("-", "deep.txt")]);

        delete_tree(&mut tree, "/srv/x", 0).unwrap();
        assert_eq!(
            tree.calls,
            [
                "list /srv/x",
                "dele /srv/x/a file",
                "list /srv/x/sub",
                "dele /srv/x/sub/deep.txt",
                "rmd /srv/x/sub",
                "dele /srv/x/www",
                "rmd /srv/x",
            ]
        );
    }

    /// Name to mode and content: the one directory of an FTP server.
    type Files = Arc<Mutex<std::collections::BTreeMap<String, (String, Vec<u8>)>>>;

    /// An FTP server for one connection, holding `files` in `/d`. With
    /// `!replaces`, `RNTO` refuses a taken name.
    fn serve(files: Files, replaces: bool) -> u16 {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            let (control, _) = listener.accept().unwrap();
            let mut answers = control.try_clone().unwrap();
            let mut say = move |text: &str| answers.write_all(format!("{text}\r\n").as_bytes());
            let mut data = None;
            let mut renamed = String::new();
            say("220 ready").unwrap();
            for line in BufReader::new(control).lines() {
                let Ok(line) = line else { return };
                let (command, arg) = line.split_once(' ').unwrap_or((&line, ""));
                let name = arg.rsplit('/').next().unwrap_or_default().to_string();
                let taken = files.lock().unwrap().contains_key(&name);
                let answer = match command {
                    "USER" => "331 password".to_string(),
                    "PASS" => "230 in".to_string(),
                    "TYPE" => "200 ok".to_string(),
                    "CWD" => "250 ok".to_string(),
                    "SIZE" if taken => format!("213 {}", files.lock().unwrap()[&name].1.len()),
                    "PASV" => {
                        let channel = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                        let port = channel.local_addr().unwrap().port();
                        data = Some(channel);
                        format!("227 at (127,0,0,1,{},{})", port / 256, port % 256)
                    }
                    "LIST" => {
                        let (mut channel, _) = data.take().unwrap().accept().unwrap();
                        say("150 here").unwrap();
                        for (name, (mode, held)) in files.lock().unwrap().iter() {
                            let size = held.len();
                            write!(channel, "{mode} 1 u g {size} Jan 01 12:00 {name}\r\n").unwrap();
                        }
                        "226 done".to_string()
                    }
                    "STOR" => {
                        let (mut channel, _) = data.take().unwrap().accept().unwrap();
                        let mut fresh = ("-rw-r--r--".to_string(), Vec::new());
                        if let Some((mode, _)) = files.lock().unwrap().get(&name) {
                            fresh.0 = mode.clone();
                        }
                        files.lock().unwrap().insert(name.clone(), fresh);
                        say("150 go on").unwrap();
                        let mut piece = [0; 4096];
                        while let Ok(n @ 1..) = channel.read(&mut piece) {
                            let mut files = files.lock().unwrap();
                            files.get_mut(&name).unwrap().1.extend(&piece[..n]);
                        }
                        "226 done".to_string()
                    }
                    "SITE" if arg.starts_with("CHMOD 600 ") => {
                        files.lock().unwrap().get_mut(&name).unwrap().0 = "-rw-------".into();
                        "200 ok".to_string()
                    }
                    "RNFR" if taken => {
                        renamed = name;
                        "350 to".to_string()
                    }
                    "RNTO" if replaces || !taken => {
                        let mut files = files.lock().unwrap();
                        let held = files.remove(&renamed).unwrap();
                        files.insert(name, held);
                        "250 ok".to_string()
                    }
                    "DELE" if taken => {
                        files.lock().unwrap().remove(&name);
                        "250 ok".to_string()
                    }
                    _ => "550 no".to_string(),
                };
                if say(&answer).is_err() {
                    return;
                }
            }
        });
        port
    }

    #[test]
    fn an_upload_replaces_a_file_only_once_whole() {
        for replaces in [true, false] {
            let old = ("-rw-------".to_string(), b"old".to_vec());
            let files = Files::default();
            files.lock().unwrap().insert("f".into(), old.clone());
            let port = serve(Arc::clone(&files), replaces);
            let mut ftp = FtpProvider::new("127.0.0.1", Some(port), Some("u"), false);
            ftp.connect(ConnectOptions::with_password("p"))
                .recv()
                .unwrap();
            let target = VfsPath::remote(VfsProtocol::Ftp, "127.0.0.1", "/d/f");
            let dir = tempfile::tempdir().unwrap();
            let local = dir.path().join("f");
            // More than the sockets hold, so a cancel finds it under way.
            std::fs::write(&local, vec![b'n'; 40_000_000]).unwrap();

            let upload = ftp.upload_with_progress(&local, &target);
            while upload
                .drain_progress()
                .is_none_or(|p| p.bytes_uploaded == 0)
            {
                thread::sleep(Duration::from_millis(1));
            }
            upload.cancel();
            let result = loop {
                if let Some(result) = upload.try_recv() {
                    break result;
                }
                thread::sleep(Duration::from_millis(1));
            };
            assert!(matches!(result, Err(VfsError::Cancelled)), "{result:?}");
            assert_eq!(*files.lock().unwrap(), [("f".to_string(), old)].into());

            std::fs::write(&local, b"new").unwrap();
            ftp.upload(&local, &target).recv().unwrap();
            let new = ("-rw-------".to_string(), b"new".to_vec());
            assert_eq!(*files.lock().unwrap(), [("f".to_string(), new)].into());
        }
    }

    #[test]
    fn a_listing_tells_the_mode() {
        assert_eq!(list_line_mode("-rw-r-----"), Some(0o640));
        assert_eq!(list_line_mode("-rwsr-xr-t+"), Some(0o5755));
        assert_eq!(list_line_mode("-rw-r-Sr--"), Some(0o2644));
        assert_eq!(list_line_mode("01-02-26"), None);
    }

    #[test]
    fn test_ftp_provider_creation() {
        let provider = FtpProvider::new("ftp.example.com", None, Some("user"), false);
        assert_eq!(provider.name(), "ftp");
        assert_eq!(provider.connection_state(), ConnectionState::Disconnected);
    }

    #[test]
    fn test_to_remote_path() {
        let ftp_path = VfsPath::remote(VfsProtocol::Ftp, "host", "/pub/file.txt");
        let result = FtpProvider::to_remote_path(&ftp_path);
        assert!(result.is_ok());

        let local_path = VfsPath::local("/local/path");
        let result = FtpProvider::to_remote_path(&local_path);
        assert!(result.is_err());
    }
}
