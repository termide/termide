//! Debug launches: a debug adapter driven over DAP, shown in the debug
//! panel, or a command-line debugger started in a terminal panel — either
//! with the breakpoints of the project's files set.
//!
//! What to debug comes from the commands with a `debugger` in
//! `commands.toml`, or — for a Python or Go file — from the file alone.

use std::path::{Path, PathBuf};

use anyhow::Result;
use termide_config::commands::{CommandItem, CommandsRegistry};
use termide_config::DebuggerSettings;
use termide_debug::dap::{self, Adapter, Console, LaunchSpec, Session};
use termide_debug::{breakpoints, execution, Breakpoint, Debugger, Launch};

use super::App;
use crate::PanelExt;

/// How the shell a debugger's terminal panel runs reads a command line,
/// so a launch line and the paths in it are written for that shell.
pub(super) fn shell_quoting() -> termide_config::Quoting {
    static QUOTING: std::sync::OnceLock<termide_config::Quoting> = std::sync::OnceLock::new();
    *QUOTING.get_or_init(|| {
        use termide_panel_terminal::shell_utils::{detect_shell, ShellKind};
        ShellKind::from_shell_path(&detect_shell()).quoting()
    })
}

/// One entry of the debug launch list.
#[derive(Debug, Clone)]
pub(super) enum DebugChoice {
    /// A command with a `debugger`.
    Command(CommandItem),
    /// The launch a file needs no configuration for, under a command-line
    /// debugger in a terminal; `label` names it in the list.
    File {
        launch: Launch,
        cwd: PathBuf,
        label: String,
    },
    /// A file debugged over DAP without configuration.
    Dap(LaunchSpec),
}

impl App {
    /// Start debugging: the only launch there is, or a list to choose from.
    /// `file` is the file the request came from.
    pub(in crate::app) fn start_debug(&mut self, file: Option<PathBuf>) -> Result<()> {
        // While a session is active the key never starts another: it resumes
        // a stopped program, and says why it does nothing otherwise.
        {
            let mut slot = self.debug_session.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(session) = slot.as_mut() {
                match key_in_session(session) {
                    SessionKey::Start => {}
                    SessionKey::Continue => {
                        session.continue_();
                        self.state.needs_redraw = true;
                        return Ok(());
                    }
                    SessionKey::Busy => {
                        self.state
                            .set_info(termide_i18n::t().debug_session_running().to_string());
                        self.state.needs_redraw = true;
                        return Ok(());
                    }
                }
            }
        }
        // Read the files afresh, as the Commands menu does when it opens.
        let registry = CommandsRegistry::load_merged(Some(&self.project_root)).unwrap_or_default();
        let choices: Vec<DebugChoice> = registry
            .debug_commands()
            .into_iter()
            .cloned()
            .map(DebugChoice::Command)
            .collect();
        let Some(file) = file else {
            return self.offer_debug_choices(choices, None, None);
        };
        // Working out the file's launches looks for adapters and asks cargo,
        // which waits on a build's lock: on a worker, named meanwhile. A
        // second press while it works is dropped.
        let probe = self.launch_probe();
        let probed = file.clone();
        self.spawn_task(
            Some("debug-launch"),
            termide_i18n::t().busy_preparing_debug(),
            move || probe.file_launches(&probed),
            move |app, launches| {
                if let Err(e) = app.offer_debug_choices(choices, Some(launches), Some(file)) {
                    log::error!("[debug] {e:#}");
                }
            },
        );
        Ok(())
    }

    /// Start the only launch there is among `choices` and the launches
    /// worked out for `file`, or open the list to choose from.
    fn offer_debug_choices(
        &mut self,
        mut choices: Vec<DebugChoice>,
        launches: Option<Result<Vec<DebugChoice>, String>>,
        file: Option<PathBuf>,
    ) -> Result<()> {
        let mut missing = None;
        match launches {
            Some(Ok(launches)) => choices.extend(launches),
            Some(Err(why)) => missing = Some(why),
            None => {}
        }
        // Worked out while the user went on: a window opened meanwhile keeps
        // the screen, and the launch is asked for again.
        if self.state.active_modal.is_some() {
            return Ok(());
        }

        let t = termide_i18n::t();
        match choices.len() {
            // Nothing to launch: say what is missing, or let the user set
            // the launch up.
            0 => {
                match missing {
                    Some(why) => self.show_debug_message(why),
                    None => self.open_debug_setup(file.as_deref()),
                }
                Ok(())
            }
            1 => self.run_debug_choice(choices.remove(0)),
            _ => {
                let labels = choices.iter().map(choice_label).collect();
                let modal = termide_modal::SelectModal::single(t.debug_select_title(), "", labels);
                self.debug_choices = Some(choices);
                self.state.set_pending_action(
                    termide_state::PendingAction::ChooseDebugLaunch,
                    crate::state::ActiveModal::Select(Box::new(modal)),
                );
                Ok(())
            }
        }
    }

