//! Git Status Panel for termide.
//!
//! Provides a panel for managing git operations: staging, unstaging, commits, push/pull.

mod actions;
mod filter;
mod keyboard;
mod mouse;
mod props;
mod refresh;
mod rendering;
mod selection;
mod status_line;
pub mod tree;
mod types;

use refresh::GitStatusRefreshResult;
use types::FileTree;
pub use types::{Button, Section, Selection};

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crossterm::event::MouseEvent;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
    text::{Line, Span},
};

use termide_config::Config;
use termide_core::{
    CommandResult, HotkeyTable, Panel, PanelCommand, PanelEvent, PanelState, RenderContext,
    StatusSegment, ThemeColors, WidthPreference,
};
use termide_git::{self as git, RepoManager, StagedFile, UnstagedFile};
use termide_modal::ActiveModal;
use termide_state::PendingAction;
use termide_theme::Theme;
use termide_ui::IndexClickTracker;

/// Git Status Panel
pub struct GitStatusPanel {
    /// Repository manager
    repo_manager: RepoManager,
    /// Scrollbar drawn by the last render, for mouse thumb dragging.
    scrollbars: termide_core::ScrollBars,
    /// Branch checked out in the repository's main working copy
    branch: Option<String>,
    /// Available branches for current repo
    branches: Vec<String>,
    /// Branch the panel shows when it is not the main copy's — one checked
    /// out in a linked worktree, or one checked out nowhere
    viewed: Option<String>,
    /// Branches checked out in a linked worktree, with its directory
    worktrees: HashMap<String, PathBuf>,
    /// Ahead/behind counts
    ahead: usize,
    behind: usize,
    /// Unstaged files (modified + untracked)
    unstaged_files: Vec<UnstagedFile>,
    /// Staged files
    staged_files: Vec<StagedFile>,
    /// Current section
    current_section: Section,
    /// Cursor position as virtual line (0..total_virtual_lines, includes headers)
    cursor: usize,
    /// Selected button index
    selected_button: usize,
    /// Unified scroll offset for files area
    scroll_offset: usize,
    /// Cached viewport height for scroll calculations
    viewport_height: usize,
    /// Cached theme colors for rendering
    cached_theme: ThemeColors,
    /// Last render area (for mouse handling)
    last_area: Rect,
    /// Message for the app status bar and whether it is an error; `tick()`
    /// hands it over
    status_message: Option<(String, bool)>,
    /// Is repo dropdown expanded
    repo_dropdown_open: bool,
    /// Is branch dropdown expanded
    branch_dropdown_open: bool,
    /// Cursor position in open dropdown: a row of the repository tree (folders
    /// included) or, behind a filter, a match; a branch in the branch dropdown.
    dropdown_cursor: usize,
    /// Folders of the repository tree closed in the dropdown, kept while the
    /// panel lives; not saved.
    repo_folds: termide_git::RepoFolds,
    // Layout zones for mouse handling
    /// Selector row Y position
    selector_y: u16,
    /// Branch selector X position (for mouse click detection)
    branch_selector_x: u16,
    /// Files area (combined unstaged + staged)
    files_area: Rect,
    /// Buttons row Y position
    buttons_y: u16,
    /// Cached height of the buttons area (may span multiple rows)
    cached_buttons_height: u16,
    /// Repo dropdown area (for mouse click detection)
    repo_dropdown_area: Option<Rect>,
    /// Branch dropdown area (for mouse click detection)
    branch_dropdown_area: Option<Rect>,
    /// Scroll offset in dropdown, kept from frame to frame so the window moves
    /// only when the cursor leaves it
    dropdown_scroll: usize,
    /// Branch filter text (hidden filter row in dropdown)
    branch_filter: termide_ui::TextInput,
    /// Whether the branch filter row is visible (shown after first keystroke)
    show_branch_filter: bool,
    /// Repo filter text (hidden filter row in dropdown)
    repo_filter: termide_ui::TextInput,
    /// Whether the repo filter row is visible (shown after first keystroke)
    show_repo_filter: bool,
    /// Stash button area (for dropdown anchoring)
    stash_button_area: Option<Rect>,
    /// Click tracker for double-click detection in files area
    click_tracker: IndexClickTracker,
    /// Modal request (for file properties)
    modal_request: Option<(termide_state::PendingAction, termide_modal::ActiveModal)>,
    /// Loading indicator flag
    is_loading: bool,
    /// Whether git operation (push/pull) is in progress
    git_operation_in_progress: bool,
    /// Current git operation name ("push" or "pull")
    current_operation: Option<String>,
    /// Spinner animation frame for Pushing/Pulling buttons
    spinner_frame: usize,
    /// Initial paths passed to the panel (for git init when no repo found)
    initial_paths: Vec<PathBuf>,
    /// Cached vim_mode setting for keyboard handling
    vim_mode: bool,
    /// Whether the panel missed updates while collapsed or parked with its
    /// project, until a refresh started after the last of them lands.
    is_stale: bool,
    /// Watched root registered with the watcher (None = not yet registered)
    watched_root: Option<PathBuf>,
    /// Tree state for unstaged files (modified + untracked)
    unstaged: FileTree,
    /// Tree state for staged files
    staged: FileTree,
    /// Pending initial fetch to update ahead/behind counts
    pending_init_fetch: bool,
    /// Cached stash count (for button label)
    stash_count: usize,
    /// Hotkey table for configurable keyboard shortcuts
    hotkeys: HotkeyTable,
    /// The config the hotkeys were last built from.
    last_config: termide_core::SeenArc<Config>,
    /// In-flight async refresh — when set, the panel is rendering its
    /// `is_loading` placeholder while a background thread runs the
    /// `git status` / `git branch` / `git rev-list` commands. `tick()`
    /// polls the receiver and folds the result in once it lands.
    refresh_rx: Option<std::sync::mpsc::Receiver<GitStatusRefreshResult>>,
    /// Set when `refresh()` is called while a worker is already in flight, so a
    /// single follow-up pass runs once it lands instead of stacking threads
    /// (and git subprocesses) per watcher event during a `.git` storm.
    refresh_pending: bool,
    /// Whether that follow-up pass shows the loading spinner: only when a
    /// visible refresh asked for it, not when only `MarkStale` did.
    refresh_pending_loud: bool,
    /// Lines changed per file, as last counted.
    line_stats: types::LineStats,
    /// The count under way, one at a time.
    line_stats_rx: Option<std::sync::mpsc::Receiver<types::LineStats>>,
    /// The lists changed since that count started: count once more.
    line_stats_pending: bool,
    /// The git command started from the panel still running, if any.
    git_op: Option<types::GitOp>,
    /// A file's properties being read for their modal.
    props: Option<props::PropsFetch>,
}

