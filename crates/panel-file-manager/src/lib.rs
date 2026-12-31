//! File manager panel for termide.
//!
//! Provides a smart file manager with git integration, drag selection, and file operations.

mod background;
mod clipboard_origin;
mod command_dispatch;
mod dir_load;
mod expansion;
mod file_info;
mod file_search;
mod git_status;
mod keyboard;
mod mouse;
mod navigation;
mod operations;
mod plugin_status;
mod rendering;
mod search_bar;
mod selection;
mod tree;
mod utils;
mod vfs_state;

use command_dispatch::build_fm_hotkey_table;
use dir_load::{AsyncDirReloadResult, PendingDirLoad};
use expansion::PendingExpand;
pub use file_info::{FileGitInfo, FileInfo, GIT_INFO_PLACEHOLDER};
pub use file_search::{ReplaceOutcome, ReplacePlan};
use navigation::NavigationState;
pub use operations::{is_database_file, is_raster_image, CreateOutcome};
use search_bar::{BarFocus, SearchBarKind};
use selection::SelectionState;
pub use utils::shared_dir_size_cache;
pub use vfs_state::HostKeyAnswer;
use vfs_state::VfsState;

/// Case-insensitive string comparison without allocation.
fn cmp_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars()
        .flat_map(char::to_lowercase)
        .cmp(b.chars().flat_map(char::to_lowercase))
}

/// Sort group key: 0 = directories, 1 = executable files, 2 = regular files.
fn sort_group(entry: &FileEntry) -> u8 {
    if entry.is_dir {
        0
    } else if entry.is_executable {
        1
    } else {
        2
    }
}

/// Sort entries: directories first, then executables, then regular files.
/// Within each group, sort alphabetically (case-insensitive).
fn sort_entries(entries: &mut [FileEntry]) {
    entries.sort_by(|a, b| {
        sort_group(a)
            .cmp(&sort_group(b))
            .then_with(|| cmp_ignore_case(&a.name, &b.name))
    });
}

use anyhow::Result;
use ratatui::{buffer::Buffer, layout::Rect, prelude::Widget, widgets::Paragraph};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc;

use termide_config::{constants, Config, FileManagerSettings};
use termide_core::{
    CommandResult, HotkeyTable, Panel, PanelCommand, PanelEvent, PanelState, RenderContext,
    StatusSegment,
};
use termide_git::{GitStatus, GitStatusAsyncResult, GitStatusCache};
use termide_modal::{ActionButton, ActiveModal, FindBar, InfoActionModal};
use termide_state::{DirSizeResult, PendingAction};
use termide_theme::Theme;
use termide_ui::{IndexClickTracker, ScrollBar, ScrollMetrics};
use termide_vfs::{VfsEntry, VfsFileType};

