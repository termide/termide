//! Main application module.
//!
//! Contains the App struct and all event handlers.

// Note: PanelExt is used for panel-specific operations (get current path, save editor)
// that require concrete type access. Common operations use Panel::handle_command().

use anyhow::Result;
use ratatui::{backend::Backend, Terminal};
use std::panic::AssertUnwindSafe;
use std::str::FromStr;
use std::time::Duration;

use crossterm::event::MouseEventKind;
use termide_app_core::{
    ActiveModal as CoreActiveModal, LayoutController, ModalManager, PanelProvider,
    PendingAction as CorePendingAction, StateManager, UiState,
};
use termide_core::event::{Event, EventHandler};
use termide_core::PanelCommand;
use termide_layout::{LayoutManager, PanelGroup};

use termide_config::Config;
use termide_theme::Theme;
use termide_ui::ClickTracker;

use crate::state::AppState;
use crate::PanelExt;

// Panel trait re-export
pub use termide_core::Panel;

pub use background_commands::BackgroundCommand;
pub(crate) use event_handler::remote_edit_copy;

pub mod agent_panel;
mod api_keys;
mod background_commands;
mod background_ops;
mod bg_fetch;
mod bg_git;
mod bg_lsp;
mod bg_resource;
mod debug;
mod debug_setup;
mod event_handler;
mod file_transfer_ops;
mod global_hotkeys;
mod key_handler;
mod local_ops;
mod menu_actions;
mod modal;
mod modal_handler;
mod mouse;
mod mouse_handler;
mod operation_manager_handler;
mod panel_factory;
mod panel_manager;
mod panel_operations;
mod parked_projects;
mod plugin_editor;
mod plugin_files;
mod plugin_list;
mod plugin_providers;
mod plugin_windows;
mod plugins;
mod project_layout;
mod project_transfer;
mod recent_destinations;
mod stop_editing;
mod tasks;
mod unsaved_backup;
pub(crate) mod usage;
mod vault;
mod watcher;
mod workspace_edit;

/// Main application
pub struct App {
    state: AppState,
    layout_manager: LayoutManager,
    event_handler: EventHandler,
    /// Project root directory (used for per-project layout storage)
    project_root: std::path::PathBuf,
    /// Projects open in this instance; the ones not current keep their
    /// panels parked here.
    open_projects: crate::open_projects::OpenProjects<parked_projects::ParkedProject>,
    /// Plugins running for the loaded projects.
    plugins: plugins::PluginRuntime,
    /// Last seen editor edit_version (for debounced outline sync).
    outline_last_version: u64,
    /// Last seen editor cursor line (for outline cursor sync).
    outline_last_cursor: usize,
    /// Timestamp of last outline content update (debounce 1s).
    outline_last_edit_time: Option<std::time::Instant>,
    /// Click tracker for double-click on panel title (directory picker).
    title_click_tracker: ClickTracker<(u16, u16)>,
    /// Cached command list for Command Palette (index → action name).
    command_palette_actions: Option<Vec<String>>,
    /// Debug launches offered by the open choice list (index → launch).
    debug_choices: Option<Vec<debug::DebugChoice>>,
    /// The DAP session, shared with the debug panel.
    debug_session: termide_debug::dap::SharedSession,
    /// Breakpoint store version the session was last told about.
    debug_breakpoints_version: u64,
    /// The stop last shown in an editor, so each stop is shown once.
    debug_revealed: Option<(std::path::PathBuf, usize)>,
    /// The process holding the terminal a debugged program was pointed at.
    debug_terminal_pid: Option<u32>,
    /// The last launch through a debug adapter, as it was asked for, for a
    /// restart.
    debug_last_launch: Option<termide_debug::dap::LaunchSpec>,
    /// Agents' `debug` calls waiting for the session to get somewhere.
    debug_waiters: Vec<agent_panel::DebugWaiter>,
    /// Agents' checks of the files they changed, waiting for the language
    /// servers.
    lsp_checks: agent_panel::LspChecks,
    /// Destinations on servers of copies and moves being resolved in the
    /// background, and what waits for each.
    destination_resolves: modal::DestinationResolves,
    /// The editor, terminal and agent panel last used, for the text the
    /// user hands an agent.
    snippet_sources: agent_panel::SnippetSources,
    /// Capability-aware key normalizer. Used to build a `KeyChord` from
    /// raw `KeyEvent`s on the dispatch boundary so that all matchers
    /// downstream see canonical keys while text-input and PTY paths
    /// keep the original raw event.
    normalizer: termide_keyboard::KeyNormalizer,
    /// Whether the project layout is persisted. Disabled when termide is launched
    /// with explicit file arguments ($EDITOR mode), so editing a commit
    /// message or crontab never restores or overwrites the project layout.
    persist_layout: bool,
    /// The open projects and the current one as last saved for reopening,
    /// `None` until saved. Nothing is saved while only the project started in
    /// is open: a launch for a single directory must not replace the list of
    /// the run before.
    saved_open_projects: Option<termide_project::SavedOpenProjects>,
    /// The open projects this instance holds against a second one, by root.
    /// Taken before a project opens and let go once it is closed; a project
    /// opened unguarded (see [`termide_project::claim_project`]) has none.
    project_claims: std::collections::HashMap<std::path::PathBuf, termide_project::ProjectClaim>,
    /// Projects moving or being copied, until their file operations end.
    project_transfers: Vec<project_transfer::ProjectTransfer>,
    /// The root of the current project while it is emptied for its move:
    /// its layout, saved before, is not saved over with the empty one.
    vacated_root: Option<std::path::PathBuf>,
    /// Reopen the projects of the last run as soon as the loop starts, as
    /// the Projects menu item does: `Some(true)` for `termide --restore`,
    /// which also resumes agents' unfinished work, `Some(false)` for
    /// `general.restore_projects`, which leaves it until its project is
    /// entered.
    restore_projects: Option<bool>,
    /// Projects reopened without loading whose agents left work unfinished:
    /// marked for attention until entered, as a loaded one would be.
    pending_agent_work: std::collections::HashSet<std::path::PathBuf>,
    /// Terminal capabilities this process was started with. Kept so that a
    /// reattach can re-enter exactly the modes startup entered.
    #[cfg_attr(
        not(unix),
        expect(dead_code, reason = "only a Unix detached instance is reattached")
    )]
    keyboard_caps: termide_keyboard::KeyboardCaps,
    /// Focus signature (group index, active panel name) from the previous
    /// input, used to detect when focus moves to a git panel so it can be
    /// refreshed automatically (no manual Ctrl+R).
    last_focus_sig: Option<(usize, String)>,
    /// Off-thread `list_models` started when the settings modal opens, polled
    /// each loop so the AI model field's dropdown (and a CLI agent's
    /// reasoning levels) fills in once it arrives.
    settings_model_fetch:
        Option<std::sync::mpsc::Receiver<Result<agent_panel::SettingsModels, String>>>,
    /// A change the settings modal made, taken from it right after the event
    /// that made it and saved before the event handling returns.
    settings_save: Option<termide_modal::SettingsSave>,
    /// The password vault and the credential prompts in progress.
    vault: vault::VaultState,
    /// An open project held by the mouse to reorder.
    project_drag: Option<mouse::project_drag::ProjectDrag>,
    /// A menu title held by the mouse to reorder the menu bar.
    menu_drag: Option<mouse::menu_drag::MenuDrag>,
    /// Destinations confirmed in the path prompts, per project, this run.
    recent_destinations: recent_destinations::RecentDestinations,
    /// The backups of unsaved changes made while termide runs.
    unsaved_backups: unsaved_backup::UnsavedBackups,
}

/// Where this run logs: a new file in the `logs/` of the project it starts
/// in, after the store dropped the logs no run wrote to for a day; the
/// system temp directory when there is no data directory.
fn project_log_path(project_root: &std::path::Path) -> std::path::PathBuf {
    termide_project::sweep_store();
    termide_project::project_dir(project_root)
        .map(|dir| termide_project::new_log_path(&dir))
        .unwrap_or_else(|_| {
            std::env::temp_dir().join(format!(
                "termide-{}",
                termide_project::generate_log_filename()
            ))
        })
}