/// Build HotkeyTable for the git status panel.
fn build_git_status_hotkey_table(config: &Config) -> HotkeyTable {
    let mut t = HotkeyTable::new();
    let kb = &config.git_status.keybindings;

    t.insert("stage", &kb.stage);
    t.insert("unstage", &kb.unstage);
    t.insert("view", &kb.view);
    t.insert("edit", &kb.edit);
    t.insert("info", &kb.info);
    t.insert("revert", &kb.revert);
    t.insert("refresh", &kb.refresh);
    t.insert("toggle_folds", &kb.toggle_folds);
    t
}

impl GitStatusPanel {
    /// Create a new Git Status panel from a list of paths (from panels/layout),
    /// scoped to the project at `project_root` when one is known.
    pub fn new(paths: &[PathBuf], project_root: Option<&Path>) -> Self {
        Self::create(RepoManager::new(paths, project_root), paths.to_vec())
    }

    /// Create panel for a specific repository, keeping the project's plane in
    /// the dropdown when `project_root` is one of its ancestors or a container
    /// around it. The panel opens on `repo_path`; the rest of the project is
    /// one keystroke away.
    pub fn new_for_repo(repo_path: PathBuf, project_root: Option<&Path>) -> Self {
        let mut initial_paths = vec![repo_path.clone()];
        if let Some(root) = project_root {
            if !initial_paths.contains(&root.to_path_buf()) {
                initial_paths.push(root.to_path_buf());
            }
        }
        Self::create(
            RepoManager::for_repo(repo_path, project_root),
            initial_paths,
        )
    }

