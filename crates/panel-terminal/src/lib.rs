pub mod agent_shell;
mod clipboard;
mod closing;
mod commands;
mod input_encoding;
mod link_detection;
#[cfg(target_os = "macos")]
mod macos_proc;
mod mouse;
mod pty_input;
mod render;
mod search;
mod selection;
mod shell_integration;
pub mod shell_utils;
mod tap;
mod terminal;
mod terminal_info;
#[cfg(windows)]
mod windows_proc;

pub use shell_integration::set_shell_integration;
pub use tap::{OutputTap, TapChunk};
pub use terminal::set_scrollback_lines;
pub use terminal_info::TerminalInfo;

pub use closing::wait_for_closing_terminals;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyModifiers};
use input_encoding::{
    arrow_modifier_param, function_key_bytes, legacy_key_bytes, modern_key_bytes, pty_key,
};
use link_detection::HighlightSegment;
#[cfg(unix)]
use nix::sys::signal::{self, Signal};
#[cfg(unix)]
use nix::unistd::Pid;
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use ratatui::{buffer::Buffer, layout::Rect, prelude::Widget, style::Style, text::Line};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use terminal::{KeyboardProtocolMode, MouseTrackingMode, TerminalScreen};

use termide_config::{Config, TerminalKeybindings};
use termide_core::{
    get_terminal_caps, CommandResult, HotkeyTable, Panel, PanelCommand, PanelEvent, PanelState,
    RenderContext, SegmentKind, StatusSegment, WidthPreference,
};
use termide_modal::FindBar;
use termide_theme::Theme;
use termide_ui::{ColorPreview, ScrollBar, ScrollMetrics};

/// State for terminal text search across scrollback and visible buffer.
struct TerminalSearchState {
    /// Matches: (absolute_row, column_start, match_length)
    matches: Vec<(usize, usize, usize)>,
    current_match: Option<usize>,
}

type SharedChild = Arc<Mutex<Box<dyn Child + Send + Sync>>>;

/// Full-featured terminal with PTY
pub struct Terminal {
    /// Scrollbar drawn by the last render, for mouse thumb dragging.
    scrollbars: termide_core::ScrollBars,
    /// PTY master (wrapped in Arc<Mutex<>> for shared access)
    pty: Arc<Mutex<Box<dyn MasterPty + Send>>>,
    /// Queue of bytes for the program; a writer thread drains it.
    input: pty_input::PtyInput,
    /// Shell process; the reader thread reaps it when it exits.
    child: SharedChild,
    /// Shell process PID
    shell_pid: Option<u32>,
    /// Virtual terminal screen (RwLock allows concurrent reads during render)
    screen: Arc<RwLock<TerminalScreen>>,
    /// Terminal size
    size: PtySize,
    /// Process activity flag
    is_alive: Arc<Mutex<bool>>,
    /// Where the panel title text comes from.
    title: TitleSource,
    /// Initial working directory (set when terminal was created)
    initial_cwd: std::path::PathBuf,
    /// Cached theme for rendering
    cached_theme: Theme,
    /// Cached keybindings for keyboard handling
    keybindings: TerminalKeybindings,
    /// Flag set by PTY thread when new data arrives (triggers redraw)
    has_new_data: Arc<AtomicBool>,
    /// Cached rendered lines to avoid re-rendering when nothing changed
    /// Wrapped in Arc for O(1) clone on cache hit
    cached_lines: Option<Arc<Vec<Line<'static>>>>,
    /// Cached cursor position
    cached_cursor: (usize, usize),
    /// Cached cursor visibility state
    cached_cursor_shown: bool,
    /// Last focus state (for cache invalidation)
    cached_focus: bool,
    /// Cached active buffer state (main vs alt screen) for cache invalidation
    cached_use_alt_screen: bool,
    /// Currently hovered link (type, segments for multi-line highlighting)
    hovered_link: Option<(termide_core::LinkTarget, Vec<HighlightSegment>)>,
    /// Whether Ctrl key is pressed (tracked for link highlighting)
    ctrl_pressed: bool,
    /// Search state for text search (matches across scrollback + visible grid)
    search_state: Option<TerminalSearchState>,
    /// Inline find bar docked at the top of the panel (Ctrl+F), mirroring the
    /// editor / file-manager UX. `None` when closed.
    find_bar: Option<FindBar>,
    /// When the bar is open, whether focus is on the terminal grid ("buffer"
    /// zone) rather than the bar. Toggled with Tab, like the editor.
    find_bar_focus_buffer: bool,
    /// Selection drag is active (left button held during selection).
    selection_drag_active: bool,
    /// Multi-click tracking (double = word, triple = line) keyed by the
    /// absolute (row, column) clicked.
    click_tracker: termide_ui::ClickTracker<(usize, usize)>,
    /// Last mouse position in screen coordinates for auto-scroll.
    last_mouse_position: Option<(u16, u16)>,
    /// Panel bounds for auto-scroll calculations.
    panel_bounds: Option<Rect>,
    /// Active color preview popup (shown while Ctrl+click is held on a hex color)
    color_preview: Option<ColorPreview>,
    /// Hotkey table for configurable keyboard shortcuts
    hotkeys: HotkeyTable,
    /// The config the hotkeys were last built from.
    last_config: termide_core::SeenArc<Config>,
    /// Cached foreground command name (avoids /proc reads on every render frame).
    /// Mutex for interior mutability from `&self` in `title()`.
    cached_fg_command: std::sync::Mutex<(String, std::time::Instant)>,
    /// Cached shell working directory, for the same reason as
    /// `cached_fg_command`: `title()` runs per frame and takes `&self`.
    cached_cwd: std::sync::Mutex<Option<(std::path::PathBuf, std::time::Instant)>>,
    /// The title as `has_pending_output` last saw it. The title follows the
    /// foreground program and the shell's directory, which change with no
    /// output of their own after the frame their output drew (`less` quits,
    /// its last screen is drawn while the cached name still says `less`).
    seen_title: std::sync::Mutex<String>,
    /// Last working directory reported to the app, so a `cd` inside the shell
    /// is announced once instead of on every tick.
    last_reported_cwd: Option<std::path::PathBuf>,
    /// Start of the synchronized update whose timeout has already asked for
    /// a redraw, so a stalled update is redrawn once, not on every tick.
    sync_timeout_redrawn: Option<std::time::Instant>,
    /// Syntax the shell expects when the app types a command into it.
    shell_kind: shell_utils::ShellKind,
    /// Name of the shell (`dash`, `nu`, `pwsh`…), for messages about it.
    shell_name: String,
    /// An agent's shell session shown in a panel: closing the panel hands
    /// it back to the agent rather than ending it, so nothing asks first,
    /// and a reopened project has no panel for it.
    agent_shell: bool,
    /// Events raised outside the event-returning handlers (a refused
    /// [`Terminal::send_command`]), handed over on the next tick.
    pending_events: Vec<PanelEvent>,
}

/// Where a terminal panel's title text comes from.
#[derive(Debug, Clone)]
enum TitleSource {
    /// A shell: `user@host/<current directory>`, where the directory tracks
    /// the shell's own `cd`.
    Shell { user_host: String },
    /// A fixed command (ssh, a tool run in a panel): the command line itself,
    /// which has no directory to track.
    Command(String),
}

/// Build HotkeyTable for the terminal panel from config.
/// The device of the PTY's other end, such as `/dev/ttys004`, for a program
/// that opens it by name.
#[cfg(unix)]
fn device_name(master: &(dyn MasterPty + Send)) -> Option<std::path::PathBuf> {
    // `ptsname` returns a static buffer; one caller at a time.
    static LOCK: Mutex<()> = Mutex::new(());
    let fd = master.as_raw_fd()?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: `fd` is the open master of a PTY this process owns, and the
    // buffer `ptsname` returns is copied out before the lock is released.
    let name = unsafe { libc::ptsname(fd) };
    if name.is_null() {
        return None;
    }
    // SAFETY: a non-null result of `ptsname` is a NUL-terminated string.
    let name = unsafe { std::ffi::CStr::from_ptr(name) };
    Some(std::path::PathBuf::from(
        name.to_string_lossy().into_owned(),
    ))
}

#[cfg(not(unix))]
fn device_name(_master: &(dyn MasterPty + Send)) -> Option<std::path::PathBuf> {
    None
}

/// The working directory of the shell `pid`, as the system tells it (on
/// Windows, the shell's own `reported` one first); `None` when it cannot be
/// told.
#[cfg_attr(
    not(any(target_os = "linux", target_os = "macos", windows)),
    expect(unused_variables, reason = "no cwd query on this platform")
)]
pub(crate) fn live_shell_cwd(
    pid: Option<u32>,
    reported: impl FnOnce() -> Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        // The shell's own cwd, not the foreground child's: that is what the
        // shell prompt shows and what a `cd` changes. A report the shell
        // prints is not asked for: the kernel's answer stays authoritative,
        // and a remote shell behind ssh cannot override it.
        let _ = reported;
        let pid = pid?;
        #[cfg(target_os = "linux")]
        return std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
        // macOS has no /proc; the same vnode comes from libproc.
        #[cfg(target_os = "macos")]
        return macos_proc::shell_cwd(pid);
    }

    #[cfg(windows)]
    {
        // The shell's own report first: PowerShell's `Set-Location` leaves
        // the process directory untouched, so only the report follows it.
        if let Some(path) = reported().filter(|path| path.is_absolute()) {
            return Some(path);
        }
        // cmd and Git Bash keep the process directory current.
        return pid.and_then(windows_proc::shell_cwd);
    }

    #[cfg_attr(
        any(target_os = "linux", target_os = "macos", windows),
        expect(
            unreachable_code,
            reason = "the fallback for platforms without a cwd query"
        )
    )]
    None
}

/// Wait briefly for a child whose terminal just closed to exit, and collect
/// its status. One that keeps running without its terminal is left to
/// [`Terminal::kill_processes`].
fn reap_exited(child: &Mutex<Box<dyn Child + Send + Sync>>) {
    for _ in 0..50 {
        match child.lock().map(|mut c| c.try_wait()) {
            Ok(Ok(None)) => thread::sleep(std::time::Duration::from_millis(20)),
            _ => return,
        }
    }
}

/// The `[≡]` menu action handing the terminal's text to an agent, named
/// after the keybinding that does the same.
pub const SEND_TO_AGENT_ACTION: &str = "send_to_agent";

/// The `[≡]` menu action copying the last command's output, named after
/// the keybinding that does the same.
pub const COPY_COMMAND_OUTPUT_ACTION: &str = "copy_command_output";

/// How many of its last lines a terminal without a selection, nor a
/// command its shell marked, hands an agent.
pub const AGENT_TAIL_LINES: usize = 200;