/// Start the log: in the file the config names, else in a new file of the
/// project this run starts in (which a cleared `logging.file_path` goes
/// back to).
fn init_logger(config: &Config, project_root: &std::path::Path) {
    termide_logger::init(
        project_log_path(project_root),
        log_file_override(config),
        termide_config::constants::MAX_LOG_ENTRIES,
        log_min_level(config),
    );
}

/// The log file `logging.file_path` names, if any.
fn log_file_override(config: &Config) -> Option<std::path::PathBuf> {
    config
        .logging
        .file_path
        .as_ref()
        .map(std::path::PathBuf::from)
}

/// The minimum level `logging.min_level` names; `info` when it names none.
fn log_min_level(config: &Config) -> termide_logger::LogLevel {
    termide_logger::LogLevel::from_str(&config.logging.min_level)
        .unwrap_or(termide_logger::LogLevel::Info)
}

/// Keep the windows external agents report in `<config>/ai/acp-windows.json`,
/// for sizing what a new session of one is told of a conversation it joins.
fn remember_agent_windows() {
    if let Ok(dir) = termide_config::get_config_dir() {
        termide_agent_acp::remember_windows_in(
            dir.join(termide_agent_core::GLOBAL_AGENT_DIR)
                .join("acp-windows.json"),
        );
    }
}

impl App {
    /// Create a new application
    pub fn new() -> Self {
        let mut state = AppState::new();
        state.detach_available = Self::detect_detach_available();
        agent_panel::publish_shell(state.config.terminal.default_shell.as_deref());
        termide_panel_terminal::set_scrollback_lines(state.config.terminal.scrollback_lines);
        termide_panel_terminal::set_shell_integration(state.config.terminal.shell_integration);

        // Get project root from current working directory
        let project_root = std::env::current_dir().unwrap_or_else(|_| {
            // Fallback to home directory if current_dir fails
            dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("/"))
        });

        // Load project-local bookmarks from .termide/ if present
        state.project_root = project_root.clone();
        *state
            .lsp_trust_root
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = project_root.clone();
        state.project_bookmarks = termide_config::BookmarksConfig::load_from_project(&project_root);

        // Initialize logger in the project directory (before other initializations that log)
        init_logger(&state.config, &project_root);
        log::info!("Application started");
        remember_agent_windows();

        // Initialize unified watcher for filesystem and git events
        match termide_watcher::create_watcher() {
            Ok(watcher) => {
                state.watcher = Some(watcher);
                log::info!("Unified watcher initialized");
            }
            Err(e) => {
                log::error!("Failed to initialize watcher: {}", e);
            }
        }