    fn create(repo_manager: RepoManager, initial_paths: Vec<PathBuf>) -> Self {
        let mut panel = Self {
            repo_manager,
            branch: None,
            branches: Vec::new(),
            viewed: None,
            worktrees: HashMap::new(),
            ahead: 0,
            behind: 0,
            unstaged_files: Vec::new(),
            staged_files: Vec::new(),
            current_section: Section::RepoSelector,
            cursor: 0,
            selected_button: 0,
            scroll_offset: 0,
            scrollbars: termide_core::ScrollBars::default(),
            viewport_height: 0,
            cached_theme: ThemeColors::default(),
            last_area: Rect::default(),
            status_message: None,
            repo_dropdown_open: false,
            branch_dropdown_open: false,
            dropdown_cursor: 0,
            repo_folds: termide_git::RepoFolds::default(),
            selector_y: 0,
            branch_selector_x: 0,
            files_area: Rect::default(),
            buttons_y: 0,
            cached_buttons_height: 1,
            repo_dropdown_area: None,
            branch_dropdown_area: None,
            dropdown_scroll: 0,
            branch_filter: termide_ui::TextInput::new(),
            show_branch_filter: false,
            repo_filter: termide_ui::TextInput::new(),
            show_repo_filter: false,
            stash_button_area: None,
            click_tracker: IndexClickTracker::new(),
            modal_request: None,
            is_loading: false,
            git_operation_in_progress: false,
            current_operation: None,
            spinner_frame: 0,
            initial_paths,
            vim_mode: false,
            is_stale: false,
            watched_root: None,
            unstaged: FileTree::new(),
            staged: FileTree::new(),
            pending_init_fetch: true,
            stash_count: 0,
            hotkeys: HotkeyTable::default(),
            last_config: termide_core::SeenArc::default(),
            refresh_rx: None,
            refresh_pending: false,
            refresh_pending_loud: false,
            line_stats: types::LineStats::default(),
            line_stats_rx: None,
            line_stats_pending: false,
            git_op: None,
            props: None,
        };

        panel.refresh();
        panel
    }

    /// Update repository list based on new paths from panels
    pub fn update_repos(&mut self, paths: &[PathBuf]) {
        if self.repo_manager.update(paths) {
            // Reset watched_root so the app watcher re-registers the new repo
            self.watched_root = None;
            self.refresh();
        }
    }

    /// Take modal request for app to handle
    pub fn take_modal_request(&mut self) -> Option<(PendingAction, ActiveModal)> {
        self.modal_request.take()
    }

    /// The branch the panel shows: the viewed one, else the main copy's.
    pub(crate) fn shown_branch(&self) -> Option<&str> {
        self.viewed.as_deref().or(self.branch.as_deref())
    }

    /// The working copy the panel shows and acts in: the viewed branch's
    /// worktree, else the repository's main copy. `None` without a
    /// repository or when the viewed branch is checked out nowhere.
    pub(crate) fn work_dir(&self) -> Option<PathBuf> {
        refresh::resolve_work_dir(
            self.repo_manager.current()?,
            self.viewed.as_deref(),
            &self.worktrees,
        )
    }

    /// Whether the panel shows a branch checked out in no working copy.
    pub(crate) fn viewing_unchecked_branch(&self) -> bool {
        self.repo_manager.current().is_some() && self.work_dir().is_none()
    }

    /// Get disk space information for the current repository.
    pub fn get_disk_space_info(&self) -> Option<termide_system_monitor::DiskSpaceInfo> {
        self.repo_manager
            .current()
            .and_then(termide_system_monitor::get_disk_space_info)
    }
}