/// Smart file manager with advanced features
pub struct FileManager {
    current_path: PathBuf,
    /// Flat tree of all known entries (top-level + expanded subdirectories).
    tree_entries: Vec<tree::TreeEntry>,
    /// Indices into `tree_entries` of currently visible nodes (hides collapsed children).
    visible_indices: Vec<usize>,
    /// Tree-drawing prefixes (├─, └─, │) for each visible node.
    tree_prefixes: Vec<String>,
    /// Set of expanded directory paths (persists across reloads within a run).
    expanded_dirs: HashSet<PathBuf>,
    /// Cursor position — index into `visible_indices`.
    selected: usize,
    scroll_offset: usize,
    /// Scrollbars drawn by the last render, for mouse thumb dragging.
    scrollbars: termide_core::ScrollBars,
    /// Modal window request (action, modal)
    modal_request: Option<(PendingAction, ActiveModal)>,
    /// The archive whose password this panel asked for and still waits on,
    /// so the answer reaches it even when another panel has the focus by
    /// the time the question shows.
    archive_password_for: Option<termide_vfs::VfsPath>,
    /// The ticket of the connection-lost dialog this panel raised and has
    /// not been answered for, so the answer reaches this panel.
    connection_question: Option<u64>,
    /// Visible area height (updated during rendering)
    visible_height: usize,
    /// Click tracker for double-click detection
    click_tracker: IndexClickTracker,
    /// Selection state (multi-select and drag)
    selection: SelectionState,
    /// Git status cache for the current directory
    /// What plugins say of the files git says nothing about.
    plugin_statuses: plugin_status::PluginStatuses,
    git_status_cache: Option<GitStatusCache>,
    /// Channel receiver for async git status loading
    git_status_receiver: Option<mpsc::Receiver<GitStatusAsyncResult>>,
    /// Channel receiver for directory size calculation results (needs to be passed to AppState)
    pub dir_size_receiver: Option<mpsc::Receiver<DirSizeResult>>,
    /// The git lines of the file info modal just requested, read on a
    /// worker; the app takes it with the modal.
    pub git_info_receiver: Option<mpsc::Receiver<file_info::FileGitInfo>>,
    /// What the status bar last read, or is reading, of the local file under
    /// the cursor (`lstat`, `stat`, `readlink`, the owner's and group's
    /// names, a folder's item count): each is a call that can hang on a
    /// stalled mount or a slow directory service, so a worker makes them.
    /// Forgotten when the listing is read again.
    local_info_memo: std::cell::RefCell<Option<file_info::LocalInfoMemo>>,
    /// Directories waiting for a bounded size walk, FIFO. Results land
    /// in the process-wide `utils::shared_dir_size_cache()`, not here.
    dir_size_queue: VecDeque<PathBuf>,
    /// Currently running size walk: the path being walked and a ready
    /// channel that signals completion (the result itself goes straight
    /// into the shared cache).
    dir_size_pending: Option<(PathBuf, mpsc::Receiver<()>)>,
    /// Last `shared_dir_size_cache().generation()` value we observed —
    /// when it changes we trigger a redraw so updates from other panels
    /// are picked up without polling individual paths.
    dir_size_cache_generation: u64,
    /// Navigation state (cursor restoration, debouncing)
    navigation: NavigationState,
    /// Git repository root (None = not in git repo)
    /// Used for reference counting when navigating between directories
    git_root: Option<PathBuf>,
    /// Cached theme for rendering
    cached_theme: Theme,
    /// Cached config for rendering
    cached_config: FileManagerSettings,
    /// Cached vim_mode setting for keyboard handling
    vim_mode: bool,
    /// Cached VFS connection timeout in seconds
    cached_vfs_timeout_secs: u64,
    /// VFS state for network filesystem support
    vfs: VfsState,
    /// Work on this panel's server running elsewhere, shown in the title
    /// with a spinner: where a copy or move lands is being found out.
    busy_note: Option<String>,
    /// Whether panel is stale (collapsed, skipping background work)
    is_stale: bool,
    /// Whether to show hidden (dot) files
    show_hidden: bool,
    /// File/content search state (replaces TreeSearchModal results display)
    file_search: Option<file_search::FileSearchState>,
    /// Inline search/replace bar, docked at the top of the panel while open.
    /// `None` when no search is active. Serves both file-name (glob) and
    /// content search — see [`bar_kind`](Self::bar_kind).
    search_bar: Option<FindBar>,
    /// Which kind of search the open bar drives.
    bar_kind: SearchBarKind,
    /// Whether the inline bar's inputs hold focus (vs. the results list below).
    bar_focus: BarFocus,
    /// Screen rect of the results zone below the bar (set during render; used
    /// for mouse hit-testing and PgUp/PgDn page size).
    search_results_area: Option<Rect>,
    /// Hotkey table for configurable keyboard shortcuts
    hotkeys: HotkeyTable,
    /// The config the cached settings and hotkeys were taken from.
    last_config: termide_core::SeenArc<Config>,
    /// Background directory reload result (watcher- or constructor-
    /// triggered, non-blocking).
    async_reload_receiver: Option<mpsc::Receiver<AsyncDirReloadResult>>,
    /// A watcher-driven reload was coalesced away (debounce window or an
    /// in-flight reload) and must be retried so the tail of a change burst
    /// still lands. Set by `start_async_reload` when it skips; drained by
    /// `check_async_reload` once a slot frees up.
    reload_dirty: bool,
    /// Cursor restore state to apply once `async_reload_receiver`
    /// resolves. Set by the navigation-driven path which used to be
    /// synchronous; cleared by `check_async_reload`. `None` means a
    /// watcher-triggered passive refresh — keep cursor where it is.
    pending_dir_load: Option<PendingDirLoad>,
    /// Cursor and marks a reload could not place yet because their rows
    /// sit in expanded folders still being listed.
    path_restore: Option<dir_load::PathRestore>,
    /// In-flight directory listings for tree-expand. Keyed by the
    /// absolute path of the directory being expanded; while an entry is
    /// present the tree shows a synthetic loading placeholder underneath
    /// that directory. `tick()` polls and replaces the placeholder with
    /// real children when the listing resolves. Covers both remote
    /// (VFS) and local (worker thread on `std::fs::read_dir`) expansions.
    pending_expansions: HashMap<PathBuf, PendingExpand>,
}

#[derive(Debug, Clone)]
pub(crate) struct FileEntry {
    /// Name for display, matching and sorting. Lossy when the real name is
    /// not valid UTF-8 — build paths from [`Self::path_name`], never this.
    pub name: String,
    /// The real name when it is not valid UTF-8 (`name` then holds U+FFFD
    /// in place of the bad bytes); `None` otherwise.
    pub os_name: Option<std::ffi::OsString>,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_executable: bool,
    pub is_readonly: bool,
    pub git_status: GitStatus,
    pub size: Option<u64>,
    pub modified: Option<std::time::SystemTime>,
}

impl FileEntry {
    /// The name to join onto the parent directory to reach this entry.
    pub fn path_name(&self) -> &std::ffi::OsStr {
        self.os_name
            .as_deref()
            .unwrap_or_else(|| std::ffi::OsStr::new(&self.name))
    }

    /// Create FileEntry from VfsEntry (for remote directories).
    pub fn from_vfs_entry(entry: VfsEntry) -> Self {
        Self {
            name: entry.name,
            os_name: None,
            is_dir: matches!(entry.metadata.file_type, VfsFileType::Directory),
            is_symlink: matches!(entry.metadata.file_type, VfsFileType::Symlink),
            is_executable: entry
                .metadata
                .permissions
                .map(|p| p & 0o111 != 0)
                .unwrap_or(false),
            is_readonly: entry.metadata.readonly,
            git_status: GitStatus::Unmodified, // Remote files don't have git status
            size: if matches!(entry.metadata.file_type, VfsFileType::File) {
                Some(entry.metadata.size)
            } else {
                None
            },
            modified: entry.metadata.modified,
        }
    }
}

impl FileManager {
    // ── Tree helpers ───────────────────────────────────────────────────

    /// Number of visible entries (used in place of old `entries.len()`).
    fn visible_count(&self) -> usize {
        self.visible_indices.len()
    }