        Self {
            state,
            layout_manager: LayoutManager::new(),
            event_handler: EventHandler::new(Duration::from_millis(
                termide_config::constants::EVENT_HANDLER_INTERVAL_MS,
            )),
            open_projects: crate::open_projects::OpenProjects::new(project_root.clone()),
            plugins: plugins::PluginRuntime::new(),
            project_root,
            outline_last_version: 0,
            outline_last_cursor: 0,
            outline_last_edit_time: None,
            title_click_tracker: ClickTracker::new(),
            command_palette_actions: None,
            debug_choices: None,
            debug_session: Default::default(),
            debug_breakpoints_version: 0,
            debug_revealed: None,
            debug_waiters: Vec::new(),
            lsp_checks: Default::default(),
            destination_resolves: Default::default(),
            snippet_sources: Default::default(),
            debug_terminal_pid: None,
            debug_last_launch: None,
            normalizer: termide_keyboard::KeyNormalizer::default(),
            keyboard_caps: termide_keyboard::KeyboardCaps::default(),
            persist_layout: true,
            saved_open_projects: None,
            project_claims: Default::default(),
            project_transfers: Vec::new(),
            vacated_root: None,
            project_drag: None,
            menu_drag: None,
            restore_projects: None,
            pending_agent_work: Default::default(),
            last_focus_sig: None,
            settings_model_fetch: None,
            settings_save: None,
            vault: vault::VaultState::default(),
            recent_destinations: Default::default(),
            unsaved_backups: Default::default(),
        }
    }

    /// Create a new application with a pre-loaded config and specified terminal size.
    /// This avoids double config loading by accepting an already-configured Config.
    ///
    /// `caps` carries the keyboard-protocol capabilities detected at
    /// startup (Kitty enhancement flags). The `KeyNormalizer` reads
    /// them so quirk fixes (VTE Ctrl+7, caps-lock strip) apply only on
    /// terminals where they make sense.
    pub fn new_with_config(
        config: Config,
        global_baseline: Config,
        runtime_overrides: termide_config::RuntimeOverrides,
        width: u16,
        height: u16,
        caps: termide_keyboard::KeyboardCaps,
    ) -> Self {
        let theme = Theme::get_by_name(&config.general.theme);
        let mut state = AppState::with_config_and_theme(config, global_baseline, theme);
        state.runtime_overrides = runtime_overrides;
        state.update_terminal_size(width, height);
        state.detach_available = Self::detect_detach_available();
        agent_panel::publish_shell(state.config.terminal.default_shell.as_deref());
        termide_panel_terminal::set_scrollback_lines(state.config.terminal.scrollback_lines);
        termide_panel_terminal::set_shell_integration(state.config.terminal.shell_integration);

        // Get project root from current working directory
        let project_root = std::env::current_dir()
            .unwrap_or_else(|_| dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("/")));

        // Initialize logger in the project directory
        init_logger(&state.config, &project_root);
        log::info!("Application started");
        remember_agent_windows();

        // Initialize unified watcher for filesystem and git events
        match termide_watcher::create_watcher() {
            Ok(watcher) => {
                state.watcher = Some(watcher);
                log::info!("Unified watcher initialized");
            }
            Err(e) => {
                log::error!("Failed to initialize watcher: {}", e);
            }
        }

        // Warn about same-section conflicts and bindings that need
        // Kitty keyboard protocol (when this terminal does not advertise
        // it). Logs only — config is left as-is per user choice.
        Self::log_keybinding_warnings(&state.config, caps);

        Self {
            state,
            layout_manager: LayoutManager::new(),
            event_handler: EventHandler::new(Duration::from_millis(
                termide_config::constants::EVENT_HANDLER_INTERVAL_MS,
            )),
            open_projects: crate::open_projects::OpenProjects::new(project_root.clone()),
            plugins: plugins::PluginRuntime::new(),
            project_root,
            outline_last_version: 0,
            outline_last_cursor: 0,
            outline_last_edit_time: None,
            title_click_tracker: ClickTracker::new(),
            command_palette_actions: None,
            debug_choices: None,
            debug_session: Default::default(),
            debug_breakpoints_version: 0,
            debug_revealed: None,
            debug_waiters: Vec::new(),
            lsp_checks: Default::default(),
            destination_resolves: Default::default(),
            snippet_sources: Default::default(),
            debug_terminal_pid: None,
            debug_last_launch: None,
            normalizer: termide_keyboard::KeyNormalizer::new(caps),
            keyboard_caps: caps,
            persist_layout: true,
            saved_open_projects: None,
            project_claims: Default::default(),
            project_transfers: Vec::new(),
            vacated_root: None,
            project_drag: None,
            menu_drag: None,
            restore_projects: None,
            pending_agent_work: Default::default(),
            last_focus_sig: None,
            settings_model_fetch: None,
            settings_save: None,
            vault: vault::VaultState::default(),
            recent_destinations: Default::default(),
            unsaved_backups: Default::default(),
        }
    }

    /// Re-establish the terminal after a client attached to this detached
    /// instance.
    ///
    /// The client's terminal is a different terminal than the one this process
    /// started on: it has none of the modes switched on, its screen is blank,
    /// and it may not even be the same kind of terminal. Everything that was
    /// negotiated at startup is negotiated again here, against the terminal
    /// that is actually looking at the instance now.
    #[cfg(unix)]
    pub(super) fn handle_reattach(&mut self) {
        // The client reports what its terminal is and what it can do. Both
        // have to be adopted before the modes are re-entered: `$TERM` drives
        // colour detection and every shell spawned from here on, and the
        // keyboard capabilities decide whether the Kitty protocol is pushed —
        // without which no `Alt+<letter>` binding fires on macOS.
        if let Some(client) = termide_detach::adopt_client_terminal() {
            let caps = termide_core::refresh_terminal_caps();
            termide_theme::set_ansi16_mode(caps.needs_color_adaptation());
            self.state.reload_theme();

            self.keyboard_caps = termide_keyboard::KeyboardCaps::from_probe(
                client.kitty,
                self.state.config.general.report_all_keys,
                client.via_ssh,
            );
            self.normalizer = termide_keyboard::KeyNormalizer::new(self.keyboard_caps);
            let vs16_wide = termide_core::adopt_variation_selector_width(Some(client.vs16_wide));
            log::info!(
                "Client terminal makes emoji + VS16 {} wide",
                if vs16_wide {
                    "two columns"
                } else {
                    "one column"
                }
            );
            // Matching depends on the capabilities, so the cached table built
            // against the old ones has to go.
            self.state.cache.hotkey_table = None;

            log::info!(
                "Reattached from a {} terminal (kitty: {}, ssh: {})",
                client.term,
                client.kitty,
                client.via_ssh
            );
        }

        if let Err(e) = termide_core::enter_terminal_modes(&self.keyboard_caps, None) {
            log::warn!("Failed to re-enter terminal modes after reattach: {e}");
        }
        self.update_terminal_title();
        self.state.needs_redraw = true;
    }

    /// Whether this termide can be detached from — that is, whether it is
    /// hosted in a detachable instance at all.
    ///
    /// A process already bound to the terminal's PTY cannot be moved into
    /// another one, so detaching is only ever possible when the host was
    /// created at startup (`--detached`, or `general.always_detachable`).
    pub(super) fn detach_available(&self) -> bool {
        self.state.detach_available
    }

    /// Probe the environment once, at construction.
    fn detect_detach_available() -> bool {
        #[cfg(unix)]
        {
            termide_detach::hosted_instance_id().is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    /// Detach this instance from its client, leaving everything running.
    ///
    /// Reports through the status line rather than failing: outside a detached
    /// instance the action is meaningless, and the user needs to be told that
    /// rather than left wondering why nothing happened.
    pub(super) fn handle_detach_instance(&mut self) {
        let t = termide_i18n::t();

        #[cfg(unix)]
        match termide_detach::request_detach_from_host() {
            Ok(true) => {}
            Ok(false) => self
                .state
                .set_info(t.detach_not_detached_instance().to_string()),
            Err(e) => {
                log::warn!("Detach request failed: {e:#}");
                self.state.set_error(t.detach_failed().to_string());
            }
        }

        #[cfg(not(unix))]
        self.state
            .set_info(t.detach_not_detached_instance().to_string());
    }

    /// Enable or disable project layout persistence. Disabled for `$EDITOR`-style
    /// launches (explicit file arguments) so the project layout is neither
    /// restored nor overwritten.
    pub fn set_layout_persistence(&mut self, enabled: bool) {
        self.persist_layout = enabled;
    }

    /// Reopen the projects of the last run in the background once the
    /// application starts. Without a saved set the launch is an ordinary one.
    ///
    /// `resume_agent_work` loads at once the projects whose agents left work
    /// unfinished, so a failed request is tried again and a goal asks to go
    /// on, as `termide --restore` and the menu item do. A restore the user
    /// did not ask for this launch leaves that to the user entering them.
    pub fn restore_projects_on_start(&mut self, resume_agent_work: bool) {
        self.restore_projects = Some(resume_agent_work);
    }

    /// Open a file path in a new editor panel, creating the file (and parent
    /// directories) if it does not exist yet.
    pub fn open_path_in_editor(&mut self, path: std::path::PathBuf) -> Result<()> {
        if !path.exists() {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            std::fs::File::create(&path)?;
        }
        self.open_editor_for_file(path)
    }

    /// Open a path given on the command line. A text file opens in the
    /// editor, and a missing one is created there, so termide works as
    /// `$EDITOR` for new files too; a directory opens in a file manager, and
    /// a file the text editor cannot load goes where [`cli_open_event`]
    /// sends it.
    pub fn open_cli_path(&mut self, path: std::path::PathBuf) -> Result<()> {
        // Every other way in hands panels absolute paths; a relative one here
        // would give the language server an empty workspace root and bad URIs.
        let path = std::path::absolute(&path).unwrap_or(path);
        if path.is_dir() {
            let panel = termide_panel_file_manager::FileManager::new_with_path(path);
            self.add_panel(Box::new(panel));
            self.state.needs_watcher_registration = true;
            return Ok(());
        }
        match cli_open_event(&path) {
            Some(event) => self.process_panel_events(vec![event]),
            None => self.open_path_in_editor(path),
        }
    }

    /// Log same-section conflicts and bindings that need Kitty
    /// keyboard protocol on terminals that don't advertise it.
    fn log_keybinding_warnings(config: &Config, caps: termide_keyboard::KeyboardCaps) {
        let conflicts = termide_config::find_conflicts(config);
        for c in conflicts
            .iter()
            .filter(|c| c.kind == termide_config::ConflictKind::SameSection)
        {
            let where_str = c
                .locations
                .iter()
                .map(|l| l.display())
                .collect::<Vec<_>>()
                .join(", ");
            log::warn!(
                "Keybinding {} is assigned to multiple actions in the same section: {}",
                c.binding,
                where_str,
            );
        }
        // A global action takes the chord before any panel sees it.
        for c in conflicts
            .iter()
            .filter(|c| c.kind == termide_config::ConflictKind::CrossSectionShadowed)
        {
            let where_str = c
                .locations
                .iter()
                .map(|l| l.display())
                .collect::<Vec<_>>()
                .join(", ");
            log::warn!(
                "Keybinding {} is taken by a global action before the panel's: {}",
                c.binding,
                where_str,
            );
        }

        // macOS: Option composes text unless REPORT_ALL_KEYS_AS_ESCAPE_CODES is
        // active, so every `Alt+<char>` chord arrives as a composed glyph
        // (`Option+F` → `ƒ`) with no ALT bit and simply never fires. Say so,
        // with the remedy that applies to the terminal at hand.
        if cfg!(target_os = "macos") && !caps.all_keys {
            let affected = termide_config::enumerate_bindings(config)
                .into_iter()
                .filter(|(_, parsed, _)| termide_config::binding_requires_macos_all_keys(parsed))
                .count();
            if affected > 0 {
                let remedy = if caps.kitty_full {
                    "set general.report_all_keys = true in config.toml"
                } else {
                    "this terminal has no Kitty keyboard protocol; enable its own \
                     Option-as-Alt setting (Ghostty: macos-option-as-alt, \
                     Terminal.app: Use Option as Meta key)"
                };
                log::warn!(
                    "{affected} Alt+<key> keybinding(s) cannot fire on macOS because \
                     Option is composing text instead: {remedy}.",
                );
            }
        }

        // macOS: with "Use F1, F2, etc. keys as standard function keys" off —
        // the system default — the whole F-row sends media keys instead. Most
        // actions survive on their non-F alternative; these have none, so they
        // become unreachable entirely. There is no way to read that system
        // setting from a terminal, so this states the condition rather than
        // detecting it.
        if cfg!(target_os = "macos") {
            let stuck = termide_config::actions_reachable_only_by_function_key(config);
            if !stuck.is_empty() {
                let list = stuck
                    .iter()
                    .map(|(location, bindings)| {
                        format!("{} ({})", location.display(), bindings.join(", "))
                    })
                    .collect::<Vec<_>>()
                    .join("; ");
                log::warn!(
                    "{} action(s) are bound to a function key and nothing else, so they \
                     cannot be invoked unless macOS is set to send real function keys \
                     (System Settings > Keyboard > \"Use F1, F2, etc. keys as standard \
                     function keys\"): {list}",
                    stuck.len(),
                );
            }
        }

        if !caps.kitty_full {
            let problematic: Vec<_> = termide_config::enumerate_bindings(config)
                .into_iter()
                .filter(|(_, parsed, _)| termide_config::binding_requires_kitty(parsed))
                .collect();
            if !problematic.is_empty() {
                let mut sample: Vec<String> = problematic
                    .iter()
                    .take(5)
                    .map(|(loc, _, raw)| format!("{} ({})", raw, loc.display()))
                    .collect();
                if problematic.len() > sample.len() {
                    sample.push(format!("…and {} more", problematic.len() - sample.len()));
                }
                log::warn!(
                    "{} keybinding(s) require Kitty keyboard protocol; this terminal \
                     does not advertise it. Affected: {}",
                    problematic.len(),
                    sample.join(", "),
                );
            }
        }
    }

    /// Persist a preference chosen from the menus (theme, language) in the
    /// global settings, and make it the running config.
    ///
    /// `set` is applied to the global layer, which is saved, and to the
    /// running config. A project file, if any, is saved again against the
    /// new global layer: being a diff, it drops a value of its own for the
    /// preference, so the choice holds in every project. A per-project value
    /// is set in the settings with `Stored: Project`.
    pub(super) fn save_global_preference(&mut self, set: impl Fn(&mut Config)) -> Result<()> {
        let mut global = (*self.state.global_baseline).clone();
        set(&mut global);
        global.save_global()?;
        self.state.global_baseline = std::sync::Arc::new(global);

        let mut running = (*self.state.config).clone();
        set(&mut running);
        let running = self.state.runtime_overrides.strip(running);
        if termide_config::project_config_path(&self.project_root).exists() {
            running.save_project(&self.project_root, &self.state.global_baseline)?;
        }
        self.adopt_stored_config(running);
        Ok(())
    }

    /// Persist a change from the settings modal where it says, and make it
    /// the running config.
    ///
    /// In the project, the config is saved as a diff against the global
    /// layer. Globally, it becomes the global layer, and a project file, if
    /// any, is deleted: storing globally means the project overrides
    /// nothing. A failure is reported on the status line rather than in a
    /// modal, which would close the settings.
    pub(super) fn persist_settings(&mut self, save: termide_modal::SettingsSave) {
        let termide_modal::SettingsSave { config, in_project } = save;
        let config = self.state.runtime_overrides.strip(config);
        let result = if in_project {
            config.save_project(&self.project_root, &self.state.global_baseline)
        } else {
            config.save_global().and_then(|()| {
                let project_path = termide_config::project_config_path(&self.project_root);
                if project_path.exists() {
                    std::fs::remove_file(&project_path)?;
                    log::info!("Removed project settings at {}", project_path.display());
                }
                Ok(())
            })
        };
        if let Err(e) = result {
            log::error!("Failed to save settings: {e}");
            self.state
                .set_error(termide_i18n::t().settings_save_failed_fmt(&e.to_string()));
            return;
        }
        if !in_project {
            self.state.global_baseline = std::sync::Arc::new(config.clone());
        }
        self.adopt_stored_config(config);
    }

    /// Save what the settings modal changed, if anything. Cheap; called
    /// after every event the modal handles and on every tick.
    pub(super) fn flush_settings_save(&mut self) {
        if let Some(termide_modal::ActiveModal::Settings(modal)) = self.state.active_modal.as_mut()
        {
            if let Some(save) = modal.take_save_request() {
                self.settings_save = Some(save);
            }
        }
        if let Some(save) = self.settings_save.take() {
            self.persist_settings(save);
        }
        // Routes the user asked an agent's card to remember.
        for (agent, route) in agent_panel::take_routes_to_save() {
            if let Err(e) = self.save_global_preference(|config| {
                config.ai.agents.insert(agent.clone(), route.clone());
            }) {
                log::error!("Failed to save the route of agent {agent}: {e}");
                self.state
                    .set_error(termide_i18n::t().settings_save_failed_fmt(&e.to_string()));
            }
        }
        self.take_settings_key_changes();
    }

    /// Make `config`, a config as the files give it, the running config,
    /// with what the session forces (`--no-lsp`, …) on top.
    pub(super) fn adopt_stored_config(&mut self, mut config: Config) {
        self.state.runtime_overrides.apply(&mut config);
        self.adopt_config(config);
    }

    /// The global config file changed outside the settings (saved in the
    /// editor): it becomes the global layer, the project's file goes back
    /// on top of it, and the session's overrides on top of that.
    pub(super) fn adopt_global_file(&mut self, mut global: Config) {
        global.normalize();
        match Config::with_project_overlay(&global, &self.project_root) {
            Ok((config, warnings)) => {
                for warning in warnings {
                    log::warn!("{warning}");
                }
                self.state.global_baseline = std::sync::Arc::new(global);
                self.adopt_stored_config(config);
            }
            Err(e) => log::warn!("Could not apply the saved config: {e}"),
        }
    }

    /// Make `config` the running config, carrying out what changed in it:
    /// theme, language, icons, logging, language servers, AI settings and
    /// the hotkey table.
    pub(super) fn adopt_config(&mut self, config: Config) {
        let old = std::sync::Arc::clone(&self.state.config);
        if config.general.theme != old.general.theme {
            self.state.set_theme(&config.general.theme);
        }
        if config.general.icon_mode != old.general.icon_mode {
            termide_core::set_icon_mode(config.general.icon_mode);
            self.state.needs_redraw = true;
        }
        if config.menu != old.menu {
            termide_ui_render::set_menu_bar(&config.menu);
            self.state.needs_redraw = true;
        }
        if config.logging.min_level != old.logging.min_level {
            termide_logger::set_min_level(log_min_level(&config));
        }
        if config.logging.file_path != old.logging.file_path {
            termide_logger::set_file_path(log_file_override(&config));
        }
        // Only what the servers are run with: the completion and hover
        // settings are read where they are used.
        let lsp_changed = config.lsp.enabled != old.lsp.enabled
            || AppState::create_lsp_config(&config) != AppState::create_lsp_config(&old);
        if config.general.language != old.general.language {
            if let Err(e) = termide_i18n::set_language(&config.general.language) {
                log::warn!("Failed to set language: {e}");
            }
        }
        // Published process-wide: only when it changed, so that entering a
        // project does not reset what the agents read for nothing.
        if config.ai_differs_from(&old) {
            agent_panel::publish_ai_settings(&config.ai);
            // And to the panels already open: each takes the settings of the
            // connection it runs on, so an edited connection needs no reopen.
            // A panel mid-run keeps its endpoint until the run is over.
            for panel in self.layout_manager.iter_all_panels_mut() {
                if panel
                    .handle_command(PanelCommand::RefreshAiConnection)
                    .needs_redraw()
                {
                    self.state.needs_redraw = true;
                }
            }
        }
        if config.terminal.default_shell != old.terminal.default_shell {
            agent_panel::publish_shell(config.terminal.default_shell.as_deref());
        }
        termide_panel_terminal::set_scrollback_lines(config.terminal.scrollback_lines);
        termide_panel_terminal::set_shell_integration(config.terminal.shell_integration);
        // Plugins learn the language in `initialize`: a new one starts them
        // afresh, as a change of their settings does.
        if config.plugins != old.plugins || config.general.language != old.general.language {
            self.plugins.mark_dirty();
        }
        // The table is built from the keybindings in the config.
        self.state.cache.hotkey_table = None;
        self.state.config = std::sync::Arc::new(config);
        if lsp_changed {
            self.reconfigure_lsp();
        }
    }

    /// Log git availability status to journal
    pub fn log_git_status(&self, git_available: bool) {
        if git_available {
            log::info!("Git detected and available");
        } else {
            log::warn!("Git not found - git integration disabled");
        }
    }

    /// Add a panel (automatically stacks if width threshold is reached)
    pub fn add_panel(&mut self, mut panel: Box<dyn Panel>) {
        use termide_core::PanelCommand;

        // Notify new panel about current git operation state
        if self.state.ui.git_operation_in_progress {
            let operation = self
                .state
                .git_operation_handle
                .as_ref()
                .map(|h| h.operation.clone());
            panel.handle_command(PanelCommand::SetGitOperationInProgress {
                in_progress: true,
                operation,
                spinner_frame: self.state.ui.spinner_frame,
            });
        }

        self.apply_plugin_files(&mut panel);
        let terminal_width = self.state.terminal.width;
        let config = &self.state.config;
        self.layout_manager.add_panel(panel, config, terminal_width);
        self.state.needs_watcher_registration = true;
    }

    /// Add panel without changing focus.
    /// Used for preview panels where focus should stay on the source panel.
    pub fn add_panel_without_focus(&mut self, mut panel: Box<dyn Panel>) {
        use termide_core::PanelCommand;

        // Notify new panel about current git operation state
        if self.state.ui.git_operation_in_progress {
            let operation = self
                .state
                .git_operation_handle
                .as_ref()
                .map(|h| h.operation.clone());
            panel.handle_command(PanelCommand::SetGitOperationInProgress {
                in_progress: true,
                operation,
                spinner_frame: self.state.ui.spinner_frame,
            });
        }

        self.apply_plugin_files(&mut panel);
        let terminal_width = self.state.terminal.width;
        let config = &self.state.config;
        self.layout_manager
            .add_panel_without_focus(panel, config, terminal_width);
        self.state.needs_watcher_registration = true;
    }

    /// Setup default layout based on terminal width.
    ///
    /// | Width   | Groups | Layout                                                  |
    /// |---------|--------|---------------------------------------------------------|
    /// | 1-99    | 1      | [*: FM]                                                 |
    /// | 100-139 | 2      | [*: FM] + [40: FM, GitStatus?]                          |
    /// | 140-199 | 3      | [*: FM] + [40: FM] + [40: GitStatus?, Outline]          |
    /// | 200+    | 3      | [*: FM] + [*: FM] + [40: GitStatus?, Outline]           |
    ///
    /// `*` = remaining space. GitStatus added only if a git repo is detected.
    pub fn setup_default_layout(&mut self) {
        use termide_panel_file_manager::FileManager;

        let width = self.state.terminal.width;
        let repo_root = termide_git::find_repo_root(&self.project_root);

        if width < 100 {
            // 1 group: [*: FM]
            let g1 = PanelGroup::new(Box::new(FileManager::new()));
            self.layout_manager.panel_groups.push(g1);
            self.layout_manager.focus = 0;
        } else if width < 140 {
            // 2 groups: [*: FM] + [40: FM, GitStatus?]
            let g1 = PanelGroup::new(Box::new(FileManager::new()));

            let mut g2 = PanelGroup::new(Box::new(FileManager::new()));
            if let Some(repo) = repo_root {
                g2.add_panel(Box::new(
                    termide_panel_git_status::GitStatusPanel::new_for_repo(
                        repo,
                        Some(&self.project_root),
                    ),
                ));
            }
            g2.width = Some(40);

            self.layout_manager.panel_groups.push(g1);
            self.layout_manager.panel_groups.push(g2);
            self.layout_manager.focus = 0;
        } else if width < 200 {
            // 3 groups: [*: FM] + [40: FM] + [40: GitStatus?, Outline]
            let g1 = PanelGroup::new(Box::new(FileManager::new()));

            let mut g2 = PanelGroup::new(Box::new(FileManager::new()));
            g2.width = Some(40);

            let mut g3 = if let Some(repo) = repo_root {
                let mut g = PanelGroup::new(Box::new(
                    termide_panel_git_status::GitStatusPanel::new_for_repo(
                        repo,
                        Some(&self.project_root),
                    ),
                ));
                g.add_panel(Box::new(termide_panel_outline::OutlinePanel::new(
                    *self.state.theme,
                )));
                g
            } else {
                PanelGroup::new(Box::new(termide_panel_outline::OutlinePanel::new(
                    *self.state.theme,
                )))
            };
            g3.width = Some(40);

            self.layout_manager.panel_groups.push(g1);
            self.layout_manager.panel_groups.push(g2);
            self.layout_manager.panel_groups.push(g3);
            self.layout_manager.focus = 0;
        } else {
            // 200+: [*: FM] + [*: FM] + [40: GitStatus?, Outline]
            let g1 = PanelGroup::new(Box::new(FileManager::new()));

            let g2 = PanelGroup::new(Box::new(FileManager::new()));

            let mut g3 = if let Some(repo) = repo_root {
                let mut g = PanelGroup::new(Box::new(
                    termide_panel_git_status::GitStatusPanel::new_for_repo(
                        repo,
                        Some(&self.project_root),
                    ),
                ));
                g.add_panel(Box::new(termide_panel_outline::OutlinePanel::new(
                    *self.state.theme,
                )));
                g
            } else {
                PanelGroup::new(Box::new(termide_panel_outline::OutlinePanel::new(
                    *self.state.theme,
                )))
            };
            g3.width = Some(40);

            self.layout_manager.panel_groups.push(g1);
            self.layout_manager.panel_groups.push(g2);
            self.layout_manager.panel_groups.push(g3);
            self.layout_manager.focus = 0;
        }

        self.state.needs_watcher_registration = true;
    }

    /// Run the main application loop
    /// When input moves focus to a git panel, reload it so changes made
    /// outside the panel appear automatically (no manual Ctrl+R). Detected by
    /// comparing a (focus group, active panel name) signature across inputs.
    /// Every input also notes the panel used, for the text handed to agents.
    fn refresh_git_panel_on_focus_change(&mut self) {
        self.note_snippet_source();
        let sig = self
            .layout_manager
            .active_panel()
            .map(|p| (self.layout_manager.focus, p.name().to_string()));
        if sig == self.last_focus_sig {
            return;
        }
        self.last_focus_sig = sig.clone();
        if let Some((_, name)) = sig {
            if name == "git_status" || name == "git_diff" || name == "git_log" {
                if let Some(panel) = self.layout_manager.active_panel_mut() {
                    if panel.handle_command(PanelCommand::Reload).needs_redraw() {
                        self.state.needs_redraw = true;
                    }
                }
            }
        }
    }

    /// Run the event loop until the user quits, then shut down: save what
    /// quitting leaves and stop the debug session and the plugins. The
    /// shutdown runs however the loop ended — a quit, a termination signal
    /// (see [`crate::termination`]), an error or a panic, which are returned
    /// after it (a panic as [`crate::Panicked`]). Ended without a quit, nobody confirmed discarding anything, so every
    /// unsaved change is kept for the next start first, before the slower
    /// teardown: `termide --kill` allows a few seconds.
    pub fn run<B: Backend>(
        &mut self,
        terminal: &mut Terminal<B>,
        render_fn: impl Fn(&mut ratatui::Frame<'_>, &mut AppState, &mut LayoutManager),
    ) -> Result<()>
    where
        B::Error: Send + Sync + 'static,
    {
        termide_panel_terminal::shell_utils::discover_shells_early();
        let result = as_error(std::panic::catch_unwind(AssertUnwindSafe(|| {
            self.run_loop(terminal, &render_fn)
        })));
        let panicked = matches!(&result, Err(e) if e.is::<crate::Panicked>());
        crate::termination::loop_stopped();
        if let Some(signal) = crate::termination::ended_by() {
            log::warn!(
                "{} received: ending without asking, unsaved changes are kept",
                crate::termination::name(signal)
            );
        }
        if let Err(e) = &result {
            log::error!("The event loop failed: {e:?}");
        }
        // After a panic the panels may be in any state; whatever else fails,
        // the unsaved changes are written first.
        let quit = self.state.should_quit && !panicked;
        // A plugin that does not stop is waited for for seconds; the screen
        // says so rather than freezing on the last frame.
        // After a panic the screen is the shell's again.
        if self.plugins_running() && !panicked {
            let now = std::time::Instant::now();
            let started = now
                .checked_sub(crate::state::BUSY_SHOW_AFTER)
                .unwrap_or(now);
            self.state.busy_shown = crate::state::busy_text(
                [(termide_i18n::t().busy_stopping_plugins(), started)],
                now,
            );
            let _ = self.draw(terminal, &render_fn);
        }
        if panicked {
            let shut_down = std::panic::catch_unwind(AssertUnwindSafe(|| self.shut_down(quit)));
            if shut_down.is_err() {
                log::error!("The shutdown after the panic panicked too");
            }
        } else {
            self.shut_down(quit);
        }
        result
    }

    fn run_loop<B: Backend>(
        &mut self,
        terminal: &mut Terminal<B>,
        render_fn: impl Fn(&mut ratatui::Frame<'_>, &mut AppState, &mut LayoutManager),
    ) -> Result<()>
    where
        B::Error: Send + Sync + 'static,
    {
        // Initialize terminal dimensions
        let size = terminal.size()?;
        self.state.update_terminal_size(size.width, size.height);
        // Agent work resumed below may ask for an API key before the first
        // tick answers.
        api_keys::Broker::global().attach();
        self.load_reopenable_projects();
        if let Some(resume_agent_work) = self.restore_projects.take() {
            if self.state.reopenable_projects.is_empty() {
                log::info!("No projects of the last run to restore");
            } else {
                self.reopen_previous_projects(resume_agent_work);
            }
        }
        self.sync_open_projects();

        while !self.state.should_quit && crate::termination::received().is_none() {
            // Process events
            match self.event_handler.next()? {
                Event::Key(key) => {
                    self.state.last_activity = std::time::Instant::now();
                    self.event_handler.set_tick_rate(Duration::from_millis(
                        termide_config::constants::EVENT_HANDLER_INTERVAL_MS,
                    ));
                    self.handle_key_event(key)?;
                    self.refresh_git_panel_on_focus_change();
                    self.state.needs_redraw = true;
                }
                Event::Mouse(mouse) => {
                    let is_moved = matches!(mouse.kind, MouseEventKind::Moved);
                    // Mouse movement (hover) should not wake the app from idle,
                    // but the active terminal panel still needs to see it for
                    // mouse-tracking passthrough and Ctrl+hover visuals.
                    if !is_moved {
                        self.state.last_activity = std::time::Instant::now();
                        self.event_handler.set_tick_rate(Duration::from_millis(
                            termide_config::constants::EVENT_HANDLER_INTERVAL_MS,
                        ));
                    }
                    self.handle_mouse_event(mouse)?;
                    self.refresh_git_panel_on_focus_change();
                    if !is_moved {
                        self.state.needs_redraw = true;
                    }
                }
                Event::Resize(width, height) => {
                    // Update terminal dimensions in state
                    self.state.update_terminal_size(width, height);

                    // Redistribute group widths proportionally to the new terminal width
                    self.layout_manager
                        .redistribute_widths_proportionally(width);
                    self.state.needs_redraw = true;
                }
                Event::FocusLost => {
                    self.state.terminal.focused = false;
                    self.notify_active_panel_host_focus(false);
                    // Save the layout on focus loss (with debounce)
                    if self.state.should_save_layout() {
                        self.auto_save_layout();
                        self.state.update_last_layout_save();
                    }
                }
                Event::FocusGained => {
                    self.state.terminal.focused = true;
                    self.notify_active_panel_host_focus(true);
                    // Redraw on focus gain to refresh display
                    self.state.needs_redraw = true;
                }
                Event::Paste(text) => {
                    self.state.last_activity = std::time::Instant::now();
                    self.event_handler.set_tick_rate(Duration::from_millis(
                        termide_config::constants::EVENT_HANDLER_INTERVAL_MS,
                    ));
                    // A bracketed paste goes to the open modal, which keeps it
                    // from the panel beneath; with none open, to the active panel.
                    if !self.handle_modal_paste(&text) {
                        self.handle_paste_event(text)?;
                    }
                    self.state.needs_redraw = true;
                }
                Event::MouseScrollCoalesced { event, delta } => {
                    self.state.last_activity = std::time::Instant::now();
                    self.event_handler.set_tick_rate(Duration::from_millis(
                        termide_config::constants::EVENT_HANDLER_INTERVAL_MS,
                    ));
                    // Handle coalesced scroll events (batched for performance)
                    self.handle_coalesced_scroll(event, delta)?;
                    self.state.needs_redraw = true;
                }
                Event::Tick => {
                    // A client attaching to a detached instance raises a flag
                    // from a signal handler; this is where it is acted on.
                    // `clear()` is what makes the repaint whole: the new
                    // client's screen is blank, but ratatui still believes the
                    // previous frame is on it and would send only a diff.
                    #[cfg(unix)]
                    if termide_detach::take_reattach_request() {
                        self.handle_reattach();
                        let _ = terminal.clear();
                    }
                    self.poll_background()
                }
            }

            // Check and close panels that should auto-close
            self.check_auto_close_panels()?;

            // A question or report that arrived behind an open question gets
            // the screen once that question has been answered — waiting
            // questions first. Checked every turn, so it shows as soon as the
            // modal closes, whichever key closed it.
            if self.state.deliver_queued_modal() {
                self.state.needs_redraw = true;
            }

            // Render UI only when needed (reduces idle CPU from 24fps to near-zero)
            if self.state.needs_redraw {
                self.draw(terminal, &render_fn)?;
                self.state.needs_redraw = false;
            }
            self.answer_slow_vault_prompt();
        }
        Ok(())
    }

    /// Draw a frame, all of its output reaching the terminal at once: a new
    /// size clears the screen first, and laying out a long conversation at it
    /// would leave the screen blank meanwhile.
    fn draw<B: Backend>(
        &mut self,
        terminal: &mut Terminal<B>,
        render_fn: &impl Fn(&mut ratatui::Frame<'_>, &mut AppState, &mut LayoutManager),
    ) -> Result<()>
    where
        B::Error: Send + Sync + 'static,
    {
        let held = termide_core::HeldFrame::begin();
        terminal.draw(|frame| {
            render_fn(frame, &mut self.state, &mut self.layout_manager);
            // Keep the frame diff from emitting the spacer after a
            // VS16-widened emoji, which shifts the row on Ghostty.
            termide_core::mark_variation_selector_tails(frame.buffer_mut());
            // Graphics anchors are one column wide, whatever their symbol.
            termide_core::pin_graphics_anchor_width(frame.buffer_mut());
        })?;
        drop(held);
        terminal.backend_mut().flush()?;
        Ok(())
    }

    /// What every end of [`Self::run`] goes through; `quit` when the user
    /// quit, and was asked about unsaved changes then.
    fn shut_down(&mut self, quit: bool) {
        if quit {
            // Asked about their changes, the user quit all the same.
            self.discard_file_backups();
            self.auto_save_layout();
            self.save_parked_layouts();
        } else {
            self.keep_unsaved_changes();
        }
        self.sync_editor_breakpoints();
        termide_debug::breakpoints::flush();
        self.end_debug_session();
        self.shutdown_plugins();
        agent_panel::terminals::agent_terminals().release_all();
    }

    /// Per-tick background polling batch, run once for every `Event::Tick`.
    ///
    /// Keeps `run` as pure loop control: this drains terminal output and panel
    /// ticks, honours the scroll/drag fast-paths, then fans out to the watcher,
    /// operation-manager, git/command/fetch pollers and the always-on
    /// system-resource / LSP-completion / modal-spinner updates.
    fn poll_background(&mut self) {
        self.poll_debug_session();
        self.poll_plugins();
        self.serve_debug_tool();
        self.serve_lsp_check();
        self.flush_settings_save();
        self.back_up_unsaved_changes();
        self.poll_settings_model_fetch();
        if let Some(termide_modal::ActiveModal::Input(modal)) = self.state.active_modal.as_mut() {
            if modal.poll_suggestions() {
                self.state.needs_redraw = true;
            }
        }
        // Adaptive tick rate: slow down polling when idle
        if self.state.last_activity.elapsed()
            > Duration::from_millis(termide_config::constants::IDLE_THRESHOLD_MS)
        {
            self.event_handler.set_tick_rate(Duration::from_millis(
                termide_config::constants::IDLE_TICK_MS,
            ));
        }

        // Debounce scroll renders: consume pending flag and trigger redraw
        if self.state.pending_scroll_render {
            self.state.pending_scroll_render = false;
            self.state.needs_redraw = true;
        }

        // Detect active scrolling (within 100ms of last scroll event)
        // Skip heavy operations during scrolling to prevent UI lag
        let is_scrolling = self
            .state
            .last_mouse_scroll
            .map(|t| t.elapsed() < Duration::from_millis(100))
            .unwrap_or(false);

        let is_dragging = self.state.ui.drag.is_dragging();

        // Skip heavy operations during active scrolling or divider drag
        if !is_scrolling && !is_dragging {
            // Single combined loop: terminal output + panel tick + FM spinner
            let mut all_panel_events = Vec::new();
            let area_height = self.panel_area_height();
            // The panel the user is looking at, if the window has focus: its
            // requests for attention are already answered, and its cards read.
            let watched = self
                .state
                .terminal
                .focused
                .then(|| self.layout_manager.active_panel_position())
                .flatten();
            for (position, (panel, is_visible)) in self
                .layout_manager
                .iter_all_panels_with_visibility_mut(area_height)
                .enumerate()
            {
                // Terminal output check (always needed, even during idle)
                // PTY must be drained to avoid buffer deadlock
                if let Some(terminal) = panel.as_terminal_mut() {
                    if terminal.has_pending_output() {
                        self.state.needs_redraw = true;
                    }
                }

                // Always call tick() — stale panels drain async
                // results internally and return early
                let mut events = panel.tick();
                if watched == Some(position) {
                    events.retain(|event| {
                        !matches!(
                            event,
                            termide_core::PanelEvent::RequestAttention
                                | termide_core::PanelEvent::Announce(_)
                        )
                    });
                }
                if !events.is_empty() {
                    self.state.needs_redraw = true;
                    all_panel_events.extend(events);
                }

                if is_visible {
                    // A panel that became visible without taking focus — the
                    // column was resized, the fullscreen preset was left —
                    // catches up on what it skipped while collapsed. Cheap
                    // when nothing is stale: the panel answers `None`.
                    if panel
                        .handle_command(PanelCommand::RefreshIfStale)
                        .needs_redraw()
                    {
                        self.state.needs_redraw = true;
                    }

                    // FileManager-specific: only check VFS for visible panels
                    if let Some(fm) = panel.as_file_manager_mut() {
                        if fm.vfs_state().has_pending_operation() {
                            self.state.needs_redraw = true;
                        }
                    }
                }
            }
            // Process collected events
            if !all_panel_events.is_empty() {
                if let Err(e) = self.process_panel_events(all_panel_events) {
                    log::error!("Error processing panel events: {}", e);
                }
            }
            // The view shown over the layout, and the delegates' cards on
            // their way to the views following their tasks.
            if let Err(e) = self.tick_overlay() {
                log::error!("Error processing the overlay's events: {}", e);
            }
            self.route_delegate_cards();
            // The cards of the delegates carried on out of their own logs,
            // which have no panel of their own to show them.
            agent_panel::live::route_carried(self);
            // What agents ask of the other panels.
            self.serve_peers();
            // The delegates parked at a limit whose wait is over, or whose
            // panel has moved to another connection since.
            self.wake_parked_delegates();
            self.tick_parked_projects();
            self.vault_tick();
        } else {
            // During scrolling: only check terminal output (lightweight)
            for panel in self.layout_manager.iter_all_panels_mut() {
                if let Some(terminal) = panel.as_terminal_mut() {
                    if terminal.has_pending_output() {
                        self.state.needs_redraw = true;
                        break;
                    }
                }
            }
        }

        if !is_scrolling {
            // Check for modal requests from FileManager panels (e.g., VFS error modals)
            // This must happen after tick() processing to show connection error modals
            let modal_request = self
                .layout_manager
                .iter_all_panels_mut()
                .find_map(|panel| panel.take_modal_request());
            if let Some((action, modal)) = modal_request {
                if let Err(e) = self.handle_background_modal_request(action, modal) {
                    log::error!("Error handling modal request: {}", e);
                }
                self.state.needs_redraw = true;
            }

            // Check for pending upload operations from Editor panels (Ctrl+S remote saves)
            let pending_upload = self
                .layout_manager
                .iter_all_panels_mut()
                .find_map(|panel| panel.take_pending_upload());
            if let Some((temp_path, remote_path, vfs_manager)) = pending_upload {
                self.handle_pending_upload(temp_path, remote_path, vfs_manager);
                self.state.needs_redraw = true;
            }

            // Files the editors wrote: `didSave` to the language servers,
            // and the save event to the plugins that watch saves.
            self.announce_saves();

            // Check channel for directory size calculation results
            self.check_dir_size_update();
            self.check_file_git_update();

            // The usage window's counting of the session logs.
            self.poll_usage();

            // Register panel watchers only when needed (panel added/navigated)
            if self.state.needs_watcher_registration {
                self.register_panel_watchers();
                self.state.needs_watcher_registration = false;
            }

            // Drain any finished repository walks so the
            // inotify watches install non-blockingly. The
            // walk itself runs on a worker thread; this is
            // just the per-path `watcher.watch` call.
            if let Some(watcher) = self.state.watcher.as_mut() {
                if watcher.poll_pending() {
                    self.state.needs_redraw = true;
                }
            }

            // Poll unified watcher for git and filesystem events
            self.poll_watcher_events();

            // Single-pass: async git status, async dir reload, pending git diff
            self.check_background_panel_updates();

            // Deliver a completed viewer URL fetch (Ctrl+G with a URL)
            self.check_view_fetch();

            // Check background git operation result (push/pull)
            self.check_git_operation_result();
            self.check_git_jobs();
            self.poll_tasks();

            // Check background command operation result (.report. commands)
            self.check_command_operation_result();
            self.check_bg_command_completion();
            self.start_pending_command_launches();

            // Poll unified operation manager for events (new system)
            self.poll_operation_manager();
            self.check_remote_move_deletes();
            self.check_remote_stats();
            self.check_destination_resolves();
            self.check_batch_size_scan();

            // Sync active operations data to the operations panel
            self.update_operations_panel();

            // Debounced outline sync for live editing (cheap: u64 compare only)
            self.check_outline_live_edit();

            // Apply pending outline navigation to editor
            self.apply_outline_navigation();

            // Check pending local batch operation (start after modal rendered)
            self.check_pending_batch_operation();
        }

        // Update system resource monitoring (CPU, RAM)
        // This is fast, always run it
        self.update_system_resources();

        self.state.expire_info(std::time::Instant::now());

        // Poll LSP completion responses for active editor
        // This is fast, always run it
        self.poll_lsp_completion();

        // Update spinner in all modals that support animation
        // This is fast, always run it
        self.update_modal_spinners();
    }

    /// Check and close panels that should auto-close
    fn check_auto_close_panels(&mut self) -> Result<()> {
        // An agent's terminal panel is a borrowed view of the agent's: when
        // its terminal is gone it comes down wherever it stands, not only
        // once it is the active one.
        if self.close_ended_agent_terminals() {
            self.auto_save_layout();
            return Ok(());
        }

        // Check if active panel should auto-close
        let should_close = {
            if let Some(panel) = self.layout_manager.active_panel_mut() {
                panel.should_auto_close()
            } else {
                false
            }
        };

        if should_close && self.layout_manager.can_close_active() {
            self.state.bell();
            // Calculate available width for panel groups
            let terminal_width = self.state.terminal.width;

            let _ = self.layout_manager.close_active_panel(terminal_width);
            self.auto_save_layout();
        }

        Ok(())
    }

    // ===== Panel downcast helpers =====
    // These helper methods reduce boilerplate for accessing specific panel types

    /// Get mutable reference to the active file manager panel (if any).
    fn active_file_manager_mut(&mut self) -> Option<&mut termide_panel_file_manager::FileManager> {
        let panel = self.layout_manager.active_panel_mut()?;
        panel.as_file_manager_mut()
    }

    /// Get reference to AppState
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Get reference to LayoutManager
    pub fn layout_manager(&self) -> &LayoutManager {
        &self.layout_manager
    }

    /// Find existing panel by name and focus on it
    /// Returns true if found and focused, false if not found
    fn find_and_focus_panel_by_name(&mut self, name: &str) -> bool {
        for (group_idx, group) in self.layout_manager.panel_groups.iter_mut().enumerate() {
            for (panel_idx, panel) in group.panels().iter().enumerate() {
                if panel.name() == name {
                    self.layout_manager.focus = group_idx;
                    group.set_expanded(panel_idx);
                    return true;
                }
            }
        }
        false
    }

    /// Find an editor with the given file path and focus it. Returns true if found.
    fn focus_editor_by_path(&mut self, path: &std::path::Path) -> bool {
        use crate::panel_ext::PanelExt;
        for (group_idx, group) in self.layout_manager.panel_groups.iter_mut().enumerate() {
            for (panel_idx, panel) in group.panels().iter().enumerate() {
                if let Some(editor) = panel.as_editor() {
                    if editor.file_path() == Some(path) {
                        self.layout_manager.focus = group_idx;
                        group.set_expanded(panel_idx);
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Show error as InfoModal; fall back to status bar if a modal is already active.
    pub(crate) fn show_error_modal(&mut self, message: String) {
        if self.state.has_modal() {
            self.state.set_error(message);
            return;
        }
        let lines = vec![(String::new(), message)];
        let modal = termide_modal::InfoModal::new(termide_i18n::t().modal_error_title(), lines);
        self.state.active_modal = Some(termide_modal::ActiveModal::Info(Box::new(modal)));
    }

    fn notify_active_panel_host_focus(&mut self, focused: bool) {
        if let Some(panel) = self.layout_manager.active_panel_mut() {
            if panel
                .handle_command(PanelCommand::SetHostFocus { focused })
                .needs_redraw()
            {
                self.state.needs_redraw = true;
            }
        }
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

// ============================================================================
// Core Trait Implementations
// ============================================================================

impl PanelProvider for App {
    fn active_panel(&self) -> Option<&dyn Panel> {
        self.layout_manager
            .active_panel()
            .map(|p| p.as_ref() as &dyn Panel)
    }

    fn active_panel_mut(&mut self) -> Option<&mut Box<dyn Panel>> {
        self.layout_manager.active_panel_mut()
    }

    fn active_panel_index(&self) -> Option<usize> {
        self.layout_manager.active_group_index()
    }

    fn panel_count(&self) -> usize {
        self.layout_manager.panel_count()
    }

    fn iter_panels_mut(&mut self) -> Box<dyn Iterator<Item = &mut Box<dyn Panel>> + '_> {
        Box::new(self.layout_manager.iter_all_panels_mut())
    }
}

impl StateManager for App {
    fn ui(&self) -> &UiState {
        &self.state.ui
    }

    fn ui_mut(&mut self) -> &mut UiState {
        &mut self.state.ui
    }

    fn set_info(&mut self, msg: String) {
        self.state.set_info(msg);
    }

    fn set_error(&mut self, msg: String) {
        self.state.set_error(msg);
    }

    fn clear_status(&mut self) {
        self.state.clear_status();
    }

    fn needs_redraw(&self) -> bool {
        self.state.needs_redraw
    }

    fn set_redraw(&mut self, value: bool) {
        self.state.needs_redraw = value;
    }
}

impl ModalManager for App {
    fn active_modal(&self) -> Option<&CoreActiveModal> {
        self.state.active_modal.as_ref()
    }

    fn active_modal_mut(&mut self) -> Option<&mut CoreActiveModal> {
        self.state.active_modal.as_mut()
    }

    fn open_modal(&mut self, modal: CoreActiveModal, action: Option<CorePendingAction>) {
        self.state.active_modal = Some(modal);
        self.state.pending_action = action;
    }

    fn close_modal(&mut self) {
        self.state.close_modal();
    }

    fn take_pending_action(&mut self) -> Option<CorePendingAction> {
        self.state.pending_action.take()
    }
}

impl LayoutController for App {
    fn add_panel(&mut self, panel: Box<dyn Panel>) {
        // Use the main add_panel method which handles git operation state notification
        App::add_panel(self, panel);
    }

    fn close_active(&mut self) -> Result<()> {
        let terminal_width = self.state.terminal.width;
        self.layout_manager.close_active_panel(terminal_width)
    }

    fn next_group(&mut self) {
        self.layout_manager.next_group();
    }

    fn prev_group(&mut self) {
        self.layout_manager.prev_group();
    }

    fn next_in_group(&mut self) {
        self.layout_manager.next_panel_in_group();
    }

    fn prev_in_group(&mut self) {
        self.layout_manager.prev_panel_in_group();
    }

    fn set_focus(&mut self, index: usize) {
        self.layout_manager.set_focus(index);
    }
}

/// Where a command-line path the text editor cannot load goes, as the file
/// manager's edit action sends it: an image to the image viewer, an SQLite
/// file to the database viewer, any other binary file to the hex editor.
/// `None` for a file the editor opens or creates.
fn cli_open_event(path: &std::path::Path) -> Option<termide_core::PanelEvent> {
    use termide_core::PanelEvent;
    // A missing file is created in the editor, whatever its extension.
    if !path.is_file() {
        return None;
    }
    let name = path.file_name()?.to_string_lossy();
    if termide_panel_file_manager::is_raster_image(&name) {
        Some(PanelEvent::PreviewMedia(path.to_path_buf()))
    } else if termide_panel_file_manager::is_database_file(&name) {
        Some(PanelEvent::ViewDatabase(path.to_path_buf()))
    } else if termide_core::util::is_binary_file(path) {
        Some(PanelEvent::EditBinary(path.to_path_buf()))
    } else {
        None
    }
}

/// The event loop's result, a panic in it turned into [`crate::Panicked`]:
/// the panic itself went to stderr and the journal through the panic hook.
fn as_error(result: std::thread::Result<Result<()>>) -> Result<()> {
    result.unwrap_or_else(|panic| {
        let message = panic
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Err(crate::Panicked(message).into())
    })
}

#[cfg(test)]
mod panic_tests {
    use super::*;

    #[test]
    fn a_panic_of_the_loop_ends_as_an_error() {
        let ended = as_error(std::panic::catch_unwind(|| panic!("index {}", 7)));
        let error = ended.unwrap_err();
        assert!(error.is::<crate::Panicked>());
        assert!(error.to_string().contains("index 7"), "{error}");

        assert!(as_error(Ok(Ok(()))).is_ok());
        let failed = as_error(Ok(Err(anyhow::anyhow!("no terminal"))));
        assert!(!failed.unwrap_err().is::<crate::Panicked>());
    }
}

#[cfg(test)]
mod cli_open_tests {
    use super::cli_open_event;
    use termide_core::PanelEvent;

    #[test]
    fn command_line_paths_open_where_the_editor_cannot() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let image = write("chart.png", b"\x89PNG\r\n\x1a\n\0\0");
        let database = write("inventory.db", b"SQLite format 3\0");
        let binary = write("label.bin", b"\x01\x00\x02");
        let text = write("notes.md", b"# notes\n");
        let commit = write("COMMIT_EDITMSG", b"fix: things\n");

        assert!(matches!(cli_open_event(&image), Some(PanelEvent::PreviewMedia(p)) if p == image));
        assert!(
            matches!(cli_open_event(&database), Some(PanelEvent::ViewDatabase(p)) if p == database)
        );
        assert!(matches!(cli_open_event(&binary), Some(PanelEvent::EditBinary(p)) if p == binary));
        assert!(
            cli_open_event(&text).is_none(),
            "markdown is edited, not previewed"
        );
        assert!(cli_open_event(&commit).is_none());
        assert!(
            cli_open_event(&dir.path().join("new.db")).is_none(),
            "a missing file is created in the editor"
        );
    }
}