impl Panel for GitStatusPanel {
    fn name(&self) -> &'static str {
        "git_status"
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferNarrow
    }

    fn title(&self) -> String {
        use termide_config::constants::spinner_frame;

        let t = termide_i18n::t();
        let repo_name = self
            .repo_manager
            .current()
            .map(git::get_repo_name)
            .unwrap_or_else(|| t.git_no_repo().to_string());
        let detached = t.git_branch_detached().to_string();
        let branch = self.shown_branch().unwrap_or(&detached);

        // A branch checked out nowhere has no working copy to count, and its
        // ahead/behind is against HEAD, not its upstream.
        let status = if self.viewing_unchecked_branch() {
            String::new()
        } else {
            let uncommitted = self.unstaged_files.len() + self.staged_files.len();
            format!("*{} ↑{} ↓{}", uncommitted, self.ahead, self.behind)
        };

        if self.is_loading {
            let spinner = spinner_frame();
            format!(
                "{} {} ({}) {} ({})",
                spinner,
                repo_name,
                branch,
                status,
                t.git_status_loading()
            )
        } else {
            format!("{} ({}) {}", repo_name, branch, status)
                .trim_end()
                .to_string()
        }
    }

    fn status_segments(&self) -> Vec<StatusSegment> {
        self.status_line()
    }

    fn colorize_title(&self, truncated: &str, base_style: Style) -> Line<'static> {
        let markers: &[(&str, ratatui::style::Color)] = &[
            ("*", self.cached_theme.error),
            ("\u{2191}", self.cached_theme.success), // ↑
            ("\u{2193}", self.cached_theme.warning), // ↓
        ];

        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut rest = truncated;

        while !rest.is_empty() {
            // Find the earliest marker
            let mut earliest: Option<(usize, &str, ratatui::style::Color)> = None;
            for &(marker, color) in markers {
                if let Some(pos) = rest.find(marker) {
                    if earliest.is_none_or(|(e_pos, _, _)| pos < e_pos) {
                        earliest = Some((pos, marker, color));
                    }
                }
            }

            match earliest {
                Some((pos, marker, color)) => {
                    // Text before marker
                    if pos > 0 {
                        spans.push(Span::styled(rest[..pos].to_string(), base_style));
                    }
                    // Marker + following digits
                    let after_marker = &rest[pos + marker.len()..];
                    let digit_count = after_marker
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .count();
                    let end = pos + marker.len() + digit_count;
                    let value: usize = after_marker[..digit_count].parse().unwrap_or(0);
                    let marker_style = if value > 0 {
                        base_style.fg(color)
                    } else {
                        base_style
                    };
                    spans.push(Span::styled(rest[pos..end].to_string(), marker_style));
                    rest = &rest[end..];
                }
                None => {
                    spans.push(Span::styled(rest.to_string(), base_style));
                    break;
                }
            }
        }

        Line::from(spans)
    }

    fn prepare_render(&mut self, theme: &Theme, config: &std::sync::Arc<Config>) {
        self.cached_theme = ThemeColors::from(theme);
        self.vim_mode = config.general.vim_mode;
        if self.last_config.changed(config) {
            self.hotkeys = build_git_status_hotkey_table(config);
        }
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        self.last_area = area;

        // Render content (border is handled by ui-render)
        self.render_content(area, buf, ctx.is_focused, ctx.border_right_x);
    }

    fn close_popups(&mut self) {
        if self.repo_dropdown_open {
            self.repo_dropdown_open = false;
            self.reset_repo_filter();
        }
        if self.branch_dropdown_open {
            self.branch_dropdown_open = false;
            self.reset_branch_filter();
        }
    }

    fn captures_escape(&self) -> bool {
        // Capture Escape when dropdown is open (don't close panel)
        self.repo_dropdown_open || self.branch_dropdown_open
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        match cmd {
            PanelCommand::OnGitUpdate { repo_paths } => {
                // Check if current repo or the shown worktree is in the updated list
                if let Some(current_repo) = self.repo_manager.current() {
                    let should_refresh = git::repo_paths_overlap(current_repo, repo_paths)
                        || self
                            .work_dir()
                            .is_some_and(|dir| git::repo_paths_overlap(&dir, repo_paths));
                    if should_refresh {
                        self.refresh();
                        return CommandResult::NeedsRedraw(true);
                    }
                }
                CommandResult::NeedsRedraw(false)
            }
            PanelCommand::OnFsUpdate { changed_path } => {
                // Refresh on file changes within current repo
                if let Some(current_repo) = self.repo_manager.current() {
                    if changed_path.starts_with(current_repo)
                        || self
                            .work_dir()
                            .is_some_and(|dir| changed_path.starts_with(dir))
                    {
                        self.refresh();
                        return CommandResult::NeedsRedraw(true);
                    }
                }
                CommandResult::NeedsRedraw(false)
            }
            PanelCommand::SetGitOperationInProgress {
                in_progress,
                operation,
                spinner_frame,
            } => {
                let changed = self.git_operation_in_progress != in_progress
                    || self.current_operation != operation
                    || self.spinner_frame != spinner_frame;
                if changed {
                    self.git_operation_in_progress = in_progress;
                    self.current_operation = operation;
                    self.spinner_frame = spinner_frame;
                    // Adjust selected button if Push/Pull disappeared
                    let buttons = self.get_visible_buttons();
                    if self.selected_button >= buttons.len() {
                        self.selected_button = buttons.len().saturating_sub(1);
                    }
                    return CommandResult::NeedsRedraw(true);
                }
                CommandResult::NeedsRedraw(false)
            }
            PanelCommand::MarkStale => {
                self.is_stale = true;
                // The title's counts, from a worker: this comes to every
                // panel of a project being left and to a collapsed panel on
                // each watcher batch. `tick` asks to redraw once they land,
                // and their landing clears `is_stale`.
                self.refresh_quietly();
                CommandResult::None
            }
            PanelCommand::Reload => {
                self.refresh();
                CommandResult::NeedsRedraw(true)
            }
            PanelCommand::RefreshIfStale => {
                if self.is_stale {
                    self.is_stale = false;
                    if self.refresh_rx.is_some() {
                        // `MarkStale`'s background pass, or the one queued
                        // after it, is still running: it brings the changes,
                        // shown loading now that the panel is.
                        self.is_loading = true;
                        self.refresh_pending_loud |= self.refresh_pending;
                    } else {
                        self.refresh();
                    }
                    CommandResult::NeedsRedraw(true)
                } else {
                    CommandResult::None
                }
            }
            PanelCommand::UpdateRepoPaths { paths } => {
                self.update_repos(&paths);
                CommandResult::NeedsRedraw(true)
            }
            PanelCommand::GetScrollBars => CommandResult::ScrollBars(self.scrollbars),
            PanelCommand::SetScrollOffset { offset, .. } => {
                self.scroll_offset = offset;
                CommandResult::NeedsRedraw(true)
            }
            PanelCommand::GetFsWatchInfo => {
                // Return watch info so the app watcher registers the repo root.
                // current_path is the shown working copy (used by app to call
                // find_repo_root), so a worktree outside the repo is watched too.
                let current_path = self
                    .work_dir()
                    .or_else(|| self.repo_manager.current().map(|p| p.to_path_buf()))
                    .or_else(|| self.initial_paths.first().cloned())
                    .unwrap_or_default();
                CommandResult::FsWatchInfo {
                    watched_root: self.watched_root.clone(),
                    current_path,
                    is_git_repo: self.repo_manager.current().is_some(),
                }
            }
            PanelCommand::SetFsWatchRoot { root, .. } => {
                self.watched_root = root;
                CommandResult::None
            }
            PanelCommand::Copy => {
                if let Some(path) = self.selected_path() {
                    let text = path.to_string_lossy().into_owned();
                    let _ = termide_ui::clipboard::copy(&text);
                    self.status_message = Some((termide_i18n::t().status_copied_fmt(&text), false));
                }
                CommandResult::Handled(true)
            }
            // A paste while a selector dropdown is open goes to its filter.
            PanelCommand::PasteText { text } if self.open_filter().is_some() => {
                self.paste_into_filter(&text);
                CommandResult::Handled(true)
            }
            _ => CommandResult::None,
        }
    }

    fn handle_key(&mut self, chord: termide_core::KeyChord) -> Vec<PanelEvent> {
        self.on_key(chord)
    }

    fn handle_mouse(&mut self, event: MouseEvent, panel_area: Rect) -> Vec<PanelEvent> {
        self.on_mouse(event, panel_area)
    }

    fn handle_scroll(&mut self, delta: i32, _panel_area: Rect) -> Vec<PanelEvent> {
        // An open selector dropdown takes the wheel first.
        if self.repo_dropdown_open || self.branch_dropdown_open {
            let lines = delta.unsigned_abs() as usize;
            if delta < 0 {
                self.dropdown_cursor = self.dropdown_cursor.saturating_sub(lines);
            } else {
                let max = self.open_dropdown_len().saturating_sub(1);
                self.dropdown_cursor = (self.dropdown_cursor + lines).min(max);
            }
            return vec![];
        }
        let lines = delta.unsigned_abs() as usize * 3; // 3 lines per scroll unit
        if delta < 0 {
            // Scroll up
            self.scroll_offset = self.scroll_offset.saturating_sub(lines);
        } else {
            // Scroll down
            let total_lines = self.total_virtual_lines();
            let max_scroll = total_lines.saturating_sub(self.viewport_height);
            self.scroll_offset = (self.scroll_offset + lines).min(max_scroll);
        }
        vec![]
    }

    fn to_state(&self, _project_dir: &Path) -> Option<PanelState> {
        self.repo_manager
            .current()
            .map(|repo| PanelState::GitStatus {
                repo_path: repo.to_path_buf(),
            })
    }

    fn get_working_directory(&self) -> Option<PathBuf> {
        self.work_dir()
            .or_else(|| self.repo_manager.current().map(|p| p.to_path_buf()))
    }

    fn busy(&self) -> Option<(&str, std::time::Instant)> {
        let props = self
            .props
            .as_ref()
            .map(|props| (props.label, props.started));
        self.git_op
            .as_ref()
            .map(|op| (op.label, op.started))
            .or(props)
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        let mut events = Vec::new();

        if self.poll_git_op() | self.poll_props() {
            events.push(PanelEvent::NeedsRedraw);
        }

        if let Some((message, is_error)) = self.status_message.take() {
            events.push(PanelEvent::SetStatusMessage { message, is_error });
        }

        // Repository discovery (submodules, and nested repos under a non-repo
        // root) runs in the background; pull its result in here so the repo
        // dropdown reflects the full list once available without ever blocking
        // the constructor.
        let before = self.repo_manager.current().map(|p| p.to_path_buf());
        if self.repo_manager.poll() {
            events.push(PanelEvent::NeedsRedraw);
            let after = self.repo_manager.current().map(|p| p.to_path_buf());
            if after.is_none() {
                // The repo(s) vanished (e.g. `.git` deleted) — drop the now
                // stale branch/file lists instead of leaving them on screen.
                if before.is_some() {
                    self.clear_git_state();
                }
            } else if before != after {
                // A repo was just discovered (async nested scan) or the current
                // one was removed and selection moved — load its status, since
                // `poll()` only fills the list.
                self.refresh();
            }
        }

        // Async refresh worker — when ready, swap branch/files/etc.
        // into place. Until then the panel keeps showing the
        // `is_loading` placeholder. `refresh()` is fire-and-forget.
        if self.poll_refresh() | self.poll_line_stats() {
            events.push(PanelEvent::NeedsRedraw);
        }

        // Trigger initial fetch once when panel is ready and has a repo
        if self.pending_init_fetch && !self.repo_manager.is_empty() {
            self.pending_init_fetch = false;
            if let Some(repo) = self.repo_manager.current() {
                use termide_core::event::{GitOperationType, PanelEvent};
                events.push(PanelEvent::GitOperation {
                    operation: GitOperationType::Fetch,
                    repo_path: repo.to_path_buf(),
                });
            }
        }
        events
    }
}
