//! Logging infrastructure for termide.
//!
//! Provides a simple, thread-safe logging system with file output
//! and in-memory log storage for the debug panel.
//!
//! This module implements the `log` crate's `Log` trait, allowing use of
//! standard logging macros like `log::info!()`, `log::error!()`, etc.

use chrono::Local;
use log::{Level, LevelFilter, Log, Metadata, Record};
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write as IoWrite;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

// Re-export log macros for convenient use
pub use log::{debug, error, info, trace, warn};

/// Log entry
#[derive(Debug, Clone)]
pub struct LogEntry {
    /// Timestamp in HH:MM:SS format
    pub timestamp: String,
    /// Message level
    pub level: LogLevel,
    /// Message text
    pub message: String,
}

/// Log level
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    /// Convert log level to string
    pub fn to_str(self) -> &'static str {
        match self {
            LogLevel::Trace => "TRACE",
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        }
    }
}

impl std::str::FromStr for LogLevel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "trace" => Ok(LogLevel::Trace),
            "debug" => Ok(LogLevel::Debug),
            "info" => Ok(LogLevel::Info),
            "warn" | "warning" => Ok(LogLevel::Warn),
            "error" => Ok(LogLevel::Error),
            _ => Err(format!("Unknown log level: {}", s)),
        }
    }
}

/// Convert from log crate's Level to our LogLevel
fn level_to_log_level(level: Level) -> LogLevel {
    match level {
        Level::Error => LogLevel::Error,
        Level::Warn => LogLevel::Warn,
        Level::Info => LogLevel::Info,
        Level::Debug => LogLevel::Debug,
        Level::Trace => LogLevel::Trace,
    }
}

/// Convert from our LogLevel to log crate's Level
fn log_level_to_level(level: LogLevel) -> Level {
    match level {
        LogLevel::Error => Level::Error,
        LogLevel::Warn => Level::Warn,
        LogLevel::Info => Level::Info,
        LogLevel::Debug => Level::Debug,
        LogLevel::Trace => Level::Trace,
    }
}

/// Convert from our LogLevel to log crate's LevelFilter
fn log_level_to_filter(level: LogLevel) -> LevelFilter {
    match level {
        LogLevel::Error => LevelFilter::Error,
        LogLevel::Warn => LevelFilter::Warn,
        LogLevel::Info => LevelFilter::Info,
        LogLevel::Debug => LevelFilter::Debug,
        LogLevel::Trace => LevelFilter::Trace,
    }
}

/// Global logger state
#[derive(Debug)]
struct Logger {
    /// Debug log (last N messages)
    entries: VecDeque<LogEntry>,
    /// Maximum number of entries in log
    max_entries: usize,
    /// How many entries were ever added, those dropped off the front of
    /// `entries` too: a reader keeps its place by it, which the length of a
    /// full queue, standing still, could not tell.
    added: usize,
    /// Minimum log level to record
    min_level: LogLevel,
    /// Log file path
    file_path: PathBuf,
    /// Where the log goes when no file is set in the config.
    default_path: PathBuf,
    /// The log file, kept open between lines; `None` when it could not be
    /// opened.
    file: Option<File>,
    /// How long the log file is, as far as this logger knows: counted as it
    /// writes, read again at each look at the path.
    file_len: u64,
    /// When the path was last looked at (see [`FILE_CHECK`]); `None` makes
    /// the next line look.
    checked_at: Option<Instant>,
}

impl Logger {
    /// Create new logger instance: the log goes to `file_override` when
    /// set, else to `default_path`, and that file starts empty.
    fn new(
        default_path: PathBuf,
        file_override: Option<PathBuf>,
        max_entries: usize,
        min_level: LogLevel,
    ) -> Self {
        let file_path = file_override.unwrap_or_else(|| default_path.clone());
        let mut logger = Self {
            entries: VecDeque::new(),
            max_entries,
            added: 0,
            min_level,
            file_path,
            default_path,
            file: None,
            file_len: 0,
            checked_at: None,
        };
        logger.start_file(true, "=== Termide Log Start ===");
        logger
    }