    /// What works out launches from the debug settings, apart from the
    /// app: it looks for adapters and asks cargo, so it can run on a worker.
    pub(in crate::app) fn launch_probe(&self) -> LaunchProbe {
        LaunchProbe {
            debug: self.state.config.debug.clone(),
            project_root: self.project_root.clone(),
        }
    }

    /// The settings of debugger `name` (`[debug.debuggers.<name>]`).
    pub(in crate::app) fn debugger_settings(&self, name: &str) -> DebuggerSettings {
        self.state.config.debug.debugger(name)
    }

    /// Whether `adapter` can be started as the settings say.
    pub(in crate::app) fn adapter_installed(&self, adapter: Adapter) -> bool {
        self.launch_probe().adapter_installed(adapter)
    }

    /// A launch under a command-line debugger with its settings applied.
    fn terminal_launch(
        &self,
        debugger: Debugger,
        target: String,
        build: Option<String>,
        extra_args: &[String],
    ) -> Launch {
        self.launch_probe()
            .terminal_launch(debugger, target, build, extra_args)
    }

    /// Where a debug adapter runs the program when the launch does not say.
    fn default_console(&self) -> Console {
        self.launch_probe().default_console()
    }

    /// The debugger a Rust file gets without a command.
    pub(in crate::app) fn native_debugger(&self) -> Option<NativeDebugger> {
        self.launch_probe().native_debugger()
    }

    /// What debugging `file` needs no command for; see
    /// [`LaunchProbe::file_launches`].
    pub(in crate::app) fn file_launches(&self, file: &Path) -> Result<Vec<DebugChoice>, String> {
        self.launch_probe().file_launches(file)
    }

    /// A message about debugging, in a modal: the user asked for something
    /// and has to learn why it did not happen.
    pub(in crate::app) fn show_debug_message(&mut self, message: String) {
        let t = termide_i18n::t();
        let modal =
            termide_modal::InfoModal::new(t.debug_select_title(), vec![(String::new(), message)]);
        self.state
            .show_message_modal(crate::state::ActiveModal::Info(Box::new(modal)));
        self.state.needs_redraw = true;
    }

    /// Run the last launch through a debug adapter again — its build first,
    /// with the parameters it was given — ending the session if it still
    /// runs.
    pub(in crate::app) fn restart_debug(&mut self) {
        if let Some(spec) = self.debug_last_launch.clone() {
            self.launch_dap(spec, true);
        }
    }

    /// The launch picked from the list `start_debug` opened.
    pub(in crate::app) fn handle_debug_choice(
        &mut self,
        value: termide_modal::ModalOutput,
    ) -> Result<()> {
        let Some(choices) = self.debug_choices.take() else {
            return Ok(());
        };
        match picked_choice(&value, choices) {
            Some(choice) => self.run_debug_choice(choice),
            None => Ok(()),
        }
    }

    fn run_debug_choice(&mut self, choice: DebugChoice) -> Result<()> {
        match choice {
            // Through the usual entry, so its parameters are asked for first.
            DebugChoice::Command(command) => self.start_command(command),
            DebugChoice::File { launch, cwd, .. } => self.launch_debugger(&launch, cwd, &[]),
            DebugChoice::Dap(spec) => {
                self.launch_dap(spec, true);
                Ok(())
            }
        }
    }

    /// Run a command that has a `debugger`: its command line is the program
    /// to debug. It runs in the project root, where a path such as
    /// `target/debug/app` is meant from, whichever panel is focused.
    pub(in crate::app) fn run_debug_command(
        &mut self,
        command: &CommandItem,
        env: &[(String, String)],
    ) -> Result<()> {
        let name = command.debugger().unwrap_or_default();
        if Adapter::parse(name).is_some() {
            match self.dap_spec(command, env) {
                Ok(spec) => self.launch_dap(spec, true),
                Err(message) => self.show_error_modal(message),
            }
            return Ok(());
        }
        let Some(debugger) = Debugger::parse(name) else {
            self.show_error_modal(termide_i18n::t().debug_unknown_debugger_fmt(name));
            return Ok(());
        };
        let launch = self.terminal_launch(
            debugger,
            command.command.clone().unwrap_or_default(),
            command.metadata.as_ref().and_then(|m| m.build.clone()),
            command.debugger_args(),
        );
        let cwd = self.debug_command_cwd(command);
        self.launch_debugger(&launch, cwd, env)
    }