    /// Get `FileEntry` at a visible index.
    fn entry_at(&self, vis_idx: usize) -> Option<&FileEntry> {
        let tree_idx = *self.visible_indices.get(vis_idx)?;
        Some(&self.tree_entries[tree_idx].file_entry)
    }

    /// Get `TreeEntry` at a visible index.
    fn tree_entry_at(&self, vis_idx: usize) -> Option<&tree::TreeEntry> {
        let tree_idx = *self.visible_indices.get(vis_idx)?;
        Some(&self.tree_entries[tree_idx])
    }

    /// The entry under the cursor, unless it is the placeholder shown while a
    /// directory is still being listed: that row stands for no file, so no
    /// file action may take it for one.
    fn entry_under_cursor(&self) -> Option<&tree::TreeEntry> {
        self.tree_entry_at(self.selected)
            .filter(|te| !te.is_loading)
    }

    /// Get full path of entry at a visible index.
    fn path_at(&self, vis_idx: usize) -> Option<&PathBuf> {
        let tree_idx = *self.visible_indices.get(vis_idx)?;
        Some(&self.tree_entries[tree_idx].full_path)
    }

    /// Recompute `visible_indices` and `tree_prefixes` from `tree_entries`.
    fn recompute_visible(&mut self) {
        self.visible_indices = tree::compute_visible(&self.tree_entries);
        self.tree_prefixes = tree::compute_prefixes(&self.tree_entries, &self.visible_indices);
    }

    /// Find visible index by entry name (top-level only for navigation restore).
    fn find_entry_index(&self, name: &str) -> Option<usize> {
        self.visible_indices
            .iter()
            .position(|&ti| self.tree_entries[ti].file_entry.name == name)
    }

    /// Create a new smart file manager
    pub fn new() -> Self {
        let current_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        Self::new_with_path(current_path)
    }

    /// Build a FileManager with all fields at their defaults for the given
    /// path and VFS state. The two public constructors differ only in these
    /// two values and their post-init action.
    fn new_common(current_path: PathBuf, vfs: VfsState) -> Self {
        Self {
            current_path,
            tree_entries: Vec::new(),
            visible_indices: Vec::new(),
            tree_prefixes: Vec::new(),
            expanded_dirs: HashSet::new(),
            selected: 0,
            scroll_offset: 0,
            scrollbars: termide_core::ScrollBars::default(),
            modal_request: None,
            archive_password_for: None,
            connection_question: None,
            visible_height: 10, // Default value, will be updated during rendering
            click_tracker: IndexClickTracker::new(),
            selection: SelectionState::default(),
            git_status_cache: None,
            plugin_statuses: Default::default(),
            git_status_receiver: None,
            dir_size_receiver: None,
            git_info_receiver: None,
            local_info_memo: Default::default(),
            dir_size_queue: VecDeque::new(),
            dir_size_pending: None,
            dir_size_cache_generation: 0,
            navigation: NavigationState::new(),
            git_root: None,
            cached_theme: Theme::default(),
            cached_config: FileManagerSettings::default(),
            vim_mode: false,
            cached_vfs_timeout_secs: 60, // Default, will be updated from config
            vfs,
            busy_note: None,
            is_stale: false,
            show_hidden: true,
            file_search: None,
            search_bar: None,
            bar_kind: SearchBarKind::Content,
            bar_focus: BarFocus::Input,
            search_results_area: None,
            hotkeys: HotkeyTable::default(),
            last_config: termide_core::SeenArc::default(),
            async_reload_receiver: None,
            reload_dirty: false,
            pending_dir_load: None,
            path_restore: None,
            pending_expansions: HashMap::new(),
        }
    }

    /// Create a new smart file manager with the specified path
    pub fn new_with_path(current_path: PathBuf) -> Self {
        // Canonicalize to resolve symlinks — ensures paths match notify events
        let current_path = dunce::canonicalize(&current_path).unwrap_or(current_path);
        let vfs = VfsState::with_path(termide_vfs::VfsPath::local(&current_path), None);
        let mut fm = Self::new_common(current_path, vfs);
        let _ = fm.load_directory();
        fm
    }

    /// Create a new FileManager at a VFS URL (for cloning remote panels)
    pub fn new_with_vfs_url(
        url: &str,
        vfs_manager: std::sync::Arc<termide_vfs::VfsManager>,
    ) -> anyhow::Result<Self> {
        let vfs_path = termide_vfs::parse_vfs_url(url)?;
        let vfs = VfsState::with_path(vfs_path, Some(vfs_manager));

        // current_path is unused for remote panels.
        let mut fm = Self::new_common(PathBuf::from("/"), vfs);

        // Start the directory listing operation for remote paths
        fm.vfs.start_list_dir();

        Ok(fm)
    }

    /// Get the VfsManager Arc (for cloning panels)
    pub fn vfs_manager_arc(&self) -> std::sync::Arc<termide_vfs::VfsManager> {
        self.vfs.manager_arc()
    }

    /// Get the current directory
    pub fn get_current_directory(&self) -> PathBuf {
        self.current_path.clone()
    }

    /// Get the git repository root (None if not in a git repo)
    pub fn git_root(&self) -> Option<&PathBuf> {
        self.git_root.as_ref()
    }

    /// Get the currently watched root path (git_root or current_path for non-git)
    pub fn watched_root(&self) -> Option<&PathBuf> {
        self.git_root.as_ref()
    }