fn build_terminal_hotkey_table(config: &Config) -> HotkeyTable {
    let mut t = HotkeyTable::new();
    let kb = &config.terminal.keybindings;

    t.insert("search", &kb.search);
    t.insert("switch_directory", &kb.switch_directory);
    t.insert("send_to_agent", &kb.send_to_agent);
    t.insert("prev_prompt", &kb.prev_prompt);
    t.insert("next_prompt", &kb.next_prompt);
    t.insert("copy_command_output", &kb.copy_command_output);
    t.insert("scroll_up", &kb.scroll_up);
    t.insert("scroll_down", &kb.scroll_down);
    t.insert("scroll_top", &kb.scroll_top);
    t.insert("scroll_bottom", &kb.scroll_bottom);
    t
}

/// `user@host` of this machine for the status bar, worked out once: the
/// status bar asks every frame, and on macOS the host name is a system call.
fn local_user_host() -> &'static str {
    static USER_HOST: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    USER_HOST.get_or_init(|| {
        let username = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "user".to_string());
        let hostname = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("HOST"))
            .or_else(|_| std::env::var("COMPUTERNAME"))
            .unwrap_or_else(|_| {
                #[cfg(unix)]
                {
                    let mut buf = [0u8; 256];
                    // SAFETY: gethostname is a POSIX function that writes a null-terminated
                    // hostname into the provided buffer. We provide a stack-allocated buffer
                    // of 256 bytes (sufficient for hostnames per POSIX HOST_NAME_MAX).
                    // On success (return 0), the buffer contains a valid C string.
                    // We use CStr::from_ptr which requires a null-terminated string - guaranteed
                    // by gethostname on success. The buffer outlives the CStr usage.
                    unsafe {
                        if libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) == 0
                        {
                            let cstr =
                                std::ffi::CStr::from_ptr(buf.as_ptr() as *const libc::c_char);
                            return cstr.to_string_lossy().into_owned();
                        }
                    }
                }
                "localhost".to_string()
            });
        format!("{username}@{hostname}")
    })
}

impl Terminal {
    /// Set common environment variables for a terminal command.
    fn set_env(cmd: &mut CommandBuilder, working_dir: &std::path::Path) {
        let term_value = get_terminal_caps()
            .map(|caps| caps.term_for_child())
            .unwrap_or("xterm-256color");
        cmd.env("TERM", term_value);
        cmd.env(
            "HOME",
            std::env::var("HOME").unwrap_or_else(|_| "/".to_string()),
        );
        cmd.env(
            "USER",
            std::env::var("USER").unwrap_or_else(|_| "user".to_string()),
        );
        cmd.env(
            "LANG",
            std::env::var("LANG").unwrap_or_else(|_| "en_US.UTF-8".to_string()),
        );
        if let Ok(lc_all) = std::env::var("LC_ALL") {
            cmd.env("LC_ALL", lc_all);
        }
        cmd.env("PWD", working_dir.display().to_string());
        cmd.env(
            "PATH",
            std::env::var("PATH")
                .unwrap_or_else(|_| "/run/current-system/sw/bin:/usr/bin:/bin".to_string()),
        );
    }