    /// Where a debug command runs: the project root unless its `cwd` says
    /// `panel` — for a project command, where its linked `commands.toml`
    /// really lives, as a shell command with `cwd = "project"` runs.
    pub(in crate::app) fn debug_command_cwd(&self, command: &CommandItem) -> PathBuf {
        use termide_config::commands::CommandCwd;
        match command.metadata.as_ref().and_then(|m| m.cwd) {
            Some(CommandCwd::Panel) => self.get_focused_panel_cwd(),
            _ if command.is_project => {
                termide_config::commands::project_commands_root(&self.project_root)
            }
            _ => self.project_root.clone(),
        }
    }

    /// Open a terminal in `cwd` running `launch` with the project's
    /// breakpoints set.
    fn launch_debugger(
        &mut self,
        launch: &Launch,
        cwd: PathBuf,
        env: &[(String, String)],
    ) -> Result<()> {
        use termide_panel_terminal::Terminal;

        self.sync_editor_breakpoints();
        breakpoints::flush();
        let set = project_breakpoints(&breakpoints::store().all(), &self.project_root);
        let script_dir = std::env::temp_dir().join("termide-debug");
        let line = match launch.command_line(&set, &script_dir, shell_quoting()) {
            Ok(line) => line,
            Err(e) => {
                self.show_error_modal(termide_i18n::t().command_run_failed_fmt(&format!("{e:#}")));
                return Ok(());
            }
        };
        log::info!(
            "Debugging with {} ({} breakpoints) in {:?}: {}",
            launch.debugger.as_str(),
            set.len(),
            cwd,
            line
        );

        let term_height = self.state.terminal.height.saturating_sub(3);
        let term_width = self.state.terminal.width.saturating_sub(2);
        match Terminal::new_with_cwd_env(term_height, term_width, Some(cwd), env) {
            Ok(mut terminal) => {
                if let Err(e) = terminal.send_command(&line) {
                    log::error!("Failed to start the debugger in its terminal: {e}");
                    self.show_error_modal(
                        termide_i18n::t().command_run_failed_fmt(&format!("{e:#}")),
                    );
                    return Ok(());
                }
                self.add_panel(Box::new(terminal));
                self.auto_save_layout();
            }
            Err(e) => {
                log::error!("Failed to create a terminal for the debugger: {e}");
                self.show_error_modal(termide_i18n::t().command_run_failed_fmt(&e.to_string()));
            }
        }
        Ok(())
    }

    /// The DAP launch of `command`, whose `debugger` is a debug adapter: its
    /// command line is the program and its arguments, run in the project root.
    pub(in crate::app) fn dap_spec(
        &self,
        command: &CommandItem,
        env: &[(String, String)],
    ) -> Result<LaunchSpec, String> {
        let name = command.debugger().unwrap_or_default();
        let adapter = Adapter::parse(name)
            .ok_or_else(|| termide_i18n::t().debug_unknown_debugger_fmt(name))?;
        let text = command.command.clone().unwrap_or_default();
        let (program, args) = dap::split_words(&text)
            .and_then(|words| words.split_first().map(|(p, a)| (p.clone(), a.to_vec())))
            .ok_or_else(|| termide_i18n::t().command_run_failed_fmt(&text))?;
        let label = command
            .metadata
            .as_ref()
            .and_then(|m| m.display_name.clone())
            .unwrap_or_else(|| command.name.clone());
        let console = command
            .metadata
            .as_ref()
            .and_then(|m| m.console.as_deref())
            .and_then(|name| {
                Console::parse(name).or_else(|| {
                    log::warn!(
                        "commands.toml: `console` {name:?} of `{}` is neither terminal \
                         nor panel; using [debug] console",
                        command.name
                    );
                    None
                })
            })
            .unwrap_or_else(|| self.default_console());
        Ok(LaunchSpec {
            adapter,
            debugger_settings: self.debugger_settings(adapter.as_str()),
            adapter_args: command.debugger_args().to_vec(),
            program,
            args,
            cwd: self.debug_command_cwd(command),
            build: command.metadata.as_ref().and_then(|m| m.build.clone()),
            env: env.to_vec(),
            label,
            console,
            tty: None,
        })
    }