    /// Check if absolute path is in a gitignored directory
    /// Uses cached git_status_cache to avoid spawning git processes
    pub fn is_path_ignored(&self, absolute_path: &std::path::Path) -> bool {
        // Need repo root (git_root) and git_status_cache
        let repo_root = match self.git_root.as_ref() {
            Some(root) => root,
            None => return false,
        };
        let cache = match self.git_status_cache.as_ref() {
            Some(cache) => cache,
            None => return false,
        };

        // Convert absolute path to repo-relative
        let relative_path = match absolute_path.strip_prefix(repo_root) {
            Ok(rel) => rel,
            Err(_) => return false,
        };

        // Check if this relative path is ignored
        cache.is_path_in_ignored(relative_path)
    }

    /// Navigate to a specific directory
    pub fn navigate_to(&mut self, path: PathBuf) -> Result<()> {
        // Canonicalize to resolve symlinks — ensures paths match notify events
        let path = dunce::canonicalize(&path).unwrap_or(path);
        if path.is_dir() {
            self.current_path = path.clone();
            self.vfs.set_path(termide_vfs::VfsPath::local(path));
            self.load_directory()
        } else if let Some(parent) = path.parent() {
            // If path is a file, navigate to its parent directory
            self.current_path = parent.to_path_buf();
            self.vfs.set_path(termide_vfs::VfsPath::local(parent));
            self.load_directory()
        } else {
            Ok(())
        }
    }

    /// Navigate to a VFS URL (supports both local and remote paths).
    ///
    /// Examples:
    /// - `/home/user/documents` - local path
    /// - `sftp://user@host/path` - SFTP remote path
    /// - `ftp://host/path` - FTP remote path
    pub fn navigate_to_url(&mut self, url: &str) -> Result<()> {
        let vfs_path =
            termide_vfs::parse_vfs_url(url).map_err(|e| anyhow::anyhow!("Invalid URL: {}", e))?;

        if vfs_path.is_local() {
            // Local path - use existing navigation
            self.navigate_to(vfs_path.path)
        } else {
            // Remote path - update VFS state and trigger connection/listing
            self.vfs
                .navigate_to(vfs_path)
                .map_err(|e| anyhow::anyhow!("VFS navigation failed: {}", e))?;

            // If already connected, start listing (otherwise connection will trigger it)
            if !self.vfs.is_connecting() && !self.vfs.has_pending_operation() {
                self.vfs.start_list_dir();
            }

            // Don't update current_path yet - wait for listing to complete
            // The path will be synced when tick() succeeds
            Ok(())
        }
    }

    /// Open the remote `url` a link names. Unlike [`Self::navigate_to_url`]
    /// it may be a file's: its directory opens with the cursor on it.
    pub fn follow_url(&mut self, url: &str) -> Result<()> {
        let path =
            termide_vfs::parse_vfs_url(url).map_err(|e| anyhow::anyhow!("Invalid URL: {}", e))?;
        self.vfs
            .follow(path)
            .map_err(|e| anyhow::anyhow!("VFS navigation failed: {}", e))
    }

    /// Get reference to VFS state (for network filesystem operations).
    pub fn vfs_state(&self) -> &VfsState {
        &self.vfs
    }

    /// Check if current path is a remote (network) filesystem.
    pub fn is_remote(&self) -> bool {
        self.vfs.is_remote()
    }

    /// At the root of a local Windows drive or share, where going up means
    /// picking another drive rather than a parent directory.
    pub(crate) fn at_local_drive_root(&self) -> bool {
        !self.is_remote() && termide_vfs::is_drive_root(&self.current_path)
    }

    /// Get display path (includes protocol for remote paths).
    pub fn display_path(&self) -> String {
        self.vfs.display_path()
    }

    /// Load the contents of the current directory
    pub fn load_directory(&mut self) -> Result<()> {
        // Preserve git_root when navigating within the same repo —
        // clearing it breaks OnGitUpdate/OnFsUpdate handlers.
        // Only clear when leaving the repo (navigate_to() handles re-registration).
        if let Some(ref root) = self.git_root {
            if !self.current_path.starts_with(root) {
                self.git_root = None;
            }
        }

        // Update debounce timestamp to prevent rapid subsequent reloads from being skipped
        self.navigation.last_reload_time = Some(std::time::Instant::now());

        self.load_directory_inner(false)
    }

    /// Force directory reload, bypassing debounce
    pub fn force_reload_directory(&mut self) -> Result<()> {
        // Preserve git_root within the same repo (same as load_directory)
        if let Some(ref root) = self.git_root {
            if !self.current_path.starts_with(root) {
                self.git_root = None;
            }
        }
        // Clear last_reload_time to bypass debounce
        self.navigation.last_reload_time = None;

        // For remote paths, invalidate cache and start async listing
        if self.vfs.is_remote() {
            self.vfs.invalidate_cache();
            self.vfs.start_list_dir();
            // Entries will be populated by tick() when VFS operation completes
            Ok(())
        } else {
            // Explicit reload — drop cached sizes under the current path
            // so the user sees a fresh recomputation.
            utils::shared_dir_size_cache().invalidate_subtree(&self.current_path);
            self.reload_in_place(false);
            Ok(())
        }
    }

    /// Navigate to a specific file - opens its parent directory and selects the file
    pub fn navigate_to_file(&mut self, path: &std::path::Path) {
        if let Some(parent) = path.parent() {
            self.current_path =
                dunce::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
            // The listing is read on a worker; the cursor finds the file
            // when it lands (`restore_cursor`), as for a new file.
            if let Some(file_name) = path.file_name() {
                self.navigation
                    .set_newly_created_path(self.current_path.join(file_name));
            }
            let _ = self.load_directory();
        }
    }