    /// Spawn a PTY reader thread that feeds output into the terminal screen.
    fn spawn_reader(
        mut reader: Box<dyn std::io::Read + Send>,
        replies: pty_input::ReplySink,
        child: SharedChild,
        screen: &Arc<RwLock<TerminalScreen>>,
        is_alive: &Arc<Mutex<bool>>,
        has_new_data: &Arc<AtomicBool>,
        tap: Option<Arc<tap::OutputTap>>,
    ) {
        let screen_clone = Arc::clone(screen);
        let is_alive_clone = Arc::clone(is_alive);
        let has_new_data_clone = Arc::clone(has_new_data);
        thread::spawn(move || {
            let mut parser = terminal::VtParser::new();
            let mut buf = [0u8; 16384];
            let mut performer = terminal::VtPerformer::new(replies, Arc::clone(&screen_clone));

            loop {
                match reader.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        for byte in &buf[..n] {
                            parser.advance(&mut performer, *byte);
                        }
                        performer.flush();
                        // After the screen took them: whoever the tap wakes
                        // finds the screen showing what it read.
                        if let Some(tap) = &tap {
                            tap.push(&buf[..n]);
                        }
                        has_new_data_clone.store(true, Ordering::Release);
                    }
                    Ok(_) => break,
                    Err(_) => break,
                }
            }

            if let Ok(mut alive) = is_alive_clone.lock() {
                *alive = false;
            }
            if let Some(tap) = &tap {
                tap.close();
            }
            // The program closed the terminal, as it does when it exits:
            // collect its status so it does not linger as a zombie for as
            // long as the panel stays open.
            reap_exited(&child);
        });
    }

    /// Finalize terminal construction from spawned PTY components.
    #[expect(
        clippy::too_many_arguments,
        reason = "a constructor taking the panel's fields one by one; a struct of them would duplicate the panel's own fields"
    )]
    fn build(
        pty: Arc<Mutex<Box<dyn MasterPty + Send>>>,
        input: pty_input::PtyInput,
        child: SharedChild,
        shell_pid: Option<u32>,
        screen: Arc<RwLock<TerminalScreen>>,
        size: PtySize,
        is_alive: Arc<Mutex<bool>>,
        has_new_data: Arc<AtomicBool>,
    ) -> Self {
        Self {
            scrollbars: termide_core::ScrollBars::default(),
            pty,
            input,
            child,
            shell_pid,
            screen,
            size,
            is_alive,
            title: TitleSource::Command(String::new()),
            initial_cwd: std::path::PathBuf::new(),
            cached_theme: Theme::default(),
            keybindings: TerminalKeybindings::default(),
            has_new_data,
            cached_lines: None,
            cached_cursor: (0, 0),
            cached_cursor_shown: false,
            cached_focus: false,
            cached_use_alt_screen: false,
            hovered_link: None,
            ctrl_pressed: false,
            search_state: None,
            find_bar: None,
            find_bar_focus_buffer: false,
            selection_drag_active: false,
            click_tracker: termide_ui::ClickTracker::new(),
            last_mouse_position: None,
            panel_bounds: None,
            color_preview: None,
            hotkeys: HotkeyTable::default(),
            last_config: termide_core::SeenArc::default(),
            cached_fg_command: std::sync::Mutex::new((
                "shell".to_string(),
                std::time::Instant::now(),
            )),
            cached_cwd: std::sync::Mutex::new(None),
            seen_title: std::sync::Mutex::new(String::new()),
            last_reported_cwd: None,
            sync_timeout_redrawn: None,
            shell_kind: shell_utils::ShellKind::default(),
            shell_name: "sh".to_string(),
            agent_shell: false,
            pending_events: Vec::new(),
        }
    }

    /// Create new terminal with specified working directory (auto-detects shell)
    pub fn new_with_cwd(rows: u16, cols: u16, cwd: Option<std::path::PathBuf>) -> Result<Self> {
        Self::new_with_cwd_env(rows, cols, cwd, &[])
    }

    /// Like [`Terminal::new_with_cwd`], with `env` added to the shell's
    /// environment (a custom command's parameters, for one).
    pub fn new_with_cwd_env(
        rows: u16,
        cols: u16,
        cwd: Option<std::path::PathBuf>,
        env: &[(String, String)],
    ) -> Result<Self> {
        let shell = shell_utils::detect_shell();
        Self::spawn_shell(rows, cols, &shell, cwd, env)
    }

    /// Create new terminal with a specific shell and optional working directory.
    pub fn new_with_shell(
        rows: u16,
        cols: u16,
        shell_path: &str,
        cwd: Option<std::path::PathBuf>,
    ) -> Result<Self> {
        Self::spawn_shell(rows, cols, shell_path, cwd, &[])
    }

    fn spawn_shell(
        rows: u16,
        cols: u16,
        shell_path: &str,
        cwd: Option<std::path::PathBuf>,
        env: &[(String, String)],
    ) -> Result<Self> {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system.openpty(size)?;

        let shell_args = shell_utils::get_shell_args(shell_path);

        // WSL entries use "wsl -d distro" format
        let mut cmd = if shell_path.starts_with("wsl ") {
            let parts: Vec<&str> = shell_path.split_whitespace().collect();
            if parts.is_empty() {
                anyhow::bail!("empty shell path");
            }
            let mut cmd = CommandBuilder::new(parts[0]);
            for arg in &parts[1..] {
                cmd.arg(arg);
            }
            cmd
        } else {
            let mut cmd = CommandBuilder::new(shell_path);
            for arg in shell_args {
                cmd.arg(arg);
            }
            cmd
        };

        let working_dir =
            cwd.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| "/".into()));
        cmd.cwd(&working_dir);
        Self::set_env(&mut cmd, &working_dir);
        cmd.env("SHELL", shell_path);
        for (key, value) in env {
            cmd.env(key, value);
        }
        if !shell_path.starts_with("wsl ") {
            shell_integration::integrate(&mut cmd, shell_path, env);
        }

        let child: SharedChild = Arc::new(Mutex::new(pair.slave.spawn_command(cmd)?));
        let shell_pid = child.lock().ok().and_then(|c| c.process_id());
        let screen = Arc::new(RwLock::new(TerminalScreen::new(
            rows as usize,
            cols as usize,
        )));
        let reader = pair.master.try_clone_reader()?;
        let input = pty_input::PtyInput::spawn(pair.master.take_writer()?);
        let pty = Arc::new(Mutex::new(pair.master));
        let is_alive = Arc::new(Mutex::new(true));
        let has_new_data = Arc::new(AtomicBool::new(false));

        Self::spawn_reader(
            reader,
            input.replies(),
            Arc::clone(&child),
            &screen,
            &is_alive,
            &has_new_data,
            None,
        );

        let username = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "user".to_string());
        let hostname = std::env::var("HOSTNAME")
            .or_else(|_| std::env::var("HOST"))
            .unwrap_or_else(|_| "localhost".to_string());
        let user_host = format!("{}@{}", username, hostname);

        let mut term = Self::build(
            pty,
            input,
            child,
            shell_pid,
            screen,
            size,
            is_alive,
            has_new_data,
        );
        term.title = TitleSource::Shell { user_host };
        term.initial_cwd = working_dir;
        term.shell_kind = shell_utils::ShellKind::from_shell_path(shell_path);
        term.shell_name = shell_utils::shell_name(shell_path);
        Ok(term)
    }

    /// Create new terminal that runs `argv` (e.g. `ssh -- user@host`), the
    /// program first; no shell reads it.
    pub fn new_with_command(rows: u16, cols: u16, argv: &[String]) -> Result<Self> {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system.openpty(size)?;

        let (program, args) = argv
            .split_first()
            .ok_or_else(|| anyhow::anyhow!("Empty command"))?;
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);

        let working_dir = std::env::current_dir().unwrap_or_else(|_| "/".into());
        cmd.cwd(&working_dir);
        Self::set_env(&mut cmd, &working_dir);

        let child: SharedChild = Arc::new(Mutex::new(pair.slave.spawn_command(cmd)?));
        let shell_pid = child.lock().ok().and_then(|c| c.process_id());
        let screen = Arc::new(RwLock::new(TerminalScreen::new(
            rows as usize,
            cols as usize,
        )));
        let reader = pair.master.try_clone_reader()?;
        let input = pty_input::PtyInput::spawn(pair.master.take_writer()?);
        let pty = Arc::new(Mutex::new(pair.master));
        let is_alive = Arc::new(Mutex::new(true));
        let has_new_data = Arc::new(AtomicBool::new(false));

        Self::spawn_reader(
            reader,
            input.replies(),
            Arc::clone(&child),
            &screen,
            &is_alive,
            &has_new_data,
            None,
        );

        let mut term = Self::build(
            pty,
            input,
            child,
            shell_pid,
            screen,
            size,
            is_alive,
            has_new_data,
        );
        term.title = TitleSource::Command(
            argv.iter()
                .filter(|a| *a != "--")
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
        );
        term.initial_cwd = working_dir;
        Ok(term)
    }

    /// A terminal running `argv` — a program a debug adapter asked to have
    /// run in a terminal — in `cwd` with `env` added, titled with the
    /// program. Its pid is [`Terminal::child_pid`].
    pub fn new_with_program(
        rows: u16,
        cols: u16,
        argv: &[String],
        cwd: Option<std::path::PathBuf>,
        env: &[(String, String)],
    ) -> Result<Self> {
        let (program, args) = argv
            .split_first()
            .ok_or_else(|| anyhow::anyhow!("Empty command"))?;
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        let title = std::path::Path::new(program)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| program.clone());
        Self::spawn_command(rows, cols, cmd, cwd, env, title, None).map(|(term, _)| term)
    }

    /// A terminal for a program another process starts: what it holds runs
    /// nothing that reads the terminal, so all input goes to the program
    /// that opens the returned device. The holder ignores `Ctrl+C`, `Ctrl+\`
    /// and `Ctrl+Z`, which would otherwise end it.
    #[cfg(unix)]
    pub fn new_for_device(rows: u16, cols: u16, title: &str) -> Result<(Self, std::path::PathBuf)> {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.args(["-c", "trap '' INT QUIT TSTP; exec sleep 2147483647"]);
        let (term, device) =
            Self::spawn_command(rows, cols, cmd, None, &[], title.to_string(), None)?;
        let device = device.ok_or_else(|| anyhow::anyhow!("the terminal has no device name"))?;
        Ok((term, device))
    }

    /// The pid of the process the terminal runs.
    pub fn child_pid(&self) -> Option<u32> {
        self.shell_pid
    }

    /// Whether this is an agent's shell session (see
    /// [`Terminal::new_agent_shell`]).
    pub fn is_agent_shell(&self) -> bool {
        self.agent_shell
    }

    /// Spawn `cmd` on a new PTY; the device name of its terminal comes back
    /// with it where the platform has one.
    fn spawn_command(
        rows: u16,
        cols: u16,
        mut cmd: CommandBuilder,
        cwd: Option<std::path::PathBuf>,
        env: &[(String, String)],
        title: String,
        tap: Option<Arc<tap::OutputTap>>,
    ) -> Result<(Self, Option<std::path::PathBuf>)> {
        let pty_system = native_pty_system();
        let size = PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = pty_system.openpty(size)?;
        let working_dir =
            cwd.unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| "/".into()));
        cmd.cwd(&working_dir);
        Self::set_env(&mut cmd, &working_dir);
        for (key, value) in env {
            cmd.env(key, value);
        }
        let device = device_name(pair.master.as_ref());
        let child: SharedChild = Arc::new(Mutex::new(pair.slave.spawn_command(cmd)?));
        let pid = child.lock().ok().and_then(|c| c.process_id());
        let screen = Arc::new(RwLock::new(TerminalScreen::new(
            rows as usize,
            cols as usize,
        )));
        let reader = pair.master.try_clone_reader()?;
        let input = pty_input::PtyInput::spawn(pair.master.take_writer()?);
        let pty = Arc::new(Mutex::new(pair.master));
        let is_alive = Arc::new(Mutex::new(true));
        let has_new_data = Arc::new(AtomicBool::new(false));
        Self::spawn_reader(
            reader,
            input.replies(),
            Arc::clone(&child),
            &screen,
            &is_alive,
            &has_new_data,
            tap,
        );
        let mut term = Self::build(pty, input, child, pid, screen, size, is_alive, has_new_data);
        term.title = TitleSource::Command(title);
        term.initial_cwd = working_dir;
        Ok((term, device))
    }

    /// Resize terminal
    pub fn resize(&mut self, rows: u16, cols: u16) -> Result<()> {
        // The screen never goes below 1×1; tell the program the same size.
        let rows = rows.max(1);
        let cols = cols.max(1);
        self.size = PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        };

        if let Ok(pty) = self.pty.lock() {
            pty.resize(self.size)?;
        }

        if let Ok(mut screen) = self.screen.write() {
            screen.resize(rows as usize, cols as usize);
        }

        // Invalidate render cache on resize
        self.cached_lines = None;

        Ok(())
    }

    /// Check if PTY process is alive
    pub fn is_alive(&self) -> bool {
        self.is_alive.lock().map(|alive| *alive).unwrap_or(false)
    }

    /// Get terminal info for status bar: `user@host` and the directory the
    /// shell is in (not termide's own), both cheap enough for every frame.
    pub fn get_terminal_info(&self) -> TerminalInfo {
        TerminalInfo {
            user_host: local_user_host().to_string(),
            cwd: self.shell_cwd().display().to_string(),
        }
    }

    /// Whether a full-screen program (vim, less, fzf…) has the alternate
    /// screen up, and so its own use for keys the shell would leave alone.
    pub fn runs_full_screen_program(&self) -> bool {
        self.read_screen().use_alt_screen
    }

    /// Acquire a read lock on the terminal screen, recovering from poisoning.
    fn read_screen(&self) -> std::sync::RwLockReadGuard<'_, TerminalScreen> {
        self.screen.read().unwrap_or_else(|e| {
            log::warn!("Terminal screen RwLock poisoned (read), recovering");
            e.into_inner()
        })
    }

    /// Acquire a write lock on the terminal screen, recovering from poisoning.
    fn write_screen(&self) -> std::sync::RwLockWriteGuard<'_, TerminalScreen> {
        self.screen.write().unwrap_or_else(|e| {
            log::warn!("Terminal screen RwLock poisoned (write), recovering");
            e.into_inner()
        })
    }

    /// Queue input for the program; never waits for it to be read.
    fn send_input(&mut self, data: &[u8]) -> Result<()> {
        self.input.send(data.to_vec())?;
        Ok(())
    }

    /// The syntax family of the shell this terminal runs.
    pub fn shell_kind(&self) -> shell_utils::ShellKind {
        self.shell_kind
    }

    /// Change the shell's directory to `path`, quoted for this shell.
    pub fn send_cd(&mut self, path: &std::path::Path) -> Result<()> {
        self.send_command(&self.shell_kind.cd_command(path))
    }

    /// A line run in this terminal's shell that starts the program at `path`.
    pub fn run_file_command(&self, path: &std::path::Path) -> String {
        self.shell_kind.run_command(path)
    }

    /// Type `command` into the shell and press Enter.
    ///
    /// A line holding a control character is refused: typed, the line
    /// editor would take it for a key (Ctrl+U erasing the line, CR running
    /// what follows), so a file name could run a command of its own.
    /// Quoting escapes such characters for the shells that can
    /// ([`shell_utils::ShellKind::quote`]); for the others this refusal is
    /// what keeps the name from being typed, and the user is told so
    /// through a [`PanelEvent::ShowError`] on the next tick.
    pub fn send_command(&mut self, command: &str) -> Result<()> {
        if command.contains(|c: char| c.is_ascii_control()) {
            log::warn!("Not typing a command with control characters: {command:?}");
            let message = termide_i18n::t().terminal_control_chars_refused_fmt(&self.shell_name);
            self.pending_events.push(PanelEvent::ShowError(message));
            anyhow::bail!("the command holds control characters and is not typed into the shell");
        }
        let mut line = Vec::with_capacity(command.len() + 1);
        line.extend_from_slice(command.as_bytes());
        line.push(b'\r');
        self.input.send(line)?;
        Ok(())
    }

    fn send_focus_event(&mut self, focused: bool) -> Result<()> {
        let focus_reporting = self.read_screen().focus_reporting;
        if !focus_reporting {
            return Ok(());
        }
        if focused {
            self.send_input(b"\x1b[I")
        } else {
            self.send_input(b"\x1b[O")
        }
    }

    /// What the terminal hands an agent: its selection, else the last
    /// command its shell marked, else its last [`AGENT_TAIL_LINES`] lines;
    /// `None` while it shows nothing.
    pub fn agent_snippet(&self) -> Option<termide_core::AgentSnippet> {
        use termide_core::TerminalPart;
        let selected = clipboard::get_selected_text(&self.screen);
        let command = || {
            let screen = self.read_screen();
            commands::last_command(&screen, commands::AGENT_COMMAND_LINES)
        };
        let (text, part) = if !selected.trim().is_empty() {
            (selected, TerminalPart::Selection)
        } else if let Some(command) = command() {
            let part = TerminalPart::Command {
                running: command.running,
                exit: command.exit,
                omitted: command.omitted,
            };
            (command.text, part)
        } else {
            (
                clipboard::tail_text(&self.screen, AGENT_TAIL_LINES).0,
                TerminalPart::Tail,
            )
        };
        if text.trim().is_empty() {
            return None;
        }
        Some(termide_core::AgentSnippet {
            source: termide_core::SnippetSource::Terminal {
                title: self.title(),
                name: self.get_foreground_command(),
                part,
            },
            text,
        })
    }

    /// Copy the output of the last command the shell marked, or say there
    /// is none.
    fn copy_command_output(&self) -> Vec<PanelEvent> {
        let t = termide_i18n::t();
        let Some(lines) = commands::last_output(&self.read_screen()) else {
            return vec![PanelEvent::ShowMessage(
                t.terminal_no_command_output().to_string(),
            )];
        };
        match termide_ui::clipboard::copy(&lines.join("\n")) {
            Ok(()) => vec![PanelEvent::SetStatusMessage {
                message: t.terminal_command_output_copied(lines.len()),
                is_error: false,
            }],
            Err(e) => vec![PanelEvent::SetStatusMessage {
                message: termide_i18n::t().editor_clipboard_error_fmt(&e.to_string()),
                is_error: true,
            }],
        }
    }

    /// Hand [`Terminal::agent_snippet`] to the agent last used, or say the
    /// terminal shows nothing.
    fn send_to_agent(&self) -> Vec<PanelEvent> {
        match self.agent_snippet() {
            Some(snippet) => vec![PanelEvent::SendToAgent(snippet)],
            None => vec![PanelEvent::ShowMessage(
                termide_i18n::t().agent_snippet_empty_terminal().to_string(),
            )],
        }
    }

    /// Copy selected text to clipboard
    fn copy_selection_to_clipboard(&self) -> Result<()> {
        clipboard::copy_selection_to_clipboard(&self.screen)
    }

    /// Paste text from clipboard to PTY.
    pub fn paste_from_clipboard(&mut self) -> Result<()> {
        let Some(text) = clipboard::get_clipboard_text() else {
            return Ok(());
        };

        if text.is_empty() {
            return Ok(());
        }

        self.paste_text(&text)
    }

    /// Paste text directly to PTY (from bracketed paste event or clipboard).
    ///
    /// The outer terminal stripped its own bracketed-paste markers; they are
    /// added back when the program in the PTY enabled the mode (`CSI ? 2004
    /// h`), which tells it the newlines are pasted, not typed. See
    /// [`clipboard::paste_bytes`] for what the text loses on the way.
    pub fn paste_text(&mut self, text: &str) -> Result<()> {
        let bracketed = self.read_screen().bracketed_paste_mode;
        self.input.send(clipboard::paste_bytes(text, bracketed))?;
        Ok(())
    }

    /// Start of the synchronized update in progress, once it has run past
    /// `SYNC_OUTPUT_TIMEOUT` and no longer holds back rendering.
    fn sync_output_expired(&self) -> Option<std::time::Instant> {
        let screen = self.read_screen();
        let since = screen.sync_output_since?;
        (screen.sync_output && !screen.sync_output_held()).then_some(since)
    }

    /// Whether the panel needs drawing: the PTY wrote, or the title reads
    /// differently than when last asked.
    pub fn has_pending_output(&self) -> bool {
        let output = self.has_new_data.swap(false, Ordering::AcqRel);
        self.title_changed() || output
    }

    /// Whether the title changed since the last call. Cheap per tick: the
    /// foreground name and the directory under it are cached.
    fn title_changed(&self) -> bool {
        let title = Panel::title(self);
        let mut seen = self.seen_title.lock().unwrap_or_else(|e| e.into_inner());
        if *seen == title {
            return false;
        }
        *seen = title;
        true
    }

    /// Get the name of the currently running foreground command (cached, 500ms TTL).
    fn get_foreground_command(&self) -> String {
        const FG_COMMAND_TTL: std::time::Duration = std::time::Duration::from_millis(500);

        // Recover from a poisoned lock instead of cascading the panic to every
        // subsequent render (this runs on the render/tick path).
        let mut cache = self
            .cached_fg_command
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if cache.1.elapsed() < FG_COMMAND_TTL {
            return cache.0.clone();
        }

        let result = self.read_foreground_command_raw();
        *cache = (result.clone(), std::time::Instant::now());
        result
    }

    /// Name of the directory the shell is currently in, for the panel title.
    ///
    /// Read from the live shell process, so a `cd` inside the shell shows up
    /// in the title — the panel's starting directory only serves as a
    /// fallback. Cached on the same TTL as the foreground command because
    /// both run on the render path.
    fn cwd_label(&self) -> String {
        let cwd = self.shell_cwd();
        cwd.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            // The filesystem root has no last component.
            .unwrap_or_else(|| cwd.to_string_lossy().into_owned())
    }

    /// The shell's current working directory.
    ///
    /// Read from the live process so it follows a `cd`, cached on a short TTL
    /// because both the title (every frame) and the app's panel-path collection
    /// (every tick) ask for it.
    fn shell_cwd(&self) -> std::path::PathBuf {
        const CWD_TTL: std::time::Duration = std::time::Duration::from_millis(500);

        // Recover from a poisoned lock instead of cascading the panic to every
        // subsequent render.
        let mut cache = self.cached_cwd.lock().unwrap_or_else(|e| e.into_inner());
        let fresh = cache.as_ref().is_some_and(|(_, at)| at.elapsed() < CWD_TTL);
        if !fresh {
            *cache = Some((self.read_shell_cwd_raw(), std::time::Instant::now()));
        }
        cache
            .as_ref()
            .map(|(path, _)| path.clone())
            .unwrap_or_else(|| self.initial_cwd.clone())
    }

    /// Read the shell's working directory from the live process (on Windows,
    /// the shell's own report first), falling back to the directory the panel
    /// was created in.
    fn read_shell_cwd_raw(&self) -> std::path::PathBuf {
        live_shell_cwd(self.shell_pid, || self.read_screen().reported_cwd.clone())
            .unwrap_or_else(|| self.initial_cwd.clone())
    }

    /// Read foreground command from /proc (Linux), libproc (macOS) or a
    /// process snapshot (Windows).
    fn read_foreground_command_raw(&self) -> String {
        if let Some(pid) = self.shell_pid {
            #[cfg(target_os = "macos")]
            if let Some(name) = macos_proc::foreground_command(pid) {
                return name;
            }

            #[cfg(target_os = "linux")]
            {
                // Read children of shell
                let children_path = format!("/proc/{}/task/{}/children", pid, pid);
                if let Ok(children) = std::fs::read_to_string(&children_path) {
                    if let Some(child_pid) = children.split_whitespace().next() {
                        let comm_path = format!("/proc/{}/comm", child_pid);
                        if let Ok(comm) = std::fs::read_to_string(&comm_path) {
                            return comm.trim().to_string();
                        }
                    }
                }
                // No children - return shell name
                let comm_path = format!("/proc/{}/comm", pid);
                if let Ok(comm) = std::fs::read_to_string(&comm_path) {
                    return comm.trim().to_string();
                }
            }

            #[cfg(windows)]
            {
                use windows_sys::Win32::Foundation::CloseHandle;
                use windows_sys::Win32::System::Diagnostics::ToolHelp::*;

                // SAFETY: CreateToolhelp32Snapshot with TH32CS_SNAPPROCESS takes a
                // snapshot of all processes. The returned handle must be closed.
                // SAFETY: a plain call; the handle is checked below and closed.
                let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
                if !snapshot.is_null() && snapshot != -1isize as *mut _ {
                    // SAFETY: PROCESSENTRY32W is plain integers and arrays, valid
                    // when zeroed.
                    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
                    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

                    // Find child process of our shell
                    let mut found_child = None;
                    let mut shell_name = None;

                    // SAFETY: `snapshot` is a live handle and `entry` has its dwSize set,

                    // as Process32FirstW/NextW require.

                    unsafe {
                        if Process32FirstW(snapshot, &mut entry) != 0 {
                            loop {
                                if entry.th32ParentProcessID == pid {
                                    // Found a child of our shell
                                    let name_len = entry
                                        .szExeFile
                                        .iter()
                                        .position(|&c| c == 0)
                                        .unwrap_or(entry.szExeFile.len());
                                    found_child = Some(String::from_utf16_lossy(
                                        &entry.szExeFile[..name_len],
                                    ));
                                }
                                if entry.th32ProcessID == pid {
                                    let name_len = entry
                                        .szExeFile
                                        .iter()
                                        .position(|&c| c == 0)
                                        .unwrap_or(entry.szExeFile.len());
                                    shell_name = Some(String::from_utf16_lossy(
                                        &entry.szExeFile[..name_len],
                                    ));
                                }
                                if Process32NextW(snapshot, &mut entry) == 0 {
                                    break;
                                }
                            }
                        }
                        CloseHandle(snapshot);
                    }

                    if let Some(name) = found_child {
                        return name;
                    }
                    if let Some(name) = shell_name {
                        return name;
                    }
                }
            }
        }
        "shell".to_string()
    }

    /// Scroll the terminal view to center the given absolute row.
    fn scroll_to_abs_row(&mut self, abs_row: usize) {
        let screen = self.read_screen();
        let scrollback_len = screen.scrollback.len();
        let visible_rows = screen.rows;
        let total_lines = scrollback_len + visible_rows;
        drop(screen);

        // Calculate scroll_offset to center abs_row in viewport
        // scroll_offset = distance from bottom of total content to bottom of viewport
        let target_bottom = abs_row + visible_rows / 2 + 1;
        if target_bottom >= total_lines {
            // Row is in or near the active buffer — no scroll needed
            self.write_screen().scroll_offset = 0;
        } else {
            let offset = total_lines - target_bottom;
            let mut screen = self.write_screen();
            screen.scroll_offset = offset.min(scrollback_len);
        }
    }
}