    /// Start a DAP session in the debug panel, ending the one before. The
    /// panel takes the focus when `focus` (the user started it), and opens
    /// beside the others otherwise (an agent did).
    pub(in crate::app) fn launch_dap(&mut self, mut spec: LaunchSpec, focus: bool) {
        self.debug_last_launch = Some(spec.clone());
        self.sync_editor_breakpoints();
        breakpoints::flush();
        let (set, version) = {
            let store = breakpoints::store();
            (
                project_breakpoints(&store.all(), &self.project_root),
                store.version(),
            )
        };
        log::info!(
            "Debugging {} with {} ({} breakpoints) in {:?}",
            spec.program,
            spec.adapter.as_str(),
            set.len(),
            spec.cwd
        );
        self.end_debug_session();
        if !spec.adapter.supports_terminal() {
            spec.console = Console::Panel;
        }
        // lldb-dap is handed a terminal of termide's to point the program at;
        // the other adapters ask for one when they launch it.
        if spec.console == Console::Terminal && !spec.adapter.asks_for_terminal() {
            spec.tty = self.open_debug_terminal(&spec.label);
            if spec.tty.is_none() {
                spec.console = Console::Panel;
            }
        }
        // It starts once direnv has given the environment of its directory.
        let mut session = Session::waiting(spec, set);
        begin_with_direnv(&mut session);
        *self.debug_session.lock().unwrap_or_else(|e| e.into_inner()) = Some(session);
        self.debug_breakpoints_version = version;
        self.debug_revealed = None;

        let open = if focus {
            self.layout_manager
                .focus_panel_where(|p| p.name() == "debug")
        } else {
            self.layout_manager
                .iter_all_panels_mut()
                .any(|p| p.name() == "debug")
        };
        if !open {
            let panel = Box::new(termide_panel_debug::DebugPanel::new(
                self.debug_session.clone(),
            ));
            if focus {
                self.add_panel(panel);
            } else {
                self.add_panel_without_focus(panel);
            }
        }
        self.state.needs_redraw = true;
    }

    /// A terminal panel whose device a program can be pointed at, opened
    /// beside the others; `None` where there is no such device.
    fn open_debug_terminal(&mut self, label: &str) -> Option<PathBuf> {
        #[cfg(unix)]
        {
            use termide_panel_terminal::Terminal;
            let rows = self.state.terminal.height.saturating_sub(3);
            let cols = self.state.terminal.width.saturating_sub(2);
            match Terminal::new_for_device(rows, cols, label) {
                Ok((terminal, device)) => {
                    self.debug_terminal_pid = terminal.child_pid();
                    self.add_panel_without_focus(Box::new(terminal));
                    Some(device)
                }
                Err(e) => {
                    log::warn!("Debug: no terminal for the program: {e}");
                    None
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = label;
            None
        }
    }

    /// Start the program an adapter asked to have run in a terminal, in a
    /// terminal panel beside the others, and tell the adapter its pid.
    fn start_requested_terminal(&mut self, request: dap::TerminalRequest) {
        use termide_panel_terminal::Terminal;
        let rows = self.state.terminal.height.saturating_sub(3);
        let cols = self.state.terminal.width.saturating_sub(2);
        // The launch's environment, which an adapter need not hand on in its
        // request, under what the request sets.
        let env: Vec<(String, String)> = self
            .debug_session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|session| session.spec().env.clone())
            .unwrap_or_default()
            .into_iter()
            .chain(request.env.iter().cloned())
            .collect();
        let pid = match Terminal::new_with_program(
            rows,
            cols,
            &request.args,
            request.cwd.clone(),
            &env,
        ) {
            Ok(terminal) => {
                let pid = terminal.child_pid();
                self.add_panel_without_focus(Box::new(terminal));
                pid.ok_or_else(|| "the program has no process id".to_string())
            }
            Err(e) => Err(format!("cannot start the program in a terminal: {e}")),
        };
        if let Some(session) = self
            .debug_session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            session.answer_terminal(&request, pid);
        }
        self.state.needs_redraw = true;
    }