    /// Open the log file with `header` as its first new line, emptied first
    /// when `truncate`. The journal panel still shows the entries kept in
    /// memory; a file that cannot be written is said there.
    fn start_file(&mut self, truncate: bool, header: &str) {
        let opened = self
            .open_file(truncate)
            .and_then(|()| self.write_raw(header));
        if let Err(error) = opened {
            let message = format!(
                "cannot write the log file {}: {error}",
                self.file_path.display()
            );
            self.add_entry(LogLevel::Error, message);
        }
    }

    /// Open the log file at `file_path` and keep it, emptied first when
    /// `truncate`, else appended to.
    fn open_file(&mut self, truncate: bool) -> std::io::Result<()> {
        self.file = None;
        self.checked_at = Some(Instant::now());
        self.file_path.parent().map_or(Ok(()), fs::create_dir_all)?;
        // Always appending, so lines another writer adds are not written
        // over; emptied by hand, as `append` refuses `truncate`.
        let file = log_options().append(true).open(&self.file_path)?;
        if truncate {
            file.set_len(0)?;
        }
        // Termide's own log, started afresh, is the user's alone whatever
        // mode an older one had; one the user names keeps its own.
        #[cfg(unix)]
        if truncate {
            use std::os::unix::fs::PermissionsExt as _;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        self.file_len = file.metadata().map_or(0, |m| m.len());
        self.file = Some(file);
        Ok(())
    }

    /// Open the log file at `file_path` again, appending, in place of the
    /// one held; whether it opened. Its folder is not made: while the
    /// project holding it moves, the new one may not be there yet, and the
    /// file held still follows the folder it is in.
    fn reopen(&mut self) -> bool {
        self.checked_at = Some(Instant::now());
        match log_options().append(true).open(&self.file_path) {
            Ok(file) => {
                self.file_len = file.metadata().map_or(0, |m| m.len());
                self.file = Some(file);
                true
            }
            Err(_) => false,
        }
    }

    /// Write `line` to the open log file.
    fn write_raw(&mut self, line: &str) -> std::io::Result<()> {
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        writeln!(file, "{line}")?;
        self.file_len += line.len() as u64 + 1;
        Ok(())
    }

    /// Write `line` to the log file, making it again when it was deleted or
    /// moved away and setting it aside once it is full.
    fn write_line(&mut self, line: &str) {
        let due = self.checked_at.is_none_or(|at| at.elapsed() >= FILE_CHECK);
        if due {
            self.checked_at = Some(Instant::now());
            match fs::metadata(&self.file_path) {
                Ok(meta) if self.file.is_some() => self.file_len = meta.len(),
                // Gone, or never opened: made again.
                _ => {
                    self.reopen();
                }
            }
        }
        let was_open = self.file.is_some();
        if self.write_raw(line).is_err() && was_open && self.reopen() {
            let _ = self.write_raw(line);
        }
        if self.file_len > MAX_LOG_BYTES {
            // Closed first: Windows renames no open file.
            self.file = None;
            rotate(&self.file_path);
            self.reopen();
        }
    }

    /// Send the log to `file_override`, or back to the default file when
    /// `None`. The new file is appended to, not emptied: it may be a log
    /// the user keeps. Nothing happens when the file stays the same.
    fn set_file(&mut self, file_override: Option<PathBuf>) {
        let path = file_override.unwrap_or_else(|| self.default_path.clone());
        if path == self.file_path {
            return;
        }
        let previous = std::mem::replace(&mut self.file_path, path);
        self.start_file(
            false,
            &format!("=== Termide Log continued from {} ===", previous.display()),
        );
    }

    /// Add entry to log
    fn add_entry(&mut self, level: LogLevel, message: String) {
        // Filter by minimum level
        if level < self.min_level {
            return;
        }

        let timestamp = Local::now().format("%H:%M:%S").to_string();
        let entry = LogEntry {
            timestamp: timestamp.clone(),
            level,
            message: message.clone(),
        };

        // Add to queue
        self.entries.push_back(entry);
        self.added += 1;

        // Limit queue size
        while self.entries.len() > self.max_entries {
            self.entries.pop_front();
        }

        self.write_line(&format!("[{}] {}: {}", timestamp, level.to_str(), message));
    }

    /// How many entries were ever added, those no longer kept included.
    fn entry_count(&self) -> usize {
        self.added
    }

    /// The kept entries from the `start_idx`-th ever added on: all those
    /// kept when it was dropped already.
    fn get_entries_from(&self, start_idx: usize) -> Vec<LogEntry> {
        let first_kept = self.added - self.entries.len();
        self.entries
            .iter()
            .skip(start_idx.saturating_sub(first_kept))
            .cloned()
            .collect()
    }
}

/// The size past which the log file is set aside as `<name>.1`, replacing
/// the one set aside before, and a new one begun: a long session's log
/// does not fill the disk.
const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;

/// How often the log file's path is looked at, rather than on every line:
/// a file deleted or moved away is made again, and a length grown by
/// another writer is taken up.
const FILE_CHECK: Duration = Duration::from_secs(1);

/// How the log file is opened: created when missing, readable by the user
/// alone, since what it says of the projects and the agents is theirs.
fn log_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
}