impl Panel for Terminal {
    fn name(&self) -> &'static str {
        "terminal"
    }

    /// ` user@host | /cwd`.
    fn status_segments(&self) -> Vec<StatusSegment> {
        let info = self.get_terminal_info();
        vec![
            StatusSegment::new(" ", SegmentKind::Label),
            StatusSegment::new(info.user_host, SegmentKind::Active),
            StatusSegment::new(" | ", SegmentKind::Label),
            StatusSegment::new(info.cwd, SegmentKind::Active),
        ]
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferWide
    }

    fn context_menu_items(&self) -> Vec<(String, String)> {
        let t = termide_i18n::t();
        let mut items = vec![(
            t.help_desc_send_to_agent().to_string(),
            SEND_TO_AGENT_ACTION.into(),
        )];
        if commands::last_output(&self.read_screen()).is_some() {
            items.push((
                t.help_desc_copy_command_output().to_string(),
                COPY_COMMAND_OUTPUT_ACTION.into(),
            ));
        }
        items
    }

    fn handle_status_action(&mut self, action: &str) -> Vec<PanelEvent> {
        match action {
            SEND_TO_AGENT_ACTION => self.send_to_agent(),
            COPY_COMMAND_OUTPUT_ACTION => self.copy_command_output(),
            _ => vec![],
        }
    }

    fn title(&self) -> String {
        let foreground = self.get_foreground_command();
        match &self.title {
            TitleSource::Shell { user_host } => {
                format!("{}/{} ({})", user_host, self.cwd_label(), foreground)
            }
            TitleSource::Command(command) => format!("{} ({})", command, foreground),
        }
    }

    fn prepare_render(&mut self, theme: &Theme, config: &std::sync::Arc<Config>) {
        // Invalidate cache if theme changed
        if self.cached_theme != *theme {
            self.cached_lines = None;
        }
        self.cached_theme = *theme;
        if self.keybindings != config.terminal.keybindings {
            self.keybindings = config.terminal.keybindings.clone();
        }
        if self.last_config.changed(config) {
            self.hotkeys = build_terminal_hotkey_table(config);
        }
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        // area is already the inner content area (accordion drew outer border)
        let theme = self.cached_theme;

        // Shown focused, the bell rung meanwhile has been answered.
        if ctx.is_focused && self.read_screen().bell {
            self.write_screen().bell = false;
        }

        // Dock the inline find bar at the BOTTOM (with a pseudographic separator
        // above it), shrinking the grid area so the PTY resize / scroll / mouse
        // math see the reduced height — consistent with the agent prompt input.
        let mut area = area;
        if let Some(mut bar) = self.find_bar.take() {
            let bar_h = bar.height().min(area.height);
            let bar_area = Rect {
                x: area.x,
                y: area.y + area.height - bar_h,
                width: area.width,
                height: bar_h,
            };
            let active = !self.find_bar_focus_buffer;
            bar.render(bar_area, buf, &theme, active);
            self.find_bar = Some(bar);

            // The bar draws its own titled top border, which is the divider.
            area = Rect {
                x: area.x,
                y: area.y,
                width: area.width,
                height: area.height.saturating_sub(bar_h),
            };
        }

        // Update size if changed (PTY follows the shrunken grid area)
        let new_rows = area.height;
        let new_cols = area.width;

        if new_rows != self.size.rows || new_cols != self.size.cols {
            let _ = self.resize(new_rows, new_cols);
        }

        // Data is read in a separate thread, just render current state
        // Show cursor only when panel is focused
        // Theme colors are now applied during get_display_lines() - no post-processing needed
        let (arc_lines, _cursor_pos, _cursor_shown) =
            self.get_display_lines(ctx.is_focused, &theme);

        // Clear the render area with background color to prevent visual artifacts
        // from previous content (modal borders, old status lines, etc.)
        let bg_style = Style::default().bg(theme.bg);
        buf.set_style(area, bg_style);

        // Render each cached line by reference, one row each — no per-frame
        // clone of the whole `Vec<Line>` (the cache holds an Arc, so consuming
        // it via `Paragraph` always deep-copied). Equivalent to the old
        // top-aligned, no-wrap `Paragraph` over the same `bg`-filled area.
        for (i, line) in arc_lines.iter().enumerate() {
            if i as u16 >= area.height {
                break;
            }
            let row = Rect {
                x: area.x,
                y: area.y + i as u16,
                width: area.width,
                height: 1,
            };
            line.render(row, buf);
        }

        // A failed command is marked on the left border, along its rows.
        if let Some(x) = ctx.border_left_x {
            let failed = commands::failed_rows(&self.read_screen(), area.height as usize);
            for row in failed {
                if let Some(cell) = buf.cell_mut((x, area.y + row as u16)) {
                    cell.set_fg(theme.error);
                    cell.set_symbol("┃");
                }
            }
        }

        // Render color preview popup if active
        if let Some(ref preview) = self.color_preview {
            preview.render(buf, area);
        }

        // Render scrollbar for scrollback history
        let screen = self.read_screen();
        let scrollback_len = screen.scrollback.len();
        let scroll_offset = screen.scroll_offset;
        let use_alt_screen = screen.use_alt_screen;
        drop(screen);

        // Only show scrollbar when not in alt screen and there's scrollback
        if !use_alt_screen && scrollback_len > 0 {
            if let Some(border_x) = ctx.border_right_x {
                // Terminal scroll is inverted: scroll_offset=0 means at bottom (current),
                // scroll_offset=scrollback_len means at top (oldest history)
                // Convert to standard scrollbar coordinates (0=top, max=bottom)
                let visible_height = area.height as usize;
                let total_lines = scrollback_len + visible_height;
                let scrollbar_offset = scrollback_len.saturating_sub(scroll_offset);

                let theme_colors = termide_core::ThemeColors::from(&self.cached_theme);
                self.scrollbars.vertical = ScrollBar::render_tracked(
                    buf,
                    border_x,
                    area.y,
                    area.height,
                    ScrollMetrics::new(scrollbar_offset, visible_height, total_lines),
                    &theme_colors,
                    ctx.is_focused,
                );
            }
        }
    }

    fn handle_key(&mut self, chord: termide_core::KeyChord) -> Vec<PanelEvent> {
        let key = chord.raw;
        // If process exited, don't handle input
        if !self.is_alive() {
            return vec![];
        }

        // Ctrl+F opens or refocuses the inline find bar (docked at the top,
        // like the editor / file manager). A full-screen program owns the
        // screen and its keys — page-down in less and vim, forward-char in
        // emacs — and the scrollback the bar searches is not what it shows,
        // so there the key goes to it; an open bar still takes it.
        if self.hotkeys.matches("search", &key)
            && (self.find_bar.is_some() || !self.read_screen().use_alt_screen)
        {
            self.open_find_bar();
            return vec![PanelEvent::NeedsRedraw];
        }

        // While the bar is open, route keys by zone. Tab toggles between the
        // bar and the terminal grid ("buffer" zone); in the grid zone Esc
        // closes the bar and other keys fall through to normal terminal input.
        if self.find_bar.is_some() {
            let plain = key.modifiers.is_empty();
            if plain && key.code == KeyCode::Tab {
                self.find_bar_focus_buffer = !self.find_bar_focus_buffer;
                return vec![PanelEvent::NeedsRedraw];
            }
            if self.find_bar_focus_buffer {
                if plain && key.code == KeyCode::Esc {
                    self.close_find_bar();
                    return vec![PanelEvent::NeedsRedraw];
                }
            } else {
                return self.handle_find_bar_key(key);
            }
        }

        // Configurable actions via HotkeyTable (key already translated by app).
        // copy/paste are routed from the global keybindings via
        // `PanelCommand::Copy`/`Paste` (see handle_command), not matched here.
        if self.hotkeys.matches("switch_directory", &key) {
            return vec![PanelEvent::OpenDirectorySwitcher];
        }
        if self.hotkeys.matches("send_to_agent", &key) {
            return self.send_to_agent();
        }
        if self.hotkeys.matches("copy_command_output", &key) {
            return self.copy_command_output();
        }
        // A full-screen program has no prompts; the keys are its own there.
        for (action, forward) in [("prev_prompt", false), ("next_prompt", true)] {
            if self.hotkeys.matches(action, &key) && !self.read_screen().use_alt_screen {
                let mut screen = self.write_screen();
                if let Some(offset) = commands::prompt_offset(&screen, forward) {
                    screen.set_scroll_offset(offset);
                }
                return vec![];
            }
        }
        if self.hotkeys.matches("scroll_up", &key) {
            let mut screen = self.write_screen();
            let scroll_amount = screen.rows.saturating_sub(1);
            screen.scroll_view_up(scroll_amount);
            return vec![];
        }
        if self.hotkeys.matches("scroll_down", &key) {
            let mut screen = self.write_screen();
            let scroll_amount = screen.rows.saturating_sub(1);
            screen.scroll_view_down(scroll_amount);
            return vec![];
        }
        if self.hotkeys.matches("scroll_top", &key) {
            let mut screen = self.write_screen();
            screen.scroll_offset = screen.scrollback.len();
            return vec![];
        }
        if self.hotkeys.matches("scroll_bottom", &key) {
            self.write_screen().reset_scroll();
            return vec![];
        }

        // Reset scroll on input, cache application_cursor_keys - single lock
        // Note: selection is NOT cleared on keypress to allow copying from running apps
        let (application_cursor_keys, keyboard_protocol) = {
            let mut screen = self.write_screen();
            screen.reset_scroll();
            (screen.application_cursor_keys, screen.keyboard_protocol)
        };

        let key = pty_key(chord);
        if keyboard_protocol != KeyboardProtocolMode::Legacy {
            if let Some(bytes) = modern_key_bytes(&key, keyboard_protocol) {
                let _ = self.send_input(&bytes);
                return vec![];
            }
        }

        // Handle special keys
        match key.code {
            KeyCode::Char(c) => {
                // Ctrl+C copies a selection; without one it is SIGINT.
                let has_selection = || {
                    let screen = self.read_screen();
                    screen.selection_start.is_some() && screen.selection_end.is_some()
                };
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && c.eq_ignore_ascii_case(&'c')
                    && has_selection()
                {
                    let copy_result = self.copy_selection_to_clipboard();
                    self.write_screen().clear_selection();
                    if let Err(e) = copy_result {
                        return vec![PanelEvent::SetStatusMessage {
                            message: termide_i18n::t().editor_clipboard_error_fmt(&e.to_string()),
                            is_error: true,
                        }];
                    }
                } else {
                    let _ = self.send_input(&legacy_key_bytes(key.code, key.modifiers));
                }
            }
            KeyCode::Enter => {
                if keyboard_protocol == KeyboardProtocolMode::Legacy
                    && (key.modifiers.contains(KeyModifiers::SHIFT)
                        || key.modifiers.contains(KeyModifiers::ALT))
                {
                    // Shift+Enter or Alt+Enter sends newline for multi-line input.
                    // Alt+Enter works on VTE terminals (gnome-terminal, etc.) where
                    // Shift+Enter is indistinguishable from Enter without kitty protocol.
                    let _ = self.send_input(b"\n");
                } else {
                    let _ = self.send_input(b"\r");
                }
            }
            KeyCode::Backspace => {
                let _ = self.send_input(&legacy_key_bytes(key.code, key.modifiers));
            }
            KeyCode::Left => {
                if let Some(m) = arrow_modifier_param(key.modifiers) {
                    let _ = self.send_input(format!("\x1b[1;{m}D").as_bytes());
                } else if application_cursor_keys {
                    // In Application Cursor Keys Mode send \x1bO instead of \x1b[
                    let _ = self.send_input(b"\x1bOD");
                } else {
                    let _ = self.send_input(b"\x1b[D");
                }
            }
            KeyCode::Right => {
                if let Some(m) = arrow_modifier_param(key.modifiers) {
                    let _ = self.send_input(format!("\x1b[1;{m}C").as_bytes());
                } else if application_cursor_keys {
                    let _ = self.send_input(b"\x1bOC");
                } else {
                    let _ = self.send_input(b"\x1b[C");
                }
            }
            KeyCode::Up => {
                if let Some(m) = arrow_modifier_param(key.modifiers) {
                    let _ = self.send_input(format!("\x1b[1;{m}A").as_bytes());
                } else if application_cursor_keys {
                    let _ = self.send_input(b"\x1bOA");
                } else {
                    let _ = self.send_input(b"\x1b[A");
                }
            }
            KeyCode::Down => {
                if let Some(m) = arrow_modifier_param(key.modifiers) {
                    let _ = self.send_input(format!("\x1b[1;{m}B").as_bytes());
                } else if application_cursor_keys {
                    let _ = self.send_input(b"\x1bOB");
                } else {
                    let _ = self.send_input(b"\x1b[B");
                }
            }
            KeyCode::Home => {
                if let Some(m) = arrow_modifier_param(key.modifiers) {
                    let _ = self.send_input(format!("\x1b[1;{m}H").as_bytes());
                } else if application_cursor_keys {
                    // In Application Cursor Keys Mode send \x1bO instead of \x1b[
                    let _ = self.send_input(b"\x1bOH");
                } else {
                    let _ = self.send_input(b"\x1b[H");
                }
            }
            KeyCode::End => {
                if let Some(m) = arrow_modifier_param(key.modifiers) {
                    let _ = self.send_input(format!("\x1b[1;{m}F").as_bytes());
                } else if application_cursor_keys {
                    let _ = self.send_input(b"\x1bOF");
                } else {
                    let _ = self.send_input(b"\x1b[F");
                }
            }
            KeyCode::Tab => {
                let _ = self.send_input(b"\t");
            }
            KeyCode::BackTab => {
                // Shift+Tab sends CSI Z sequence
                let _ = self.send_input(b"\x1b[Z");
            }
            KeyCode::Esc => {
                let _ = self.send_input(b"\x1b");
            }
            KeyCode::Insert
            | KeyCode::Delete
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::F(_) => {
                if let Some(bytes) = function_key_bytes(key.code, key.modifiers) {
                    let _ = self.send_input(&bytes);
                }
            }
            _ => {}
        }

        vec![]
    }

    fn handle_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        panel_area: Rect,
    ) -> Vec<PanelEvent> {
        self.on_mouse(mouse, panel_area)
    }

    fn handle_scroll(&mut self, delta: i32, panel_area: Rect) -> Vec<PanelEvent> {
        let tracking = self.read_screen().mouse_tracking;
        if tracking != MouseTrackingMode::None {
            let kind = if delta < 0 {
                crossterm::event::MouseEventKind::ScrollUp
            } else {
                crossterm::event::MouseEventKind::ScrollDown
            };
            let steps = delta.unsigned_abs();
            let (column, row) = self
                .last_mouse_position
                .unwrap_or((panel_area.x + 1, panel_area.y + 1));
            for _ in 0..steps {
                let mouse = crossterm::event::MouseEvent {
                    kind,
                    column,
                    row,
                    modifiers: KeyModifiers::empty(),
                };
                let _ = self.send_mouse_to_pty(&mouse, panel_area);
            }
        } else {
            let lines = delta.unsigned_abs() as usize * 3; // 3 lines per scroll unit
            let mut screen = self.write_screen();
            if delta < 0 {
                screen.scroll_view_up(lines);
            } else {
                screen.scroll_view_down(lines);
            }
        }
        vec![]
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        let mut events = std::mem::take(&mut self.pending_events);

        // A `cd` inside the shell changes what this panel's directory means to
        // the rest of the app (watched roots, the git panels' repository list).
        // Nothing else can notice it, so announce it here — once per change.
        let cwd = self.shell_cwd();
        if self.last_reported_cwd.as_deref() != Some(cwd.as_path()) {
            self.last_reported_cwd = Some(cwd);
            events.push(PanelEvent::WorkingDirectoryChanged);
        }

        // A synchronized update that outlived its time limit stops holding
        // back rendering; nothing else would redraw a panel whose program
        // died mid-frame.
        if let Some(since) = self.sync_output_expired() {
            if self.sync_timeout_redrawn != Some(since) {
                self.sync_timeout_redrawn = Some(since);
                events.push(PanelEvent::NeedsRedraw);
            }
        }

        // Handle auto-scroll during selection drag
        if !self.selection_drag_active {
            return events;
        }

        let Some((_mouse_col, mouse_row)) = self.last_mouse_position else {
            return events;
        };

        let Some(bounds) = self.panel_bounds else {
            return events;
        };

        // Calculate inner area (without border)
        let inner_y = bounds.y + 1;
        let inner_height = bounds.height.saturating_sub(2);

        let mut screen = self.write_screen();

        // Skip if no selection
        if screen.selection_start.is_none() {
            return events;
        }

        let max_scroll = screen.scrollback.len();

        // Auto-scroll up (mouse above panel)
        if mouse_row < inner_y && screen.scroll_offset < max_scroll {
            screen.scroll_view_up(1);
            // Extend selection to top visible line
            let abs_row = screen.visual_to_absolute(0);
            screen.selection_end = Some((abs_row, 0));
            events.push(PanelEvent::NeedsRedraw);
            return events;
        }

        // Auto-scroll down (mouse below panel)
        if mouse_row >= inner_y + inner_height && screen.scroll_offset > 0 {
            screen.scroll_view_down(1);
            // Extend selection to bottom visible line
            let last_row = inner_height.saturating_sub(1) as usize;
            let abs_row = screen.visual_to_absolute(last_row);
            let cols = screen.cols.saturating_sub(1);
            screen.selection_end = Some((abs_row, cols));
            events.push(PanelEvent::NeedsRedraw);
            return events;
        }

        events
    }

    fn should_auto_close(&self) -> bool {
        // Automatically close panel if process exited
        !self.is_alive()
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        if let Some(result) = self.find_bar_clipboard(&cmd) {
            return result;
        }
        match cmd {
            PanelCommand::SetHostFocus { focused } => {
                if let Err(e) = self.send_focus_event(focused) {
                    log::debug!("Terminal focus event send failed: {}", e);
                }
                CommandResult::None
            }
            // Terminals always stay active (PTY must be drained), so MarkStale/RefreshIfStale are no-ops
            PanelCommand::MarkStale | PanelCommand::RefreshIfStale => CommandResult::None,
            // Smart Ctrl+C: copy the selection if there is one, otherwise let
            // the key fall through so the shell receives it as SIGINT.
            PanelCommand::Copy => {
                let has_selection = self
                    .screen
                    .read()
                    .map(|s| s.selection_start.is_some() && s.selection_end.is_some())
                    .unwrap_or(false);
                if has_selection {
                    if let Err(e) = self.copy_selection_to_clipboard() {
                        log::error!("Terminal copy failed: {}", e);
                    }
                    CommandResult::Handled(true)
                } else {
                    CommandResult::Handled(false)
                }
            }
            // Nothing to cut from terminal output — fall through to the shell.
            PanelCommand::Cut => CommandResult::Handled(false),
            PanelCommand::Paste => {
                if let Err(e) = self.paste_from_clipboard() {
                    log::error!("Terminal paste failed: {}", e);
                }
                CommandResult::Handled(true)
            }
            PanelCommand::PasteText { text } => {
                if let Err(e) = self.paste_text(&text) {
                    log::error!("Terminal paste_text failed: {}", e);
                }
                CommandResult::None
            }
            // Commands not applicable to Terminal
            PanelCommand::OnGitUpdate { .. }
            | PanelCommand::CheckPendingGitDiff
            | PanelCommand::CheckGitDiffReceiver
            | PanelCommand::GetFsWatchInfo
            | PanelCommand::SetFsWatchRoot { .. }
            | PanelCommand::OnFsUpdate { .. }
            | PanelCommand::Reload
            | PanelCommand::GetModificationStatus
            | PanelCommand::SetGitOperationInProgress { .. }
            | PanelCommand::SelectionMade { .. }
            | PanelCommand::ChecklistDone { .. }
            | PanelCommand::ChecklistButton { .. }
            | PanelCommand::InputSubmitted { .. }
            | PanelCommand::Confirmed { .. }
            | PanelCommand::UpdateRepoPaths { .. }
            | PanelCommand::ShowGitLog { .. }
            // An agent's connection is none of a terminal's business.
            | PanelCommand::RefreshAiConnection => CommandResult::None,

            PanelCommand::ProvideCredentials { .. } | PanelCommand::CancelCredentials { .. } => {
                CommandResult::Handled(false)
            }
            PanelCommand::GetScrollBars => CommandResult::ScrollBars(self.scrollbars),
            PanelCommand::SetScrollOffset { offset, .. } => {
                // The bar counts top-down while the terminal counts rows back
                // from the live edge, so invert: bar offset 0 is the oldest
                // scrollback line, the maximum is the live screen.
                let scrollback_len = self.read_screen().scrollback.len();
                self.write_screen()
                    .set_scroll_offset(scrollback_len.saturating_sub(offset));
                CommandResult::NeedsRedraw(true)
            }
        }
    }

    fn needs_attention(&self) -> bool {
        self.read_screen().bell
    }

    fn needs_close_confirmation(&self) -> Option<String> {
        // Closing an agent's session hands it back; nothing ends.
        if self.agent_shell {
            return None;
        }
        // If process is alive and has child processes - request confirmation
        if self.is_alive() && self.has_running_processes() {
            let t = termide_i18n::t();
            Some(t.terminal_kill_confirm().to_string())
        } else {
            None
        }
    }

    fn captures_escape(&self) -> bool {
        // The open find bar consumes Escape (closes the bar). Otherwise a live
        // terminal hands it to its program — the shell at its prompt too,
        // where vi mode leaves insert mode with it — and is closed with the
        // close-panel key; only one whose program has ended closes on it.
        self.find_bar.is_some() || self.is_alive()
    }

    fn to_state(&self, _project_dir: &std::path::Path) -> Option<PanelState> {
        // An agent's session lives with the agent's, not the layout.
        if self.agent_shell {
            return None;
        }
        // Save where the shell was last working, not where the panel was
        // created: reopening the project should put the user back in the
        // directory they left off in.
        Some(PanelState::Terminal {
            working_dir: self.shell_cwd(),
        })
    }

    fn get_working_directory(&self) -> Option<std::path::PathBuf> {
        // The shell's live directory, not the one the panel started in: opening
        // a panel "here", the directory switcher and the git panels' repository
        // search all mean the directory the user is actually working in.
        Some(self.shell_cwd())
    }

    fn has_running_processes(&self) -> bool {
        if let Some(pid) = self.shell_pid {
            // Asked on close and quit for every terminal, so every branch
            // below stays at a single kernel query — no scan over all pids.
            // Falls through to `false` rather than returning outright, so the
            // trailing platform blocks stay reachable code.
            #[cfg(target_os = "macos")]
            if macos_proc::has_children(pid) {
                return true;
            }

            #[cfg(target_os = "linux")]
            {
                let children_path = format!("/proc/{}/task/{}/children", pid, pid);
                if let Ok(children) = std::fs::read_to_string(&children_path) {
                    return !children.trim().is_empty();
                }
            }

            #[cfg(windows)]
            {
                use windows_sys::Win32::Foundation::CloseHandle;
                use windows_sys::Win32::System::Diagnostics::ToolHelp::*;

                // SAFETY: a plain call; the handle is checked below and closed.
                let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
                if !snapshot.is_null() && snapshot != -1isize as *mut _ {
                    // SAFETY: PROCESSENTRY32W is plain integers and arrays, valid
                    // when zeroed.
                    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
                    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

                    // SAFETY: `snapshot` is a live handle and `entry` has its dwSize set,

                    // as Process32FirstW/NextW require.

                    unsafe {
                        if Process32FirstW(snapshot, &mut entry) != 0 {
                            loop {
                                if entry.th32ParentProcessID == pid {
                                    CloseHandle(snapshot);
                                    return true;
                                }
                                if Process32NextW(snapshot, &mut entry) == 0 {
                                    break;
                                }
                            }
                        }
                        CloseHandle(snapshot);
                    }
                }
            }
        }
        false
    }

    fn kill_processes(&mut self) {
        // A child already reaped is never signalled: its pid may belong to
        // an unrelated process by now.
        if self.has_exited() {
            return;
        }
        if let Some(pid) = self.shell_pid {
            #[cfg(unix)]
            {
                let pid = Pid::from_raw(pid as i32);
                // Hang up first, as closing a terminal window does: the
                // shell passes SIGHUP on to its jobs, which sit in process
                // groups of their own (`sleep 999 &`), and would otherwise
                // keep the terminal and the panel's reader alive.
                let foreground = self
                    .pty
                    .lock()
                    .ok()
                    .and_then(|pty| pty.process_group_leader())
                    .filter(|&group| group > 0 && group != pid.as_raw());
                let _ = signal::kill(pid, Signal::SIGHUP);
                if let Some(group) = foreground {
                    let _ = signal::killpg(Pid::from_raw(group), Signal::SIGHUP);
                }
                // The rest waits on the child: off the UI thread, which
                // would otherwise stall for each terminal closed, and for
                // good on a child stuck in the kernel.
                let child = Arc::clone(&self.child);
                let is_alive = Arc::clone(&self.is_alive);
                closing::spawn(move || {
                    let exited = || {
                        child
                            .lock()
                            .map(|mut c| matches!(c.try_wait(), Ok(Some(_))))
                            .unwrap_or(false)
                    };
                    for _ in 0..10 {
                        if exited() {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    let _ = signal::killpg(pid, Signal::SIGTERM);
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    let alive = is_alive.lock().map(|alive| *alive).unwrap_or(false);
                    if alive || !exited() {
                        let _ = signal::killpg(pid, Signal::SIGKILL);
                    }
                    let _ = child.lock().map(|mut c| c.wait());
                });
            }

            #[cfg(windows)]
            {
                // End the process tree and wait for it off the UI thread,
                // as on Unix: `taskkill` alone takes a process start.
                let child = Arc::clone(&self.child);
                closing::spawn(move || {
                    let _ = std::process::Command::new("taskkill")
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .output();
                    let _ = child.lock().map(|mut c| c.wait());
                });
            }
        }
    }
}

impl Terminal {
    /// Whether the child has exited and been reaped (reaping it if so).
    fn has_exited(&self) -> bool {
        self.child
            .lock()
            .map(|mut c| matches!(c.try_wait(), Ok(Some(_))))
            .unwrap_or(false)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // Ends a child still running and always collects its status, also
        // for one that closed its terminal but has not exited.
        self.kill_processes();
    }
}

#[cfg(test)]
#[cfg(unix)]
mod device_tests {
    use super::*;
    use std::io::Write;

    /// A program that stops reading its input (here the holder, which reads
    /// nothing) must not freeze the UI: typing and pasting far past the PTY
    /// buffer return at once, and so does closing the panel.
    #[test]
    fn input_to_a_program_that_does_not_read_never_blocks() {
        let Ok((mut term, _device)) = Terminal::new_for_device(10, 40, "app") else {
            return; // No PTY available.
        };
        let start = std::time::Instant::now();
        let text = "x".repeat(64 * 1024);
        for _ in 0..16 {
            term.paste_text(&text).unwrap();
            term.send_input(b"typed").unwrap();
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(1),
            "input waited for the program: {:?}",
            start.elapsed()
        );
        let start = std::time::Instant::now();
        drop(term);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "closing waited for the program: {:?}",
            start.elapsed()
        );
    }

    /// A background job (`sleep 999 &`) holds the terminal open after the
    /// shell is gone; closing the panel hangs it up, as closing a terminal
    /// window does, so neither the job nor the panel's reader lives on.
    #[test]
    fn closing_ends_a_background_job_of_the_shell() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("job.pid");
        let Ok(mut term) = Terminal::new_with_shell(10, 40, "/bin/bash", None) else {
            return; // No PTY or no bash.
        };
        term.send_input(format!("sleep 999 & echo $! > '{}'\r", pid_file.display()).as_bytes())
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let job = loop {
            let pid = std::fs::read_to_string(&pid_file).ok();
            if let Some(pid) = pid.and_then(|p| p.trim().parse::<i32>().ok()) {
                break Pid::from_raw(pid);
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the job never started"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let reader_alive = Arc::clone(&term.is_alive);
        drop(term);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while (signal::kill(job, None).is_ok() || *reader_alive.lock().unwrap())
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let job_left = signal::kill(job, None).is_ok();
        if job_left {
            let _ = signal::kill(job, Signal::SIGKILL);
        }
        assert!(!job_left, "the background job outlived the panel");
        assert!(
            !*reader_alive.lock().unwrap(),
            "the reader outlived the panel"
        );
    }

    /// A program that ignores the hang-up keeps the closing panel waiting
    /// for none of it: the later signals and the wait run on their own
    /// thread, and the program still ends and is reaped.
    #[test]
    fn closing_waits_on_its_own_thread_for_a_program_ignoring_the_hang_up() {
        let argv = [
            "/bin/sh".to_string(),
            "-c".into(),
            "trap '' HUP; echo ready; sleep 999".into(),
        ];
        let Ok(term) = Terminal::new_with_program(10, 40, &argv, None, &[]) else {
            return; // No PTY available.
        };
        let pid = Pid::from_raw(term.child_pid().unwrap() as i32);
        // The trap is set once the program says so.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let first_line = |term: &Terminal| -> String {
            term.screen
                .read()
                .unwrap()
                .get_line_by_absolute(0)
                .map(|cells| cells.iter().map(|c| c.ch).collect())
                .unwrap_or_default()
        };
        while !first_line(&term).contains("ready") {
            assert!(std::time::Instant::now() < deadline, "never started");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let start = std::time::Instant::now();
        drop(term);
        assert!(
            start.elapsed() < std::time::Duration::from_millis(50),
            "closing waited for the program: {:?}",
            start.elapsed()
        );

        wait_for_closing_terminals(std::time::Duration::from_secs(5));
        assert_eq!(signal::kill(pid, None), Err(nix::errno::Errno::ESRCH));
    }

    /// A command line holding a control character is never typed, so a
    /// name the quoting of the shell could not escape cannot press keys.
    #[test]
    fn a_command_with_control_characters_is_not_typed() {
        let Ok((mut term, device)) = Terminal::new_for_device(10, 40, "app") else {
            return; // No PTY available.
        };
        let tty = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&device)
            .unwrap();
        assert!(term.send_command("cd 'x\u{15}touch /tmp/pwned\r'").is_err());
        // The user is told, not left wondering why nothing happened.
        let refused = termide_i18n::t().terminal_control_chars_refused_fmt("sh");
        let events = term.tick();
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, PanelEvent::ShowError(m) if *m == refused))
                .count(),
            1,
            "{events:?}"
        );
        assert!(!term
            .tick()
            .iter()
            .any(|e| matches!(e, PanelEvent::ShowError(_))));
        term.send_command("echo ok").unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(tty), &mut line).unwrap();
        assert_eq!(line.trim_end(), "echo ok");
        term.kill_processes();
    }

    /// A program that exits on its own is reaped while the panel is still
    /// open, instead of lingering as a zombie until the panel is dropped.
    #[test]
    fn a_program_that_exits_is_reaped() {
        let argv = ["/bin/sh".to_string(), "-c".into(), "exit 0".into()];
        let Ok(term) = Terminal::new_with_program(10, 40, &argv, None, &[]) else {
            return; // No PTY available.
        };
        let pid = Pid::from_raw(term.child_pid().unwrap() as i32);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        // `kill(pid, 0)` still succeeds for a zombie; ESRCH means reaped.
        while signal::kill(pid, None).is_ok() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(signal::kill(pid, None), Err(nix::errno::Errno::ESRCH));
        assert!(!term.is_alive());
        drop(term);
    }

    /// What another process writes to the device shows in the panel, and the
    /// panel's input goes to whoever reads the device — the holder reads none.
    #[test]
    fn a_device_terminal_shows_what_is_written_to_its_device() {
        let Ok((mut term, device)) = Terminal::new_for_device(10, 40, "app") else {
            return; // No PTY available.
        };
        assert!(device.to_string_lossy().starts_with("/dev/"), "{device:?}");
        assert!(term.child_pid().is_some());
        let mut tty = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&device)
            .unwrap();
        tty.write_all(b"from the program\r\n").unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let shown = loop {
            let text: String = term
                .screen
                .read()
                .unwrap()
                .get_line_by_absolute(0)
                .map(|cells| cells.iter().map(|c| c.ch).collect())
                .unwrap_or_default();
            if text.contains("from the program") || std::time::Instant::now() > deadline {
                break text;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert!(shown.contains("from the program"), "{shown:?}");

        term.send_input(b"typed\n").unwrap();
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(tty), &mut line).unwrap();
        assert_eq!(line.trim_end(), "typed");
        term.kill_processes();
    }

    /// A synchronized update that never ends (the program died mid-frame)
    /// holds the previous frame only until its time limit, then the panel
    /// asks for one redraw and shows what the program wrote.
    #[test]
    fn a_stalled_synchronized_update_is_shown_after_its_timeout() {
        let Ok((mut term, _device)) = Terminal::new_for_device(5, 20, "app") else {
            return; // No PTY available.
        };
        let theme = termide_theme::Theme::default();
        let asks_redraw = |term: &mut Terminal| {
            term.tick()
                .iter()
                .any(|e| matches!(e, PanelEvent::NeedsRedraw))
        };
        let first_row = |term: &mut Terminal| -> String {
            let (lines, _, _) = term.get_display_lines(false, &theme);
            lines[0].spans.iter().map(|s| s.content.as_ref()).collect()
        };
        assert!(!first_row(&mut term).contains("frame"));

        {
            let mut screen = term.screen.write().unwrap();
            screen.sync_output = true;
            screen.sync_output_since = Some(std::time::Instant::now());
            for ch in "frame".chars() {
                screen.put_char(ch);
            }
            screen.dirty = true;
        }
        assert!(!first_row(&mut term).contains("frame"), "frame shown early");
        assert!(!asks_redraw(&mut term));

        term.screen.write().unwrap().sync_output_since =
            std::time::Instant::now().checked_sub(terminal::SYNC_OUTPUT_TIMEOUT);
        assert!(asks_redraw(&mut term));
        assert!(!asks_redraw(&mut term), "redraw asked twice");
        assert!(first_row(&mut term).contains("frame"));
        term.kill_processes();
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    /// The title must name the directory the shell actually runs in — it used
    /// to read the *application's* cwd, so every terminal was labelled with the
    /// project root no matter where it was opened.
    #[test]
    fn title_shows_the_shell_start_directory() {
        let dir = std::env::temp_dir().join(format!("termide-title-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let spawned = Terminal::new_with_cwd(24, 80, Some(dir.clone()));
        let title = spawned.as_ref().ok().map(|t| t.title());
        let _ = std::fs::remove_dir_all(&dir);

        // No PTY available (sandboxed test runner) — nothing to assert.
        let Some(title) = title else {
            return;
        };
        let expected = format!("/{}", dir.file_name().unwrap().to_string_lossy());
        assert!(
            title.contains(&expected),
            "title {title:?} does not name the shell directory as {expected:?}"
        );
    }

    /// The status bar and the disk indicator read the shell's directory, not
    /// termide's own working directory.
    #[test]
    fn status_info_names_the_shell_directory() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dunce::canonicalize(dir.path()).unwrap();
        let Ok(term) = Terminal::new_with_cwd(24, 80, Some(dir.clone())) else {
            return; // No PTY available.
        };
        let info = term.get_terminal_info();
        assert_eq!(info.cwd, dir.display().to_string());
        assert!(info.user_host.contains('@'), "{}", info.user_host);
    }

    /// Reopening a project must land the shell where the user left off, so the
    /// saved directory is the shell's live one, not the panel's starting one.
    #[cfg(target_os = "linux")]
    #[test]
    fn layout_saves_the_directory_the_shell_ended_in() {
        let dir = std::env::temp_dir().join(format!("termide-layout-cd-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("subdir")).unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let Ok(mut term) = Terminal::new_with_cwd(24, 80, Some(dir.clone())) else {
            let _ = std::fs::remove_dir_all(&dir);
            return; // No PTY available.
        };
        term.send_input(b"cd subdir\n").unwrap();

        let expected = dir.join("subdir");
        let mut saved = None;
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            saved = match term.to_state(std::path::Path::new("/tmp")) {
                Some(PanelState::Terminal { working_dir }) => Some(working_dir),
                other => panic!("terminal saved as {other:?}"),
            };
            if saved.as_ref() == Some(&expected) {
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            saved.as_ref(),
            Some(&expected),
            "layout kept the directory the panel was opened in"
        );
    }

    /// A `cd` inside the shell must reach the panel's reported directory too:
    /// the directory switcher, "open a panel here" and the git panels' repo
    /// search all read it, and the app is told to re-sync through
    /// `PanelEvent::WorkingDirectoryChanged`.
    #[cfg(target_os = "linux")]
    #[test]
    fn working_directory_follows_a_cd_inside_the_shell() {
        let dir = std::env::temp_dir().join(format!("termide-cwd-cd-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("subdir")).unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let Ok(mut term) = Terminal::new_with_cwd(24, 80, Some(dir.clone())) else {
            let _ = std::fs::remove_dir_all(&dir);
            return; // No PTY available.
        };
        assert_eq!(term.get_working_directory().as_ref(), Some(&dir));
        // The first tick reports the starting directory; drain it so the
        // announcement below can only come from the `cd`.
        term.tick();
        term.send_input(b"cd subdir\n").unwrap();

        let expected = dir.join("subdir");
        let mut announced = false;
        let mut reported = None;
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            announced |= term
                .tick()
                .iter()
                .any(|e| matches!(e, PanelEvent::WorkingDirectoryChanged));
            reported = term.get_working_directory();
            if reported.as_ref() == Some(&expected) {
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            reported.as_ref(),
            Some(&expected),
            "panel still reports the directory it was opened in"
        );
        assert!(
            announced,
            "the directory change was never announced to the app"
        );
    }

    /// A `cd` inside the shell must reach the title: it is read from the live
    /// process rather than captured once at spawn time.
    #[cfg(target_os = "linux")]
    #[test]
    fn title_follows_a_cd_inside_the_shell() {
        let dir = std::env::temp_dir().join(format!("termide-title-cd-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("subdir")).unwrap();
        let dir = dunce::canonicalize(&dir).unwrap();
        let Ok(mut term) = Terminal::new_with_cwd(24, 80, Some(dir.clone())) else {
            let _ = std::fs::remove_dir_all(&dir);
            return; // No PTY available.
        };
        term.send_input(b"cd subdir\n").unwrap();

        // The shell needs a moment to run the builtin, and the title caches the
        // lookup for 500ms; poll instead of guessing a single sleep.
        let mut title = String::new();
        for _ in 0..40 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            title = term.title();
            if title.contains("subdir") {
                break;
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            title.contains("subdir"),
            "title {title:?} did not follow the shell into subdir"
        );
    }

    /// Esc at an idle prompt goes to the shell — vi mode needs it — rather
    /// than asking to close the panel.
    #[test]
    fn a_live_terminal_keeps_escape_even_at_an_idle_prompt() {
        let Ok(term) = Terminal::new_with_cwd(24, 80, None) else {
            return; // No PTY available.
        };
        assert!(term.is_alive());
        assert!(term.captures_escape());
    }

    /// A program that quits writes nothing more once its last screen is
    /// drawn, so the title naming it is only caught up with if a change of
    /// title asks for a frame of its own.
    #[test]
    fn a_title_change_asks_for_a_frame() {
        let Ok(term) = Terminal::new_with_cwd(24, 80, None) else {
            return; // No PTY available.
        };
        let set_foreground = |name: &str, at: std::time::Instant| {
            *term.cached_fg_command.lock().unwrap() = (name.to_string(), at);
        };
        set_foreground("less", std::time::Instant::now());
        assert!(term.title_changed(), "the first look sees a new title");
        assert!(term.title().contains("(less)"));
        assert!(!term.title_changed(), "an unchanged title asks nothing");
        // `less` has quit: the cached name runs out and the live one differs.
        set_foreground(
            "less",
            std::time::Instant::now() - std::time::Duration::from_secs(1),
        );
        assert!(term.title_changed());
        assert!(!term.title().contains("(less)"));
    }

    /// A full-screen program gets Ctrl+F (page-down in less and vim); the
    /// shell's screen opens the find bar with it.
    #[test]
    fn ctrl_f_goes_to_a_full_screen_program() {
        let Ok(mut term) = Terminal::new_with_cwd(24, 80, None) else {
            return; // No PTY available.
        };
        let ctrl_f = || {
            termide_core::KeyChord::new(
                crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Char('f'),
                    crossterm::event::KeyModifiers::CONTROL,
                ),
                &termide_core::KeyNormalizer::default(),
            )
        };
        let mut config = Config::default();
        config.normalize();
        term.hotkeys = build_terminal_hotkey_table(&config);
        term.write_screen().use_alt_screen = true;
        term.handle_key(ctrl_f());
        assert!(term.find_bar.is_none());
        term.write_screen().use_alt_screen = false;
        term.handle_key(ctrl_f());
        assert!(term.find_bar.is_some());
    }

    /// With the find bar focused, a terminal paste and Ctrl+V edit the query
    /// rather than going to the shell, and Ctrl+X cuts from it.
    #[test]
    fn clipboard_commands_edit_the_focused_find_bar() {
        termide_ui::clipboard::use_fake_clipboard("needle");
        let Ok(mut term) = Terminal::new_with_cwd(24, 80, None) else {
            return; // No PTY available.
        };
        term.open_find_bar();
        let query = |term: &Terminal| term.find_bar.as_ref().unwrap().find_text().to_string();

        let result = term.handle_command(PanelCommand::PasteText {
            text: "ab\ncd".into(),
        });
        assert!(matches!(result, CommandResult::Handled(true)));
        assert_eq!(query(&term), "ab cd");

        term.handle_find_bar_key(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('a'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        assert!(matches!(
            term.handle_command(PanelCommand::Copy),
            CommandResult::Handled(true)
        ));
        assert_eq!(termide_ui::clipboard::paste().as_deref(), Some("ab cd"));
        assert!(matches!(
            term.handle_command(PanelCommand::Cut),
            CommandResult::Handled(true)
        ));
        assert_eq!(query(&term), "");

        termide_ui::clipboard::use_fake_clipboard("needle");
        term.handle_command(PanelCommand::Paste);
        assert_eq!(query(&term), "needle");
    }

    /// A drag that began in the find bar's field keeps selecting there when
    /// the pointer leaves the bar upwards, instead of selecting terminal text.
    #[test]
    fn a_drag_from_the_find_bar_stays_in_it_above_the_bar() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        use termide_modal::find_bar::FindField;
        termide_ui::clipboard::use_fake_clipboard("");
        let Ok(mut term) = Terminal::new_with_cwd(24, 80, None) else {
            return; // No PTY available.
        };
        term.open_find_bar();
        let panel_area = Rect::new(0, 0, 80, 24);
        let bar = term.find_bar.as_mut().unwrap();
        bar.set_text(FindField::Find, "needle".into());
        // Where the panel draws it: the last inner rows, above the border.
        let bar_area = Rect::new(1, 23 - bar.height(), 78, bar.height());
        let mut buf = Buffer::empty(panel_area);
        bar.render(bar_area, &mut buf, &termide_theme::Theme::default(), true);
        let (row, start) = (bar_area.y..bar_area.bottom())
            .find_map(|y| {
                let cells: Vec<String> =
                    (0..80).map(|x| buf[(x, y)].symbol().to_string()).collect();
                (0..cells.len() - 6)
                    .find(|&x| cells[x..x + 6].concat() == "needle")
                    .map(|x| (y, x as u16))
            })
            .expect("the find field is drawn");
        let at = |kind, column, row| MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        term.on_mouse(
            at(MouseEventKind::Down(MouseButton::Left), start + 1, row),
            panel_area,
        );
        term.on_mouse(
            at(MouseEventKind::Drag(MouseButton::Left), start + 4, 5),
            panel_area,
        );
        assert_eq!(
            term.find_bar.as_ref().unwrap().selected_text().as_deref(),
            Some("eed")
        );
        assert!(!term.selection_drag_active, "no terminal selection began");
        term.on_mouse(
            at(MouseEventKind::Up(MouseButton::Left), start + 4, 5),
            panel_area,
        );
        assert!(term.read_screen().selection_start.is_none());
    }
}