    /// Reload directory preserving selection (with debounce to prevent rapid reloads)
    pub fn reload_directory(&mut self) -> Result<()> {
        const RELOAD_DEBOUNCE_MS: u128 = 300;

        // Debounce: skip if last reload was too recent
        if !self.navigation.should_reload(RELOAD_DEBOUNCE_MS) {
            return Ok(());
        }

        // For remote paths, invalidate cache and start async listing
        // Entries will be populated by tick() when VFS operation completes
        if self.vfs.is_remote() {
            self.vfs.invalidate_cache();
            self.vfs.start_list_dir();
            return Ok(());
        }

        // Explicit reload — drop cached sizes under the current path.
        utils::shared_dir_size_cache().invalidate_subtree(&self.current_path);
        self.reload_in_place(true);
        Ok(())
    }

    /// Get current directory path
    pub fn current_path(&self) -> &std::path::Path {
        &self.current_path
    }

    /// Format file size in human-readable format (public method for external use)
    pub fn format_size_static(bytes: u64) -> String {
        utils::format_size(bytes)
    }
}

impl Panel for FileManager {
    fn name(&self) -> &'static str {
        "file_manager"
    }

    fn status_segments(&self) -> Vec<StatusSegment> {
        self.status_bar_segments()
    }

    fn title(&self) -> String {
        // Return full path, let smart_truncate_title() handle truncation
        // Use VFS display path for remote paths (includes protocol)
        let path = if self.is_remote() {
            self.display_path()
        } else {
            termide_core::util::shorten_home_path(&self.current_path.display().to_string())
        };

        // Show spinner for VFS loading or git status loading
        if let Some(note) = &self.busy_note {
            let spinner = constants::spinner_frame();
            format!("{} {} ({})", spinner, path, note)
        } else if self.vfs.is_loading() {
            let spinner = constants::spinner_frame();
            format!("{} {}", spinner, path)
        } else if self.is_git_status_loading() {
            let spinner = constants::spinner_frame();
            format!("{} {} (git)", spinner, path)
        } else {
            path
        }
    }

    fn prepare_render(&mut self, theme: &termide_theme::Theme, config: &std::sync::Arc<Config>) {
        self.cached_theme = *theme;
        self.vim_mode = config.general.vim_mode;
        // `0` in config.toml would give up on every connection at once.
        self.cached_vfs_timeout_secs = config.vfs.connection_timeout_secs.max(1);
        self.vfs
            .set_connect_timeout_secs(self.cached_vfs_timeout_secs);
        if self.last_config.changed(config) {
            // `FileManagerSettings` embeds ~32 keybinding Strings; only re-clone
            // when the config Arc actually changes, not every frame.
            self.cached_config = config.file_manager.clone();
            self.hotkeys = build_fm_hotkey_table(config);
        }
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext) {
        let content_height = area.height as usize;
        self.visible_height = content_height;
        // Cleared up front so the branches below that never reach the
        // scrollbar (search results, inline bar) leave no stale geometry for
        // the mouse dispatcher to hit-test against.
        self.scrollbars = termide_core::ScrollBars::default();

        // Inline content bar: dock it at the bottom, render results above.
        if let Some(mut bar) = self.search_bar.take() {
            let bar_h = bar.height().min(area.height);
            let bar_area = Rect {
                x: area.x,
                y: area.y + area.height - bar_h,
                width: area.width,
                height: bar_h,
            };
            let active = self.bar_focus == BarFocus::Input;
            bar.render(bar_area, buf, &self.cached_theme, active);
            self.search_bar = Some(bar);

            // The bar draws its own titled top border, which is the divider.
            let results_area = Rect {
                x: area.x,
                y: area.y,
                width: area.width,
                height: area.height.saturating_sub(bar_h),
            };
            self.search_results_area = Some(results_area);
            if results_area.height > 0 {
                if let Some(ref search) = self.file_search {
                    self.render_search_results(results_area, buf, search, &self.cached_theme);
                }
            }
            return;
        }
        self.search_results_area = None;

        // If file search is active, render search results instead of normal tree
        if let Some(ref search) = self.file_search {
            self.render_search_results(area, buf, search, &self.cached_theme);
            return;
        }

        if self.selected >= self.scroll_offset + content_height {
            self.scroll_offset = self.selected - content_height + 1;
        } else if self.selected < self.scroll_offset {
            self.scroll_offset = self.selected;
        }

        // Calculate available width for file names
        let content_width = area.width as usize;
        let items = self.get_items(
            content_height,
            content_width,
            &self.cached_theme,
            ctx.is_focused,
            &self.cached_config,
        );

        // Render file list content directly (accordion already drew border with title/buttons)
        let paragraph = Paragraph::new(items);

        paragraph.render(area, buf);

        // Render scrollbar on the right border
        if let Some(border_x) = ctx.border_right_x {
            let theme_colors = termide_core::ThemeColors::from(&self.cached_theme);
            self.scrollbars.vertical = ScrollBar::render_tracked(
                buf,
                border_x,
                area.y,
                area.height,
                ScrollMetrics::new(self.scroll_offset, content_height, self.visible_count()),
                &theme_colors,
                ctx.is_focused,
            );
        }
    }

    fn handle_key(&mut self, chord: termide_core::KeyChord) -> Vec<PanelEvent> {
        let key = chord.raw;
        use keyboard::FmCommand;

        // While the inline search bar is open it owns the keyboard.
        if self.search_bar.is_some() {
            return self.handle_search_bar_key(chord);
        }

        // Raw key — HotkeyTable.matches() handles Cyrillic normalization internally.
        let command = FmCommand::from_key_event(key, &self.hotkeys, self.vim_mode);
        self.execute_command(command)
    }

    fn handle_mouse(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        panel_area: Rect,
    ) -> Vec<PanelEvent> {
        self.on_mouse(mouse, panel_area)
    }

    fn handle_scroll(&mut self, delta: i32, panel_area: Rect) -> Vec<PanelEvent> {
        let lines = delta.unsigned_abs() as usize * 3; // 3 lines per scroll unit
        let visible_height = panel_area.height.saturating_sub(2) as usize;

        if delta < 0 {
            // Scroll up
            self.scroll_offset = self.scroll_offset.saturating_sub(lines);
            // Keep selected in visible area
            if self.selected >= self.scroll_offset + visible_height {
                self.selected = (self.scroll_offset + visible_height).saturating_sub(1);
            }
        } else {
            // Scroll down
            let max_scroll = self.visible_count().saturating_sub(visible_height);
            self.scroll_offset = (self.scroll_offset + lines).min(max_scroll);
            // Keep selected in visible area
            if self.selected < self.scroll_offset {
                self.selected = self.scroll_offset;
            }
        }
        vec![]
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        if let Some(result) = self.search_bar_clipboard(&cmd) {
            return result;
        }
        match cmd {
            // Return git repository root (enables registration with watcher)
            PanelCommand::GetFsWatchInfo => CommandResult::FsWatchInfo {
                watched_root: self.git_root.clone(),
                current_path: self.current_path.clone(),
                is_git_repo: self.git_root.is_some(),
            },
            PanelCommand::SetFsWatchRoot { root, is_git_repo } => {
                self.git_root = if is_git_repo { root } else { None };
                CommandResult::None
            }
            PanelCommand::OnFsUpdate { changed_path } => {
                // The watcher reports the local disk; a remote panel's path
                // names a directory on the server.
                if self.vfs.is_remote() {
                    return CommandResult::NeedsRedraw(false);
                }
                let current = self.current_path();

                // For git repos: reload on any change within current directory tree
                // (needed for git status color updates)
                // For non-git dirs: reload only for direct children
                let should_reload = if self.git_root.is_some() {
                    // Git repo: any change within current directory tree updates git status
                    // But skip gitignored paths (like target/) to avoid unnecessary reloads
                    changed_path.starts_with(current) && !self.is_path_ignored(changed_path)
                } else {
                    // Non-git: only direct children or current dir itself
                    changed_path.parent() == Some(current) || changed_path == current
                };

                if should_reload {
                    self.start_async_reload();
                    // The light reload re-reads the listing but reuses the
                    // cached git statuses; recompute them too so badges
                    // reflect the change (a plain working-tree edit emits only
                    // this FS event, never an OnGitUpdate).
                    if self.git_root.is_some() && !self.vfs.is_remote() {
                        self.refresh_git_status();
                    }
                    return CommandResult::NeedsRedraw(true);
                }
                CommandResult::NeedsRedraw(false)
            }
            PanelCommand::Reload => {
                if self.reload_directory().is_ok() {
                    CommandResult::NeedsRedraw(true)
                } else {
                    CommandResult::NeedsRedraw(false)
                }
            }
            // Handle git status updates from unified watcher
            PanelCommand::OnGitUpdate { repo_paths } => {
                // Check if current directory is within one of the updated repositories
                if let Some(git_root) = &self.git_root {
                    let should_update = termide_git::repo_paths_overlap(git_root, repo_paths);
                    if should_update {
                        // Reload directory to pick up new/deleted files, and
                        // recompute git status (the light reload only reapplies
                        // the cached statuses).
                        self.start_async_reload();
                        if !self.vfs.is_remote() {
                            self.refresh_git_status();
                        }
                        return CommandResult::NeedsRedraw(true);
                    }
                }
                CommandResult::None
            }
            PanelCommand::MarkStale => {
                // Remote panels don't depend on local fs/git events — never mark stale
                if !self.vfs.is_remote() {
                    self.is_stale = true;
                    return CommandResult::NeedsRedraw(true);
                }
                CommandResult::None
            }
            PanelCommand::RefreshIfStale => {
                if self.is_stale {
                    self.is_stale = false;
                    // The watcher's reload: the listing is read on a worker,
                    // and one too soon after the last is retried once the
                    // debounce passes instead of being dropped. A remote
                    // panel is never marked stale.
                    self.start_async_reload();
                    if !self.vfs.is_remote() {
                        self.refresh_git_status();
                    }
                    CommandResult::NeedsRedraw(true)
                } else {
                    CommandResult::None
                }
            }
            // Global clipboard routed to the focused panel.
            PanelCommand::Copy => {
                self.clipboard_copy_selection();
                CommandResult::Handled(true)
            }
            PanelCommand::Cut => {
                self.clipboard_cut_selection();
                CommandResult::Handled(true)
            }
            PanelCommand::Paste => {
                self.clipboard_paste_files();
                CommandResult::Handled(true)
            }
            // `Cmd+V` on macOS: the terminal emulator answers the key and
            // types the clipboard's text flavor in. Take it only when that
            // text names real files, so a prose paste is not swallowed. A
            // focused search bar took the paste above; with the bar open but
            // its results focused the panel still declines, since spending
            // the keystroke on a copy from under the bar would be worse.
            PanelCommand::PasteText { text } => {
                let paste_as_files = self.search_bar.is_none() && self.clipboard_paste_text(&text);
                CommandResult::Handled(paste_as_files)
            }
            PanelCommand::GetScrollBars => CommandResult::ScrollBars(self.scrollbars),
            PanelCommand::SetScrollOffset { offset, .. } => {
                self.scroll_offset = offset;
                // Keep the cursor inside the viewport, the same way wheel
                // scrolling does.
                let visible_height = self.visible_height.max(1);
                if self.selected < self.scroll_offset {
                    self.selected = self.scroll_offset;
                } else if self.selected >= self.scroll_offset + visible_height {
                    self.selected = (self.scroll_offset + visible_height).saturating_sub(1);
                }
                CommandResult::NeedsRedraw(true)
            }
            PanelCommand::ProvideCredentials {
                url,
                password,
                source,
            } => {
                if !self.vfs.awaiting_password() {
                    return CommandResult::Handled(false);
                }
                self.navigation.prepare_for_going_down();
                CommandResult::Handled(self.vfs.provide_password(url, password, source))
            }
            PanelCommand::CancelCredentials { url } => {
                CommandResult::Handled(self.vfs.cancel_password(url))
            }

            // Commands not applicable to FileManager
            PanelCommand::CheckPendingGitDiff
            | PanelCommand::CheckGitDiffReceiver
            | PanelCommand::SetHostFocus { .. }
            | PanelCommand::GetModificationStatus
            | PanelCommand::SetGitOperationInProgress { .. }
            | PanelCommand::UpdateRepoPaths { .. }
            | PanelCommand::ShowGitLog { .. }
            | PanelCommand::SelectionMade { .. }
            | PanelCommand::ChecklistDone { .. }
            | PanelCommand::ChecklistButton { .. }
            | PanelCommand::InputSubmitted { .. }
            | PanelCommand::Confirmed { .. }
            | PanelCommand::RefreshAiConnection => CommandResult::None,
        }
    }

    fn needs_close_confirmation(&self) -> Option<String> {
        // FileManager doesn't store critical state by itself
        // Pending batch operations are checked in has_panels_requiring_confirmation()
        None
    }

    fn captures_escape(&self) -> bool {
        // Capture Escape when the inline content bar is open (Esc closes the
        // bar), or there's a pending VFS operation or active selection.
        self.search_bar.is_some()
            || self.vfs.has_pending_operation()
            || !self.selection.items.is_empty()
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        self.on_tick()
    }

    fn to_state(&self, _project_dir: &std::path::Path) -> Option<PanelState> {
        // Save file manager with current directory path or VFS URL
        let path_or_url = self.display_path(); // Returns VFS URL for remote, local path for local

        // Defensive check: ensure remote paths include protocol
        if self.is_remote() && !path_or_url.contains("://") {
            log::warn!(
                "Layout save WARNING: Remote path missing protocol. VfsPath details: protocol={:?}, host={:?}, path={:?}",
                self.vfs.current_path().protocol,
                self.vfs.current_path().host,
                self.vfs.current_path().path
            );

            // Try to reconstruct the URL manually
            let vfs_path = self.vfs.current_path();
            let reconstructed = if vfs_path.protocol.is_remote() {
                let url = vfs_path.to_url_string();
                log::info!("Reconstructed URL: {}", url);
                url
            } else {
                log::error!("VfsPath.protocol is not remote but is_remote() returned true!");
                path_or_url
            };

            Some(PanelState::FileManager {
                path_or_url: reconstructed,
            })
        } else {
            Some(PanelState::FileManager { path_or_url })
        }
    }

    fn get_working_directory(&self) -> Option<PathBuf> {
        Some(self.current_path.clone())
    }

    fn get_working_directory_display(&self) -> Option<String> {
        // For remote paths, return the full URL; for local paths, return the path string
        Some(self.display_path())
    }

    fn command_context(&self) -> termide_core::CommandContext {
        if self.is_remote() {
            return termide_core::CommandContext::default();
        }
        let file = self
            .entry_under_cursor()
            .filter(|te| te.file_entry.name != "..")
            .map(|te| te.full_path.clone());
        termide_core::CommandContext {
            file,
            files: self.get_selected_paths(),
            line: None,
            col: None,
        }
    }
}