/// Set the full log file `path` aside as `<path>.1`.
fn rotate(path: &Path) {
    let mut aside = path.as_os_str().to_owned();
    aside.push(".1");
    let _ = fs::rename(path, aside);
}

/// Global logger instance that persists for the application lifetime.
static LOGGER: OnceLock<Mutex<Logger>> = OnceLock::new();

/// Static logger for registration with log crate
static TERMIDE_LOGGER: TermideLogger = TermideLogger;

/// Implementation of log::Log trait for integration with standard logging
struct TermideLogger;

impl Log for TermideLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        if let Some(logger) = LOGGER.get() {
            if let Ok(l) = logger.lock() {
                return log_level_to_level(l.min_level) >= metadata.level();
            }
        }
        true
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            if let Some(logger) = LOGGER.get() {
                if let Ok(mut l) = logger.lock() {
                    let level = level_to_log_level(record.level());
                    l.add_entry(level, record.args().to_string());
                }
            }
        }
    }

    fn flush(&self) {}
}

/// Get or initialize the global logger instance
fn get_logger() -> &'static Mutex<Logger> {
    // If logger is not initialized, panic with a helpful message
    LOGGER
        .get()
        .expect("Logger not initialized. Call logger::init() first.")
}

/// Initialize the global logger
///
/// Must be called once at application startup before any logging functions.
/// Subsequent calls will be ignored.
///
/// # Arguments
///
/// * `default_path` - Path to the log file when the config sets none
/// * `file_override` - Path to the log file the config sets, if any
/// * `max_entries` - Maximum number of log entries to keep in memory
/// * `min_level` - Minimum log level to record (Debug, Info, Warn, Error)
pub fn init(
    default_path: PathBuf,
    file_override: Option<PathBuf>,
    max_entries: usize,
    min_level: LogLevel,
) {
    LOGGER.get_or_init(|| {
        Mutex::new(Logger::new(
            default_path,
            file_override,
            max_entries,
            min_level,
        ))
    });
    // Register with log crate (ignore error if already set)
    let _ = log::set_logger(&TERMIDE_LOGGER);
    log::set_max_level(log_level_to_filter(min_level));
}

/// Change the minimum level recorded, from now on.
pub fn set_min_level(min_level: LogLevel) {
    if let Some(logger) = LOGGER.get() {
        if let Ok(mut logger) = logger.lock() {
            logger.min_level = min_level;
        }
    }
    log::set_max_level(log_level_to_filter(min_level));
}

/// Write the log to `file_override` from now on, or back to the default
/// file given to [`init`] when `None`. What was written so far stays where
/// it is.
pub fn set_file_path(file_override: Option<PathBuf>) {
    if let Some(logger) = LOGGER.get() {
        if let Ok(mut logger) = logger.lock() {
            logger.set_file(file_override);
        }
    }
}