    /// End what holds the terminal termide gave the program (lldb-dap), so
    /// the panel shows that the session is over.
    fn release_debug_terminal(&mut self) {
        let Some(pid) = self.debug_terminal_pid.take() else {
            return;
        };
        for panel in self.all_editor_panels_mut() {
            if let Some(terminal) = panel.downcast_mut::<termide_panel_terminal::Terminal>() {
                if terminal.child_pid() == Some(pid) {
                    termide_core::Panel::kill_processes(terminal);
                }
            }
        }
    }

    /// End the running session, ending its program.
    pub(in crate::app) fn end_debug_session(&mut self) {
        self.release_debug_terminal();
        if let Some(mut old) = self
            .debug_session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            old.stop();
        }
        let unverified = execution::set_unverified(Vec::new());
        if execution::set(None) || unverified {
            self.state.needs_redraw = true;
        }
    }

    /// Apply what the adapter sent, pass breakpoint changes on, and show
    /// where the program stopped. Called every tick.
    pub(in crate::app) fn poll_debug_session(&mut self) {
        let (changed, point, active, terminal) = {
            let mut slot = self.debug_session.lock().unwrap_or_else(|e| e.into_inner());
            let Some(session) = slot.as_mut() else {
                return;
            };
            let mut changed = session.poll();
            if session.is_waiting() {
                changed |= begin_with_direnv(session);
            }
            let terminal = session.take_terminal_request();
            if session.is_active() {
                let store = breakpoints::store();
                if store.version() != self.debug_breakpoints_version {
                    self.debug_breakpoints_version = store.version();
                    let set = project_breakpoints(&store.all(), &self.project_root);
                    drop(store);
                    session.update_breakpoints(&set);
                    changed = true;
                }
            }
            let point = session.execution_point().filter(|(path, _)| path.is_file());
            changed |= execution::set_unverified(session.unverified_breakpoints());
            (changed, point, session.is_active(), terminal)
        };
        if let Some(request) = terminal {
            self.start_requested_terminal(request);
        }
        if execution::set(point.clone()) || changed {
            self.state.needs_redraw = true;
        }
        if point.is_some() && point != self.debug_revealed {
            if let Some((path, line)) = point.clone() {
                self.reveal_execution_point(&path, line);
            }
            self.debug_revealed = point;
        } else if point.is_none() {
            self.debug_revealed = None;
        }
        if !active {
            self.debug_revealed = None;
            self.release_debug_terminal();
        }
    }

    /// Show `line` (1-based) of `path` in an editor without taking the focus
    /// from the debug panel: the editor that has the file, or a new one.
    fn reveal_execution_point(&mut self, path: &Path, line: usize) {
        let canonical = dunce::canonicalize(path).ok();
        for panel in self.layout_manager.iter_all_panels_mut() {
            if let Some(editor) = panel.as_editor_mut() {
                let same = editor.file_path().is_some_and(|p| {
                    p == path || canonical.is_some() && dunce::canonicalize(p).ok() == canonical
                });
                if same {
                    editor.reveal_line(line.saturating_sub(1));
                    return;
                }
            }
        }
        match termide_panel_editor::Editor::open_file_with_config(
            path.to_path_buf(),
            self.state.editor_config(),
        ) {
            Ok(mut editor) => {
                editor.reveal_line(line.saturating_sub(1));
                if let Some(ref mut lsp_manager) = self.state.lsp_manager {
                    editor.init_lsp(lsp_manager);
                }
                self.add_panel_without_focus(Box::new(editor));
            }
            Err(e) => log::warn!("Debug: cannot open {}: {e}", path.display()),
        }
    }

    /// Remove every breakpoint, from the store and from open editors.
    pub(in crate::app) fn clear_breakpoints(&mut self) {
        breakpoints::store().clear();
        breakpoints::flush();
        for panel in self.all_editor_panels_mut() {
            if let Some(editor) = panel.as_editor_mut() {
                editor.reload_breakpoints();
            }
        }
        self.state
            .set_info(termide_i18n::t().debug_breakpoints_cleared().to_string());
        self.state.needs_redraw = true;
    }

    /// Write the breakpoints of every open editor to the store: an edit made
    /// by the app (a rename across files) moves them without the editor
    /// seeing input.
    pub(in crate::app) fn sync_editor_breakpoints(&mut self) {
        for panel in self.all_editor_panels_mut() {
            if let Some(editor) = panel.as_editor_mut() {
                editor.sync_breakpoints();
            }
        }
    }

    /// The panels of the current project and of the projects parked in the
    /// background.
    fn all_editor_panels_mut(&mut self) -> Vec<&mut Box<dyn termide_core::Panel>> {
        let mut panels: Vec<_> = self.layout_manager.iter_all_panels_mut().collect();
        for (_, parked) in self.open_projects.parked_mut() {
            panels.extend(parked.panels_mut());
        }
        panels
    }
}