// Additional methods used by app layer (not part of Panel trait)
impl FileManager {
    /// Take modal window request (if any).
    pub fn take_modal_request(&mut self) -> Option<(PendingAction, ActiveModal)> {
        self.modal_request.take()
    }

    /// Set newly created item name for cursor navigation after reload
    pub fn set_newly_created(&mut self, name: String) {
        self.navigation.set_newly_created(name);
    }

    /// Show an information modal with a message and OK button.
    fn show_info_modal(&mut self, title: &str, message: &str) {
        let t = termide_i18n::t();
        let modal = InfoActionModal::new(
            title,
            vec![("".to_string(), message.to_string())],
            vec![ActionButton::new(t.modal_ok(), "ok")],
        );
        self.modal_request = Some((
            PendingAction::VfsMessage,
            ActiveModal::InfoAction(Box::new(modal)),
        ));
    }

    /// Show the dead-remote-session recovery dialog. The buttons report their
    /// id back through `PendingAction::ConnectionLost`, whose ticket the app
    /// matches with [`Self::raised_connection_question`] to route the answer
    /// to [`Self::reconnect_remote`] / [`Self::switch_to_local_home`] / panel
    /// close of this panel. Dismissing (Esc) leaves the panel on its last
    /// listing.
    fn show_connection_error_modal(&mut self, message: &str) {
        static NEXT_TICKET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let ticket = NEXT_TICKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.connection_question = Some(ticket);
        let t = termide_i18n::t();
        let modal = InfoActionModal::new(
            t.connection_error_title(),
            vec![("".to_string(), message.to_string())],
            vec![
                ActionButton::new(t.vfs_reconnect(), "reconnect"),
                ActionButton::new(t.vfs_open_local(), "go_local"),
                ActionButton::new(t.vfs_close_panel(), "close"),
            ],
        );
        self.modal_request = Some((
            PendingAction::ConnectionLost { ticket },
            ActiveModal::InfoAction(Box::new(modal)),
        ));
    }