/// Follow the log file when the directory `from` holding it moves to `to`:
/// it is opened again by path when found missing, which would otherwise
/// bring the old directory back. The file held open goes along with its
/// directory meanwhile.
pub fn relocate_file(from: &std::path::Path, to: &std::path::Path) {
    if let Some(logger) = LOGGER.get() {
        if let Ok(mut logger) = logger.lock() {
            if let Ok(rel) = logger.file_path.strip_prefix(from) {
                logger.file_path = to.join(rel);
            }
            if let Ok(rel) = logger.default_path.strip_prefix(from) {
                logger.default_path = to.join(rel);
            }
        }
    }
}

/// How many entries were ever logged, those no longer kept included: it
/// keeps growing once the journal is full, so a reader sees new ones come.
///
/// Returns the count without cloning any entries.
pub fn entry_count() -> usize {
    if let Ok(logger) = get_logger().lock() {
        logger.entry_count()
    } else {
        0
    }
}

/// The kept log entries from the `start_idx`-th ever logged on, as
/// [`entry_count`] counts them.
///
/// Returns only entries from `start_idx` onwards, avoiding cloning earlier entries.
/// Used for incremental synchronization with panels.
pub fn get_entries_from(start_idx: usize) -> Vec<LogEntry> {
    if let Ok(logger) = get_logger().lock() {
        logger.get_entries_from(start_idx)
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_file_that_cannot_be_written_is_reported_in_the_journal() {
        let dir = std::env::temp_dir().join(format!("termide-logger-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        // A plain file where the log's directory should be.
        let blocker = dir.join("not-a-dir");
        fs::write(&blocker, "").unwrap();
        let logger = Logger::new(blocker.join("termide.log"), None, 10, LogLevel::Info);
        let entries = logger.get_entries_from(0);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].level, LogLevel::Error);
        assert!(entries[0].message.contains("cannot write the log file"));
    }

    #[test]
    fn a_full_journal_still_tells_the_new_entries() {
        let dir = tempfile_dir("full");
        let mut logger = Logger::new(dir.join("t.log"), None, 3, LogLevel::Info);
        let seen = logger.entry_count();
        for n in 0..5 {
            logger.add_entry(LogLevel::Info, format!("m{n}"));
        }
        // The count stood at the queue's size once it was full, and a reader
        // waiting for it to grow saw nothing more.
        assert_eq!(logger.entry_count(), seen + 5);
        let kept: Vec<_> = logger
            .get_entries_from(seen)
            .into_iter()
            .map(|e| e.message)
            .collect();
        assert_eq!(kept, ["m2", "m3", "m4"]);
        let read = logger.entry_count();
        logger.add_entry(LogLevel::Info, "m5".into());
        let new: Vec<_> = logger
            .get_entries_from(read)
            .into_iter()
            .map(|e| e.message)
            .collect();
        assert_eq!(new, ["m5"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_log_file_can_be_changed_and_set_back_to_the_default() {
        let dir = tempfile_dir("switch");
        let default = dir.join("default.log");
        let custom = dir.join("sub").join("custom.log");
        let mut logger = Logger::new(default.clone(), None, 10, LogLevel::Info);
        logger.add_entry(LogLevel::Info, "first".into());

        logger.set_file(Some(custom.clone()));
        logger.add_entry(LogLevel::Info, "second".into());
        logger.set_file(None);
        logger.add_entry(LogLevel::Info, "third".into());

        let default_text = fs::read_to_string(&default).unwrap();
        let custom_text = fs::read_to_string(&custom).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(default_text.contains("first") && default_text.contains("third"));
        assert!(!default_text.contains("second"));
        assert!(default_text.contains("continued from"));
        assert!(custom_text.contains("second") && !custom_text.contains("first"));
        assert!(custom_text.contains("continued from"));
        assert_eq!(logger.entry_count(), 3, "no file error was reported");
    }

    #[test]
    fn a_configured_log_file_is_used_from_the_start() {
        let dir = tempfile_dir("override");
        let default = dir.join("default.log");
        let custom = dir.join("custom.log");
        let mut logger = Logger::new(default.clone(), Some(custom.clone()), 10, LogLevel::Info);
        logger.add_entry(LogLevel::Info, "hello".into());
        let custom_text = fs::read_to_string(&custom).unwrap();
        let default_exists = default.exists();
        fs::remove_dir_all(&dir).unwrap();
        assert!(custom_text.contains("hello"));
        assert!(!default_exists);
    }

    #[test]
    fn a_raised_minimum_level_drops_lower_entries() {
        let dir = tempfile_dir("level");
        let mut logger = Logger::new(dir.join("l.log"), None, 10, LogLevel::Info);
        logger.add_entry(LogLevel::Info, "kept".into());
        logger.min_level = LogLevel::Warn;
        logger.add_entry(LogLevel::Info, "dropped".into());
        logger.add_entry(LogLevel::Warn, "warned".into());
        fs::remove_dir_all(&dir).unwrap();
        let messages: Vec<_> = logger
            .get_entries_from(0)
            .into_iter()
            .map(|e| e.message)
            .collect();
        assert_eq!(messages, ["kept", "warned"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_log_file_is_readable_by_the_user_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile_dir("mode");
        let path = dir.join("l.log");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let _logger = Logger::new(path.clone(), None, 10, LogLevel::Info);
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_full_log_file_is_set_aside_and_begun_afresh() {
        let dir = tempfile_dir("rotate");
        let path = dir.join("l.log");
        let mut logger = Logger::new(path.clone(), None, 10, LogLevel::Info);
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(MAX_LOG_BYTES)
            .unwrap();
        // A second on: the length grown outside is taken up.
        logger.checked_at = None;
        logger.add_entry(LogLevel::Info, "over the limit".into());
        logger.add_entry(LogLevel::Info, "afresh".into());
        let aside = fs::metadata(dir.join("l.log.1")).map(|m| m.len());
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(aside.unwrap() > MAX_LOG_BYTES);
        assert!(text.contains("afresh") && !text.contains("over the limit"));
    }

    #[test]
    fn the_log_file_is_kept_open_and_its_length_counted() {
        let dir = tempfile_dir("open");
        let path = dir.join("l.log");
        let mut logger = Logger::new(path.clone(), None, 10, LogLevel::Info);
        logger.add_entry(LogLevel::Info, "one".into());
        logger.add_entry(LogLevel::Info, "two".into());
        let len = fs::metadata(&path).unwrap().len();
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(logger.file.is_some());
        assert_eq!(logger.file_len, len);
        assert!(text.contains("one") && text.contains("two"));
    }

    #[test]
    fn a_deleted_log_file_is_made_again() {
        let dir = tempfile_dir("deleted");
        let path = dir.join("l.log");
        let mut logger = Logger::new(path.clone(), None, 10, LogLevel::Info);
        logger.add_entry(LogLevel::Info, "before".into());
        fs::remove_file(&path).unwrap();
        // A second on, the next line looks at the path.
        logger.checked_at = None;
        logger.add_entry(LogLevel::Info, "after".into());
        let text = fs::read_to_string(&path);
        fs::remove_dir_all(&dir).unwrap();
        let text = text.expect("the log file is made again");
        assert!(text.contains("after") && !text.contains("before"));
    }

    #[test]
    fn a_relocated_log_follows_its_directory() {
        let dir = tempfile_dir("relocate");
        let old = dir.join("old");
        let new = dir.join("new");
        let mut logger = Logger::new(old.join("l.log"), None, 10, LogLevel::Info);
        logger.add_entry(LogLevel::Info, "before".into());
        // What `relocate_file` does to the global logger, before the
        // directory moves; a look at the path then makes nothing.
        logger.file_path = new.join("l.log");
        logger.checked_at = None;
        logger.add_entry(LogLevel::Info, "between".into());
        assert!(!new.exists(), "the new directory is left to the move");
        fs::rename(&old, &new).unwrap();
        logger.checked_at = None;
        logger.add_entry(LogLevel::Info, "after".into());
        let text = fs::read_to_string(new.join("l.log")).unwrap();
        let old_back = old.exists();
        fs::remove_dir_all(&dir).unwrap();
        assert!(text.contains("before") && text.contains("between") && text.contains("after"));
        assert!(!old_back);
    }

    /// A fresh directory for one test.
    fn tempfile_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("termide-logger-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