/// Begin `session` with the variables direnv sets for its directory, once
/// direnv has answered; whether it began. Variables direnv would unset stay:
/// the program and its adapter get termide's environment under them.
fn begin_with_direnv(session: &mut Session) -> bool {
    use super::menu_actions::direnv;
    match direnv::lookup(&session.spec().cwd) {
        direnv::Lookup::Ready(env) => {
            let mut env: Vec<(String, String)> = env
                .into_iter()
                .flatten()
                .filter_map(|(name, value)| value.map(|v| (name, v)))
                .collect();
            env.sort();
            session.begin(env);
            true
        }
        direnv::Lookup::Pending => false,
    }
}

fn file_label(file: &Path) -> String {
    file.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn choice_label(choice: &DebugChoice) -> String {
    match choice {
        DebugChoice::Dap(spec) => {
            termide_i18n::t().debug_current_file_fmt(&spec.label, spec.adapter.as_str())
        }
        DebugChoice::Command(command) => command
            .metadata
            .as_ref()
            .and_then(|m| m.display_name.clone())
            .unwrap_or_else(|| command.name.clone()),
        DebugChoice::File { label, .. } => label.clone(),
    }
}

/// What `start_debug` (F5) does with the session there is.
#[derive(Debug, PartialEq, Eq)]
enum SessionKey {
    /// It is over: start another.
    Start,
    /// It is stopped: continue it.
    Continue,
    /// It builds, starts or runs: there is nothing to continue, and starting
    /// another would end it unasked.
    Busy,
}

fn key_in_session(session: &Session) -> SessionKey {
    if !session.is_active() {
        SessionKey::Start
    } else if session.is_stopped() {
        SessionKey::Continue
    } else {
        SessionKey::Busy
    }
}

/// The debugger a Rust file gets without a command (`[debug] native`).
#[derive(Debug, Clone, Copy)]
pub(super) enum NativeDebugger {
    Adapter(Adapter),
    Terminal(Debugger),
}

/// The breakpoints in files under `root`: others belong to other projects,
/// and a debugger would only report them as unresolved. Paths are resolved
/// through symlinks where they exist, as the running program names its
/// files that way (on macOS `/var` is `/private/var`, and pdb then misses a
/// breakpoint set by the other name).
fn project_breakpoints(all: &[Breakpoint], root: &Path) -> Vec<Breakpoint> {
    let canonical_root = dunce::canonicalize(root).ok();
    all.iter()
        .filter_map(|b| {
            let canonical = dunce::canonicalize(&b.path).ok();
            let inside = b.path.starts_with(root)
                || canonical
                    .as_deref()
                    .zip(canonical_root.as_deref())
                    .is_some_and(|(path, root)| path.starts_with(root));
            inside.then(|| Breakpoint {
                path: canonical.unwrap_or_else(|| b.path.clone()),
                line: b.line,
            })
        })
        .collect()
}

/// The launch the list's answer names. A `SelectModal` answers with the
/// picked indices (`Vec<usize>`), one here; anything else picks nothing.
fn picked_choice<T>(value: &termide_modal::ModalOutput, choices: Vec<T>) -> Option<T> {
    let index = value.get::<Vec<usize>>()?.first().copied()?;
    choices.into_iter().nth(index)
}

/// The debug settings and the project root, which is all working out a
/// launch needs: owned, so it runs on a worker while the interface stays
/// live — it looks for adapters (`xcrun`, a Python import) and asks cargo,
/// which may wait on a build's lock.
#[derive(Debug, Clone)]
pub(in crate::app) struct LaunchProbe {
    debug: termide_config::DebugSettings,
    project_root: PathBuf,
}

impl LaunchProbe {
    /// The settings of debugger `name` (`[debug.debuggers.<name>]`).
    pub(super) fn debugger_settings(&self, name: &str) -> DebuggerSettings {
        self.debug.debugger(name)
    }

    /// Whether `adapter` can be started as the settings say: its program is
    /// there (and for debugpy, its Python imports it).
    pub(super) fn adapter_installed(&self, adapter: Adapter) -> bool {
        let settings = self.debugger_settings(adapter.as_str());
        match adapter {
            Adapter::Debugpy => dap::debugpy_available_with(&settings),
            _ => adapter.command_with(&settings).is_some(),
        }
    }

    /// The program of a command-line debugger: the settings', or the usual
    /// one on `PATH`; `None` when it is not there.
    fn terminal_program(&self, debugger: Debugger) -> Option<PathBuf> {
        match self.debugger_settings(debugger.as_str()).command {
            Some(command) => dap::resolve_program(&command),
            None => dap::find_in_path(match debugger {
                Debugger::Pdb => "python3",
                other => other.as_str(),
            }),
        }
    }

    /// A launch under a command-line debugger with its settings applied:
    /// their program, their flags, then the launch's own `extra_args`.
    pub(super) fn terminal_launch(
        &self,
        debugger: Debugger,
        target: String,
        build: Option<String>,
        extra_args: &[String],
    ) -> Launch {
        let settings = self.debugger_settings(debugger.as_str());
        let mut debugger_args = settings.args.unwrap_or_default();
        debugger_args.extend_from_slice(extra_args);
        Launch {
            debugger,
            target,
            build,
            debugger_args,
            // Resolved, so a `~/…` path works though the shell gets it quoted.
            program: settings.command.map(|command| {
                dap::resolve_program(&command)
                    .map_or(command, |path| path.to_string_lossy().into_owned())
            }),
        }
    }

    /// Where a debug adapter runs the program when the launch does not say.
    pub(super) fn default_console(&self) -> Console {
        let name = &self.debug.console;
        Console::parse(name).unwrap_or_else(|| {
            log::warn!("[debug] console = {name:?} is neither terminal nor panel; using terminal");
            Console::default()
        })
    }

    /// The debugger a Rust file gets without a command: the first installed
    /// of `[debug] native`.
    pub(super) fn native_debugger(&self) -> Option<NativeDebugger> {
        self.debug.native.iter().find_map(|name| {
            match (Adapter::parse(name), Debugger::parse(name)) {
                (Some(adapter @ (Adapter::LldbDap | Adapter::GdbDap)), _) => self
                    .adapter_installed(adapter)
                    .then_some(NativeDebugger::Adapter(adapter)),
                (None, Some(d @ (Debugger::Lldb | Debugger::Gdb))) => self
                    .terminal_program(d)
                    .map(|_| NativeDebugger::Terminal(d)),
                _ => {
                    log::warn!(
                        "[debug] native: {name:?} is not a debugger for Rust \
                         (lldb-dap, gdb-dap, lldb, gdb)"
                    );
                    None
                }
            }
        })
    }

    /// What debugging `file` needs no command for: a Python script, a Go
    /// package or the binaries of a Cargo project, under a debug adapter in
    /// the debug panel when one is installed, under a command-line debugger
    /// in a terminal otherwise. Empty for other files; `Err` says what is
    /// missing for a file that could be debugged.
    pub(super) fn file_launches(&self, file: &Path) -> Result<Vec<DebugChoice>, String> {
        let t = termide_i18n::t();
        let is_rust = file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rs"));
        if is_rust {
            if termide_debug::cargo::manifest_for(file).is_none() {
                return Ok(Vec::new());
            }
            return self.cargo_launches(file);
        }
        let cwd = file
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.project_root.clone());
        let Some(found) = Launch::for_file(file, shell_quoting()) else {
            return Ok(Vec::new());
        };
        let terminal = self.terminal_launch(found.debugger, found.target, found.build, &[]);
        let adapter = match terminal.debugger {
            Debugger::Pdb if self.adapter_installed(Adapter::Debugpy) => Some(Adapter::Debugpy),
            Debugger::Dlv if self.adapter_installed(Adapter::Delve) => Some(Adapter::Delve),
            Debugger::Dlv if self.terminal_program(Debugger::Dlv).is_none() => {
                return Err(t.debug_no_delve().to_string());
            }
            _ => None,
        };
        Ok(vec![match adapter {
            Some(adapter) => {
                let program = match adapter {
                    Adapter::Delve => ".".to_string(),
                    _ => file.to_string_lossy().into_owned(),
                };
                DebugChoice::Dap(LaunchSpec {
                    adapter,
                    debugger_settings: self.debugger_settings(adapter.as_str()),
                    adapter_args: Vec::new(),
                    program,
                    args: Vec::new(),
                    cwd,
                    build: None,
                    env: Vec::new(),
                    label: file_label(file),
                    console: self.default_console(),
                    tty: None,
                })
            }
            None => DebugChoice::File {
                label: t.debug_current_file_fmt(&file_label(file), terminal.debugger.as_str()),
                launch: terminal,
                cwd,
            },
        }])
    }

    /// One launch per binary of the Cargo project `file` is in, built with
    /// cargo first and run in the workspace root.
    fn cargo_launches(&self, file: &Path) -> Result<Vec<DebugChoice>, String> {
        let t = termide_i18n::t();
        let debugger = self
            .native_debugger()
            .ok_or_else(|| t.debug_no_native_debugger().to_string())?;
        let bins = termide_debug::cargo::bins_for(file)
            .map_err(|e| t.debug_cargo_failed_fmt(&format!("{e:#}")))?;
        Ok(bins
            .into_iter()
            .map(|bin| {
                let cwd = bin.workspace_root.clone();
                let build = bin.build_command(&cwd, shell_quoting());
                let program = bin.program.to_string_lossy().into_owned();
                match debugger {
                    NativeDebugger::Adapter(adapter) => DebugChoice::Dap(LaunchSpec {
                        adapter,
                        debugger_settings: self.debugger_settings(adapter.as_str()),
                        adapter_args: Vec::new(),
                        program,
                        args: Vec::new(),
                        cwd,
                        build: Some(build),
                        env: Vec::new(),
                        label: bin.name,
                        console: self.default_console(),
                        tty: None,
                    }),
                    NativeDebugger::Terminal(debugger) => DebugChoice::File {
                        label: t.debug_current_file_fmt(&bin.name, debugger.as_str()),
                        launch: self.terminal_launch(
                            debugger,
                            termide_debug::shell_quote(&program, shell_quoting()),
                            Some(build),
                            &[],
                        ),
                        cwd,
                    },
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launch_picked_from_the_list_is_the_one_run() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use termide_core::KeyChord;
        use termide_modal::{ActiveModal, ModalResult, SelectModal};

        // The answer as the app gets it: through the `ModalOutput` every modal shares.
        let mut modal = ActiveModal::Select(Box::new(SelectModal::single(
            "Debug",
            "",
            vec!["Debug app".into(), "main.py under debugpy".into()],
        )));
        let press = |modal: &mut ActiveModal, code| {
            modal
                .handle_key_erased(KeyChord::identity(KeyEvent::new(code, KeyModifiers::NONE)))
                .unwrap()
        };
        assert!(press(&mut modal, KeyCode::Down).is_none());
        let Some(ModalResult::Confirmed(value)) = press(&mut modal, KeyCode::Enter) else {
            panic!("Enter should confirm the list");
        };
        assert_eq!(
            picked_choice(&value, vec!["app", "main.py"]),
            Some("main.py")
        );
        assert_eq!(
            picked_choice(&termide_modal::ModalPayload::wrap(7usize), vec!["app"]),
            None
        );
    }

    #[test]
    fn f5_continues_only_a_stopped_session() {
        let spec = LaunchSpec {
            adapter: Adapter::LldbDap,
            debugger_settings: Default::default(),
            adapter_args: Vec::new(),
            program: "app".into(),
            args: Vec::new(),
            cwd: "/p".into(),
            build: None,
            env: Vec::new(),
            label: "app".into(),
            console: Console::Panel,
            tty: None,
        };
        let mut session = Session::detached(spec);
        for (status, key) in [
            (dap::Status::Building, SessionKey::Busy),
            (dap::Status::Starting, SessionKey::Busy),
            (dap::Status::Running, SessionKey::Busy),
            (
                dap::Status::Stopped {
                    reason: "breakpoint".into(),
                    description: None,
                },
                SessionKey::Continue,
            ),
            (dap::Status::Ended, SessionKey::Start),
            (dap::Status::Exited { code: Some(0) }, SessionKey::Start),
        ] {
            session.status = status.clone();
            assert_eq!(key_in_session(&session), key, "{status:?}");
        }
    }

    #[test]
    fn only_the_projects_breakpoints_are_set() {
        let bp = |path: &str| Breakpoint {
            path: path.into(),
            line: 1,
        };
        let all = [bp("/work/app/src/main.rs"), bp("/work/other/lib.rs")];
        let set = project_breakpoints(&all, Path::new("/work/app"));
        assert_eq!(set, [bp("/work/app/src/main.rs")]);
    }
}