    /// Whether this panel raised the connection-lost dialog `ticket` and
    /// has not been answered for it.
    pub fn raised_connection_question(&self, ticket: u64) -> bool {
        self.connection_question == Some(ticket)
    }

    /// Ask whether to trust the SSH server key that stopped the connection
    /// to `url`. Cancel is preselected, so Enter alone connects nothing; the
    /// answer comes back through `PendingAction::HostKey` to
    /// [`Self::answer_host_key`].
    fn request_host_key_decision(&mut self, url: String, key: termide_vfs::HostKey) {
        let t = termide_i18n::t();
        let host = key.known_as.clone();
        let modal = InfoActionModal::new(
            t.vfs_host_key_title(),
            vec![
                (String::new(), t.vfs_host_key_unknown(&host)),
                (t.vfs_host_key_host().to_string(), host.clone()),
                (t.vfs_host_key_type().to_string(), key.algorithm.clone()),
                (
                    t.vfs_host_key_fingerprint().to_string(),
                    key.fingerprint.clone(),
                ),
            ],
            vec![
                ActionButton::new(t.vfs_host_key_remember(), HostKeyAnswer::REMEMBER),
                ActionButton::new(t.vfs_host_key_once(), HostKeyAnswer::ONCE),
                ActionButton::new(t.ui_cancel(), HostKeyAnswer::CANCEL),
            ],
        )
        .with_selected_button(2);
        self.modal_request = Some((
            PendingAction::HostKey {
                url,
                fingerprint: key.fingerprint,
            },
            ActiveModal::InfoAction(Box::new(modal)),
        ));
    }

    /// Answer the unknown-host-key question for `url`. Returns `false` when
    /// this panel is not waiting on the key with `fingerprint`. A key that
    /// cannot be recorded is reported and nothing is connected.
    pub fn answer_host_key(&mut self, url: &str, fingerprint: &str, answer: HostKeyAnswer) -> bool {
        match self.vfs.answer_host_key(url, fingerprint, answer) {
            None => false,
            Some(Ok(())) => {
                if answer != HostKeyAnswer::Cancel {
                    self.navigation.prepare_for_going_down();
                }
                true
            }
            Some(Err(e)) => {
                let t = termide_i18n::t();
                self.show_info_modal(t.connection_error_title(), &e.to_string());
                true
            }
        }
    }

    /// Ask for the password of the encrypted archive whose root is `archive`;
    /// `wrong` says the last one was rejected.
    fn request_archive_password(&mut self, archive: termide_vfs::VfsPath, wrong: bool) {
        let t = termide_i18n::t();
        let name = archive
            .container()
            .and_then(|c| c.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let prompt = if wrong {
            t.fm_archive_password_wrong(&name)
        } else {
            t.fm_archive_password_prompt(&name)
        };
        let modal =
            termide_modal::InputModal::new(t.modal_archive_password_title(), &prompt).password();
        self.archive_password_for = Some(archive.clone());
        self.modal_request = Some((
            PendingAction::ArchivePassword { archive },
            ActiveModal::Input(Box::new(modal)),
        ));
    }

    /// Whether this panel asked for the password of `archive` and has not
    /// been given one yet.
    pub fn awaits_archive_password(&self, archive: &termide_vfs::VfsPath) -> bool {
        self.archive_password_for.as_ref() == Some(archive)
    }

    /// Open the encrypted archive whose root is `archive` with `password`,
    /// the answer to [`Self::request_archive_password`].
    pub fn open_archive_with_password(&mut self, archive: termide_vfs::VfsPath, password: String) {
        self.archive_password_for = None;
        self.navigation.prepare_for_going_down();
        self.vfs.enter_archive_with_password(archive, password);
    }

    /// Show (`Some`) or clear work on this panel's server that runs
    /// elsewhere, in the title with a spinner.
    pub fn set_busy_note(&mut self, note: Option<String>) {
        self.busy_note = note;
    }

    /// The note [`Self::set_busy_note`] put up, if any.
    pub fn busy_note(&self) -> Option<&str> {
        self.busy_note.as_deref()
    }

    /// Reconnect the current remote path with a fresh session (drops the dead
    /// provider first). Driven by the recovery dialog's "Reconnect" button.
    pub fn reconnect_remote(&mut self) {
        self.connection_question = None;
        self.vfs.reconnect();
    }

    /// Drop the remote connection and show the local home directory. Driven by
    /// the recovery dialog's "Open home (local)" button.
    pub fn switch_to_local_home(&mut self) {
        self.connection_question = None;
        self.vfs.disconnect(); // evicts the provider and sets the local home path
        self.current_path = self.vfs.path_buf();
        let _ = self.load_directory();
    }
}

impl Default for FileManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
