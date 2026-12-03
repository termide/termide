//! File manager panel for termide.
//!
//! Provides a smart file manager with git integration, drag selection, and file operations.

mod background;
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
use termide_ui::{IndexClickTracker, ScrollBar};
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
    /// Memo of the last directory whose immediate child count was read for the
    /// status bar: `(path, count)`. Avoids a `read_dir` on every redraw while
    /// the cursor stays on the same folder; refreshed when it moves.
    dir_item_count_memo: std::cell::RefCell<Option<(PathBuf, usize)>>,
    /// Memo of what the status bar last read of a local file under the
    /// cursor (`lstat`, `stat`, `readlink`, the owner's and group's names),
    /// by path: each is a call that can hang on a stalled mount or a slow
    /// directory service, and the bar is drawn every frame. Forgotten when
    /// the listing is read again.
    local_info_memo: std::cell::RefCell<Option<(PathBuf, Option<file_info::LocalInfo>)>>,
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
            dir_item_count_memo: Default::default(),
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
                self.scroll_offset,
                content_height,
                self.visible_count(),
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

    fn reload(&mut self) -> anyhow::Result<()> {
        // Reload directory contents (preserving selection)
        self.reload_directory()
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
mod tests {
    use super::*;
    use tempfile::TempDir;
    use termide_core::{CommandResult, Panel, PanelCommand};

    fn create_file_manager_in_temp() -> (FileManager, TempDir) {
        let temp_dir = TempDir::new().unwrap();
        let fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        (fm, temp_dir)
    }

    /// The temp directory as the panel reports it.
    ///
    /// `FileManager` canonicalizes the path it is given, and on macOS the
    /// temp directory lives under `/var`, a symlink to `/private/var`. Compare
    /// against the raw `TempDir::path()` and the assertion fails there while
    /// passing on Linux, where `/tmp` is a real directory.
    fn canonical_temp_path(temp_dir: &TempDir) -> std::path::PathBuf {
        dunce::canonicalize(temp_dir.path()).unwrap()
    }

    /// The row shown while a directory is still being listed stands for no
    /// file: Enter, F3, F4 and Shift+Enter must not open it, and selection
    /// and batch operations must not pick it up.
    /// The unknown-key question names host, key type and fingerprint and
    /// answers through `PendingAction::HostKey`; an answer for a key this
    /// panel is not waiting on is left for another panel.
    #[test]
    fn an_unknown_host_key_is_put_to_the_user() {
        let temp_dir = TempDir::new().unwrap();
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        let key = termide_vfs::HostKey {
            host: "example.com".to_string(),
            port: 2222,
            user: "u".to_string(),
            known_as: "[example.com]:2222".to_string(),
            algorithm: "ssh-ed25519".to_string(),
            fingerprint: "SHA256:Zm9vYmFy".to_string(),
            openssh: String::new(),
        };
        fm.request_host_key_decision("sftp://example.com:2222/".to_string(), key);

        let (action, modal) = fm.modal_request.take().expect("a question");
        match action {
            PendingAction::HostKey { url, fingerprint } => {
                assert_eq!(url, "sftp://example.com:2222/");
                assert_eq!(fingerprint, "SHA256:Zm9vYmFy");
            }
            other => panic!("unexpected action {other:?}"),
        }
        let ActiveModal::InfoAction(modal) = modal else {
            panic!("an info modal with buttons");
        };
        let text = modal.message_text();
        for part in ["[example.com]:2222", "ssh-ed25519", "SHA256:Zm9vYmFy"] {
            assert!(text.contains(part), "{part} missing from {text}");
        }

        assert!(!fm.answer_host_key(
            "sftp://example.com:2222/",
            "SHA256:Zm9vYmFy",
            HostKeyAnswer::Remember
        ));
    }

    #[test]
    fn the_listing_placeholder_is_no_file() {
        let temp_dir = TempDir::new().unwrap();
        std::fs::create_dir(temp_dir.path().join("sub")).unwrap();
        std::fs::write(temp_dir.path().join("sub/a.txt"), "x").unwrap();
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        // The listing is read on a worker thread; apply it as `tick()` would.
        fm.load_directory().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !fm.check_async_reload() {
            assert!(
                std::time::Instant::now() < deadline,
                "listing never arrived"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let sub = fm.find_entry_index("sub").unwrap();
        // Expanding lists on a worker thread too, and nothing applies that
        // listing here, so the placeholder stays.
        fm.expand_dir(sub);
        let placeholder = sub + 1;
        assert!(
            fm.tree_entry_at(placeholder)
                .is_some_and(|te| te.is_loading),
            "the listing is still pending"
        );

        fm.selected = placeholder;
        assert!(fm.enter().is_none());
        assert!(fm.edit_file().is_none());
        assert!(fm.view_file().is_none());
        assert!(fm.open_external().is_none());
        assert!(fm.get_selected_paths().is_empty());

        fm.select_all();
        assert!(!fm.selection.items.contains(&placeholder));
        assert!(fm
            .get_selected_paths()
            .iter()
            .all(|p| !p.ends_with("__loading__")));
    }

    /// The status bar is drawn every frame; what it shows of the file under
    /// the cursor is read from the file system once, and again only with
    /// the next listing.
    #[test]
    fn the_status_bar_reads_a_file_once_per_listing() {
        let temp_dir = TempDir::new().unwrap();
        let file = temp_dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.selected = fm.find_entry_index("a.txt").unwrap();
        let size = || fm.get_current_file_info().unwrap().size;
        let first = size();

        std::fs::write(&file, "x".repeat(4096)).unwrap();
        assert_eq!(size(), first, "read again before the listing was");

        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.selected = fm.find_entry_index("a.txt").unwrap();
        assert_ne!(fm.get_current_file_info().unwrap().size, first);
    }

    fn wait_for_local_listing(fm: &mut FileManager) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !fm.check_async_reload() {
            assert!(
                std::time::Instant::now() < deadline,
                "listing never arrived"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn wait_for_vfs(fm: &mut FileManager) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while fm.vfs.has_pending_operation() {
            assert!(std::time::Instant::now() < deadline, "VFS never answered");
            fm.on_tick();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn names(fm: &FileManager) -> Vec<String> {
        (0..fm.visible_count())
            .filter_map(|i| fm.entry_at(i).map(|e| e.name.clone()))
            .collect()
    }

    /// A symlink in the selection keeps the copy on the text path: the file
    /// flavor resolves to the real path, so publishing it would deliver the
    /// target under the target's name. A plain selection takes the flavor.
    #[cfg(unix)]
    #[test]
    fn a_selected_symlink_keeps_the_copy_as_text() {
        let temp_dir = TempDir::new().unwrap();
        std::fs::write(temp_dir.path().join("real.txt"), "x").unwrap();
        std::fs::write(temp_dir.path().join("plain.txt"), "y").unwrap();
        std::os::unix::fs::symlink(
            temp_dir.path().join("real.txt"),
            temp_dir.path().join("link.txt"),
        )
        .unwrap();

        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        // Cursor on a plain file: no link in play, the flavor is taken.
        fm.selected = fm.find_entry_index("plain.txt").unwrap();
        assert!(!fm.selection_has_symlink());

        // Cursor on the link: the panel sees it as a link, not its target.
        fm.selected = fm.find_entry_index("link.txt").unwrap();
        assert!(fm.selection_has_symlink(), "the cursor sits on a symlink");

        // A multi-selection holding the link reports it too.
        fm.clear_selection();
        fm.selection
            .select(fm.find_entry_index("plain.txt").unwrap());
        fm.selection
            .select(fm.find_entry_index("link.txt").unwrap());
        assert!(fm.selection_has_symlink());

        // Without the link, the multi-selection takes the flavor.
        fm.clear_selection();
        fm.selection
            .select(fm.find_entry_index("plain.txt").unwrap());
        fm.selection
            .select(fm.find_entry_index("real.txt").unwrap());
        assert!(!fm.selection_has_symlink());
    }

    /// `Cmd+V` reaches the panel as a bracketed paste, not as `Paste`: the
    /// terminal emulator answers the key and types the clipboard's text. When
    /// that text names real files the panel must offer the copy, and say
    /// which files — the count alone left the confirmation nameless.
    #[test]
    fn a_pasted_path_copies_the_file_and_names_it() {
        let temp_dir = TempDir::new().unwrap();
        let dir = canonical_temp_path(&temp_dir);
        std::fs::write(dir.join("report.pdf"), "x").unwrap();

        let mut fm = FileManager::new_with_path(dir.clone());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        let pasted = dir.join("report.pdf").display().to_string();
        let result = fm.handle_command(PanelCommand::PasteText {
            text: pasted.clone(),
        });
        assert!(
            matches!(result, CommandResult::Handled(true)),
            "a pasted path must be taken as a file paste"
        );

        let (action, modal) = fm.modal_request.take().expect("a confirmation");
        match action {
            PendingAction::CopyPath {
                sources,
                target_directory,
                ..
            } => {
                assert_eq!(sources, [dir.join("report.pdf")]);
                assert_eq!(target_directory, Some(dir.clone()));
            }
            other => panic!("expected a copy, got {other:?}"),
        }

        let message = match modal {
            ActiveModal::Confirm(m) => m.message().to_string(),
            other => panic!("expected a confirmation, got {other:?}"),
        };
        assert!(
            message.contains("report.pdf"),
            "the confirmation must name the file, got {message:?}"
        );
    }

    /// Prose pasted into the panel is not a file: the key falls through
    /// untouched, so it stays available to whatever handles keys next.
    #[test]
    fn pasted_prose_is_not_taken_as_a_file() {
        let temp_dir = TempDir::new().unwrap();
        let dir = canonical_temp_path(&temp_dir);
        let mut fm = FileManager::new_with_path(dir.clone());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        let result = fm.handle_command(PanelCommand::PasteText {
            text: "a sentence, not a path".to_string(),
        });
        assert!(
            matches!(result, CommandResult::Handled(false)),
            "prose must fall through"
        );
        assert!(fm.modal_request.is_none(), "no copy was offered");
    }

    /// A cut that is still on the clipboard pastes as a move, and the
    /// confirmation has to say so — Yes deletes the sources here, so a dialog
    /// reading "Copy" would be asking about the wrong operation.
    #[test]
    fn a_pasted_cut_moves_and_the_confirmation_says_move() {
        let temp_dir = TempDir::new().unwrap();
        let dir = canonical_temp_path(&temp_dir);
        std::fs::write(dir.join("report.pdf"), "x").unwrap();

        let mut fm = FileManager::new_with_path(dir.clone());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        let path = dir.join("report.pdf");
        termide_ui::clipboard::mark_cut(std::slice::from_ref(&path));

        let result = fm.handle_command(PanelCommand::PasteText {
            text: path.display().to_string(),
        });
        assert!(
            matches!(result, CommandResult::Handled(true)),
            "the paste must be taken"
        );

        let (action, modal) = fm.modal_request.take().expect("a confirmation");
        match action {
            PendingAction::MovePath {
                sources,
                target_directory,
            } => {
                assert_eq!(sources, std::slice::from_ref(&path));
                assert_eq!(target_directory, Some(dir.clone()));
            }
            other => panic!("expected a move, got {other:?}"),
        }

        let message = match modal {
            ActiveModal::Confirm(m) => m.message().to_string(),
            other => panic!("expected a confirmation, got {other:?}"),
        };
        assert!(
            message.contains("report.pdf"),
            "the confirmation must name the file, got {message:?}"
        );
        let t = termide_i18n::t();
        assert_eq!(
            message,
            t.fm_paste_move_confirm(1, "report.pdf", &dir.display().to_string()),
            "the confirmation must carry the move wording"
        );
    }

    /// A cut inside an archive cannot move anything — `MovePath` takes local
    /// paths — so it must refuse rather than hand back a cut that pastes as a
    /// copy. Refusing also means no marker survives: a stale marker over paths
    /// the panel cannot move would delete local files that merely share them.
    #[test]
    fn cutting_inside_an_archive_refuses_and_marks_nothing() {
        use std::io::Write;
        let temp_dir = TempDir::new().unwrap();
        let archive = temp_dir.path().join("pack.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        zip.start_file("inner.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();

        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        fm.selected = fm.find_entry_index("pack.zip").unwrap();
        assert!(fm.enter().is_none());
        wait_for_vfs(&mut fm);
        assert!(fm.vfs.at_archive_root(), "the panel is inside the archive");

        fm.selected = fm.find_entry_index("inner.txt").unwrap();
        // What the cut would have published — an in-archive path that also
        // names a plausible local file, which is exactly the danger.
        let would_cut = fm.get_selected_paths();
        assert_eq!(would_cut, [PathBuf::from("/inner.txt")]);
        fm.handle_command(PanelCommand::Cut);

        // The refusal has to name the reason. An empty or generic modal would
        // look like a refusal and still leave the user guessing.
        let (action, modal) = fm.modal_request.take().expect("the refusal is said");
        assert!(matches!(action, PendingAction::VfsMessage));
        match modal {
            ActiveModal::InfoAction(m) => assert_eq!(
                m.message_text(),
                termide_i18n::t().fm_archive_read_only(),
                "the refusal must carry the archive read-only text"
            ),
            other => panic!("expected an info modal, got {other:?}"),
        }
        assert!(
            !termide_ui::clipboard::is_cut(&would_cut),
            "a refused cut must leave no marker over the paths it would publish"
        );
    }

    /// Inside an archive `current_path` is `/` plus the inner path: a search
    /// there would walk the local disk from `/`, and a replace rewrite it.
    #[test]
    fn searching_inside_an_archive_refuses_and_opens_no_bar() {
        use std::io::Write;
        let temp_dir = TempDir::new().unwrap();
        let archive = temp_dir.path().join("pack.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        zip.start_file("inner.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();

        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.selected = fm.find_entry_index("pack.zip").unwrap();
        assert!(fm.enter().is_none());
        wait_for_vfs(&mut fm);
        assert!(fm.vfs.at_archive_root(), "the panel is inside the archive");

        for command in [
            keyboard::FmCommand::Search,
            keyboard::FmCommand::SearchContent,
            keyboard::FmCommand::SearchReplace,
        ] {
            let name = format!("{command:?}");
            fm.execute_command(command);
            assert!(fm.search_bar.is_none(), "{name} opened a search bar");
            let (_, modal) = fm.modal_request.take().expect("the refusal is said");
            // A replace is refused earlier, as a change to a read-only archive.
            let expected = if name == "SearchReplace" {
                termide_i18n::t().fm_archive_read_only()
            } else {
                termide_i18n::t().fm_search_local_only()
            };
            match modal {
                ActiveModal::InfoAction(m) => assert_eq!(m.message_text(), expected),
                other => panic!("expected an info modal, got {other:?}"),
            }
        }
    }

    /// A relative path resolves against the process working directory, not
    /// the panel's, so `exists()` can match some unrelated file and paste it
    /// under the wrong name. Only absolute paths are taken as files.
    #[test]
    fn a_pasted_relative_path_is_not_taken_as_a_file() {
        let temp_dir = TempDir::new().unwrap();
        let dir = canonical_temp_path(&temp_dir);

        let mut fm = FileManager::new_with_path(dir.clone());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        // The bug this guards is silent unless the relative name really does
        // resolve somewhere: assert that it does, and that the panel still
        // refuses it. `Cargo.toml` exists in the crate directory the test
        // runs from, but not in the panel's directory.
        let relative = "Cargo.toml";
        assert!(
            std::path::Path::new(relative).exists(),
            "precondition: this name must resolve outside the panel"
        );
        assert!(!dir.join(relative).exists());

        let result = fm.handle_command(PanelCommand::PasteText {
            text: relative.to_string(),
        });
        assert!(
            matches!(result, CommandResult::Handled(false)),
            "a relative path must fall through rather than resolve elsewhere"
        );
        assert!(fm.modal_request.is_none(), "no copy was offered");
    }

    /// With the search bar open the same keystroke is query text, so the
    /// panel must not spend it on a copy even when it names a real file.
    #[test]
    fn a_pasted_path_goes_into_the_open_search_bar() {
        let temp_dir = TempDir::new().unwrap();
        let dir = canonical_temp_path(&temp_dir);
        std::fs::write(dir.join("report.pdf"), "x").unwrap();

        let mut fm = FileManager::new_with_path(dir.clone());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        fm.open_name_bar();
        let pasted = dir.join("report.pdf").display().to_string();
        let result = fm.handle_command(PanelCommand::PasteText {
            text: pasted.clone(),
        });
        assert!(
            matches!(result, CommandResult::Handled(true)),
            "the search bar owns the paste"
        );
        assert_eq!(fm.search_bar.as_ref().unwrap().find_text(), pasted);
        assert!(fm.modal_request.is_none(), "no copy was offered");
    }

    /// While the bar's field is focused, Ctrl+C/X/V edit the query and the
    /// search follows; they leave the file clipboard alone.
    #[test]
    fn clipboard_commands_edit_the_focused_search_bar() {
        termide_ui::clipboard::use_fake_clipboard("report");
        let temp_dir = TempDir::new().unwrap();
        let dir = canonical_temp_path(&temp_dir);
        std::fs::write(dir.join("report.pdf"), "x").unwrap();

        let mut fm = FileManager::new_with_path(dir.clone());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.open_name_bar();

        let result = fm.handle_command(PanelCommand::Paste);
        assert!(matches!(result, CommandResult::Handled(true)));
        assert_eq!(fm.search_bar.as_ref().unwrap().find_text(), "report");
        assert!(fm.file_search.is_some(), "the paste ran the search");
        assert!(fm.modal_request.is_none(), "no file paste was offered");

        fm.handle_search_bar_key(termide_core::KeyChord::identity(
            crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('a'),
                crossterm::event::KeyModifiers::CONTROL,
            ),
        ));
        let result = fm.handle_command(PanelCommand::Cut);
        assert!(matches!(result, CommandResult::Handled(true)));
        assert_eq!(fm.search_bar.as_ref().unwrap().find_text(), "");
        assert!(
            fm.file_search.is_none(),
            "an empty query clears the results"
        );
        assert_eq!(termide_ui::clipboard::paste().as_deref(), Some("report"));
    }

    /// Enter on an archive browses it like a directory; `..` at its root
    /// comes back with the cursor on the archive; nothing inside can be
    /// changed.
    #[test]
    fn an_archive_opens_like_a_directory_and_is_read_only() {
        use std::io::Write;
        let temp_dir = TempDir::new().unwrap();
        let archive = temp_dir.path().join("pack.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        zip.start_file("docs/readme.md", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"hi").unwrap();
        zip.finish().unwrap();
        std::fs::write(temp_dir.path().join("other.txt"), "x").unwrap();

        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        fm.selected = fm.find_entry_index("pack.zip").unwrap();
        assert!(fm.enter().is_none(), "an archive is not opened as a file");
        wait_for_vfs(&mut fm);
        assert!(fm.vfs.at_archive_root());
        assert_eq!(names(&fm), ["..", "docs"]);

        fm.execute_command(keyboard::FmCommand::DeleteFiles);
        assert!(
            matches!(
                fm.modal_request.take(),
                Some((PendingAction::VfsMessage, ActiveModal::InfoAction(_)))
            ),
            "a read-only notice, not a delete confirmation"
        );

        fm.selected = fm.find_entry_index("..").unwrap();
        assert!(fm.enter().is_none());
        assert!(fm.vfs.is_local());
        wait_for_local_listing(&mut fm);
        assert_eq!(fm.current_path, canonical_temp_path(&temp_dir));
        assert_eq!(
            fm.entry_at(fm.selected).map(|e| e.name.as_str()),
            Some("pack.zip"),
            "the cursor comes back to the archive"
        );
    }

    /// `delete` asks to move the selection to the trash and starts on "Yes";
    /// `delete_permanently` asks to delete it for good and starts on "No".
    #[test]
    fn delete_goes_to_the_trash_and_delete_permanently_does_not() {
        use termide_modal::{Modal, ModalResult};
        let enter = || {
            termide_core::KeyChord::identity(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Enter,
                crossterm::event::KeyModifiers::NONE,
            ))
        };
        let temp_dir = TempDir::new().unwrap();
        std::fs::write(temp_dir.path().join("a.txt"), "x").unwrap();
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.selected = fm.find_entry_index("a.txt").unwrap();

        fm.execute_command(keyboard::FmCommand::DeleteFiles);
        let Some((PendingAction::TrashPath { paths }, ActiveModal::Confirm(mut modal))) =
            fm.modal_request.take()
        else {
            panic!("a trash confirmation");
        };
        assert_eq!(paths.len(), 1);
        assert!(paths[0].ends_with("a.txt"));
        assert!(matches!(
            modal.handle_key(enter()).unwrap(),
            Some(ModalResult::Confirmed(true))
        ));

        fm.execute_command(keyboard::FmCommand::DeletePermanently);
        let Some((PendingAction::DeletePath { .. }, ActiveModal::Confirm(mut modal))) =
            fm.modal_request.take()
        else {
            panic!("a delete confirmation");
        };
        assert!(matches!(
            modal.handle_key(enter()).unwrap(),
            Some(ModalResult::Confirmed(false))
        ));
    }

    /// An archive inside an archive opens with Enter too, and `..` walks
    /// back out one level at a time, the cursor landing on what was left.
    #[test]
    fn a_nested_archive_opens_and_is_left_level_by_level() {
        use std::io::Write;
        fn zip_with(path: &std::path::Path, name: &str, data: &[u8]) {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(data).unwrap();
            zip.finish().unwrap();
        }
        let temp_dir = TempDir::new().unwrap();
        let inner = temp_dir.path().join("inner.zip");
        zip_with(&inner, "deep/readme.md", b"hi");
        let outer = temp_dir.path().join("outer.zip");
        zip_with(&outer, "inner.zip", &std::fs::read(&inner).unwrap());
        std::fs::remove_file(&inner).unwrap();

        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);

        fm.selected = fm.find_entry_index("outer.zip").unwrap();
        fm.enter();
        wait_for_vfs(&mut fm);
        assert_eq!(names(&fm), ["..", "inner.zip"]);

        fm.selected = fm.find_entry_index("inner.zip").unwrap();
        fm.enter();
        wait_for_vfs(&mut fm);
        assert_eq!(names(&fm), ["..", "deep"]);
        assert!(fm.vfs.current_path().container().unwrap().is_archive());

        fm.selected = fm.find_entry_index("..").unwrap();
        fm.enter();
        wait_for_vfs(&mut fm);
        assert_eq!(names(&fm), ["..", "inner.zip"]);
        assert_eq!(
            fm.entry_at(fm.selected).map(|e| e.name.as_str()),
            Some("inner.zip")
        );

        fm.selected = fm.find_entry_index("..").unwrap();
        fm.enter();
        wait_for_local_listing(&mut fm);
        assert!(fm.vfs.is_local());
        assert_eq!(
            fm.entry_at(fm.selected).map(|e| e.name.as_str()),
            Some("outer.zip")
        );
    }

    /// An encrypted archive asks for its password, asks again after a wrong
    /// one, and opens with the right one.
    #[test]
    fn an_encrypted_archive_asks_for_its_password() {
        use std::io::Write;
        let temp_dir = TempDir::new().unwrap();
        let archive = temp_dir.path().join("locked.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        zip.start_file(
            "secret.txt",
            zip::write::SimpleFileOptions::default()
                .with_aes_encryption(zip::AesMode::Aes256, "hunter2"),
        )
        .unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();

        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        let asked = |fm: &mut FileManager| match fm.modal_request.take() {
            Some((PendingAction::ArchivePassword { archive }, ActiveModal::Input(_))) => archive,
            other => panic!(
                "expected a password prompt, got {:?}",
                other.map(|(a, _)| a)
            ),
        };

        fm.selected = fm.find_entry_index("locked.zip").unwrap();
        fm.enter();
        wait_for_vfs(&mut fm);
        fm.on_tick();
        let root = asked(&mut fm);
        assert!(fm.vfs.is_local(), "the panel stays in the directory");
        // The answer is routed to the panel that asked, whichever has the
        // focus when a waiting question finally shows.
        assert!(fm.awaits_archive_password(&root));

        fm.open_archive_with_password(root.clone(), "wrong".to_string());
        assert!(!fm.awaits_archive_password(&root), "answered");
        wait_for_vfs(&mut fm);
        fm.on_tick();
        let root = asked(&mut fm);

        fm.open_archive_with_password(root, "hunter2".to_string());
        wait_for_vfs(&mut fm);
        assert_eq!(names(&fm), ["..", "secret.txt"]);
    }

    /// P offers an archive next to the selection in every writable format;
    /// inside an archive it is refused instead.
    #[test]
    fn pack_prompts_for_an_archive_next_to_the_selection() {
        let temp_dir = TempDir::new().unwrap();
        std::fs::create_dir(temp_dir.path().join("docs")).unwrap();
        std::fs::write(temp_dir.path().join("report.pdf"), "x").unwrap();
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        let dir = canonical_temp_path(&temp_dir);

        fm.selected = fm.find_entry_index("report.pdf").unwrap();
        fm.execute_command(keyboard::FmCommand::Pack);
        match fm.modal_request.take() {
            Some((
                PendingAction::PackPaths { sources, level },
                ActiveModal::EditableSelect(modal),
            )) => {
                assert_eq!(sources, [dir.join("report.pdf")]);
                assert_eq!(modal.value(), dir.join("report.zip").display().to_string());
                // The compression row starts at the level the action holds.
                assert_eq!(level, termide_vfs::archive::pack::CompressionLevel::Normal);
                assert_eq!(
                    modal
                        .choice_index()
                        .map(|i| termide_vfs::archive::pack::CompressionLevel::ALL[i]),
                    Some(level)
                );
            }
            other => panic!("expected the pack prompt, got {:?}", other.map(|(a, _)| a)),
        }

        fm.selected = fm.find_entry_index("docs").unwrap();
        fm.execute_command(keyboard::FmCommand::Pack);
        match fm.modal_request.take() {
            Some((PendingAction::PackPaths { .. }, ActiveModal::EditableSelect(modal))) => {
                assert_eq!(modal.value(), dir.join("docs.zip").display().to_string());
            }
            other => panic!("expected the pack prompt, got {:?}", other.map(|(a, _)| a)),
        }

        fm.vfs.set_path(termide_vfs::VfsPath::archive(
            termide_vfs::VfsPath::local(dir.join("a.zip")),
            "/",
        ));
        fm.execute_command(keyboard::FmCommand::Pack);
        assert!(matches!(
            fm.modal_request.take(),
            Some((PendingAction::VfsMessage, ActiveModal::InfoAction(_)))
        ));
    }

    /// Each connection-lost dialog carries a ticket only the panel that
    /// raised it answers to, so a dialog answered after the focus moved
    /// still reaches it; answering clears it.
    #[test]
    fn a_connection_lost_dialog_names_the_panel_that_raised_it() {
        let temp_dir = TempDir::new().unwrap();
        let mut first = FileManager::new_with_path(temp_dir.path().to_path_buf());
        let mut second = FileManager::new_with_path(temp_dir.path().to_path_buf());
        let ticket_of = |fm: &mut FileManager| match fm.take_modal_request() {
            Some((PendingAction::ConnectionLost { ticket }, ActiveModal::InfoAction(_))) => ticket,
            other => panic!(
                "expected the recovery dialog, got {:?}",
                other.map(|(a, _)| a)
            ),
        };

        first.show_connection_error_modal("gone");
        let a = ticket_of(&mut first);
        second.show_connection_error_modal("gone");
        let b = ticket_of(&mut second);

        assert_ne!(a, b);
        assert!(first.raised_connection_question(a));
        assert!(!first.raised_connection_question(b));
        assert!(second.raised_connection_question(b));
        assert!(!second.raised_connection_question(a));

        second.switch_to_local_home();
        assert!(!second.raised_connection_question(b), "answered");
        assert!(first.raised_connection_question(a));
    }

    /// Alt+F9 hands the app the archives in the selection, leaving the rest
    /// out, and says so when there is none.
    #[test]
    fn unpack_asks_for_the_selected_archives_only() {
        let temp_dir = TempDir::new().unwrap();
        std::fs::write(temp_dir.path().join("a.zip"), "x").unwrap();
        std::fs::write(temp_dir.path().join("b.tar.gz"), "x").unwrap();
        std::fs::write(temp_dir.path().join("notes.txt"), "x").unwrap();
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        let dir = canonical_temp_path(&temp_dir);

        fm.apply_selection_mask("*", true);
        fm.execute_command(keyboard::FmCommand::Unpack);
        match fm.modal_request.take() {
            Some((PendingAction::UnpackArchives { mut archives }, _)) => {
                archives.sort();
                assert_eq!(archives, [dir.join("a.zip"), dir.join("b.tar.gz")]);
            }
            other => panic!(
                "expected an unpack request, got {:?}",
                other.map(|(a, _)| a)
            ),
        }

        fm.clear_selection();
        fm.selected = fm.find_entry_index("notes.txt").unwrap();
        fm.execute_command(keyboard::FmCommand::Unpack);
        assert!(matches!(
            fm.modal_request.take(),
            Some((PendingAction::VfsMessage, ActiveModal::InfoAction(_)))
        ));
    }

    /// A name that is not valid UTF-8 is shown lossily but its path keeps
    /// the real bytes, so operations reach the file and not `a\u{FFFD}`.
    #[cfg(unix)]
    #[test]
    fn non_utf8_names_keep_their_real_path() {
        use std::os::unix::ffi::OsStrExt;
        let raw = std::ffi::OsStr::from_bytes(b"a\xff").to_os_string();
        let fm = FileManager::new_with_path(PathBuf::from("/base"));
        let entry = FileEntry {
            name: raw.to_string_lossy().into_owned(),
            os_name: Some(raw.clone()),
            is_dir: false,
            is_symlink: false,
            is_executable: false,
            is_readonly: false,
            git_status: GitStatus::Unmodified,
            size: None,
            modified: None,
        };
        let tree = fm.build_top_level_tree(vec![entry]);
        assert_eq!(tree[0].file_entry.name, "a\u{FFFD}");
        assert_eq!(tree[0].full_path, PathBuf::from("/base").join(&raw));
    }

    /// End to end on a filesystem that stores arbitrary bytes (APFS does
    /// not, so macOS cannot create such a file).
    #[cfg(target_os = "linux")]
    #[test]
    fn listing_a_non_utf8_name_selects_the_real_file() {
        use std::os::unix::ffi::OsStrExt;
        let temp_dir = TempDir::new().unwrap();
        let raw = std::ffi::OsStr::from_bytes(b"a\xff");
        std::fs::write(temp_dir.path().join(raw), "x").unwrap();
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.selected = fm.find_entry_index("a\u{FFFD}").unwrap();
        assert_eq!(fm.get_selected_paths(), [temp_dir.path().join(raw)]);
    }

    /// `+` / `-` select and unselect by mask, files and `dir/` patterns
    /// apart; `*` inverts.
    #[test]
    fn mask_selection_and_inversion() {
        let temp_dir = TempDir::new().unwrap();
        std::fs::create_dir(temp_dir.path().join("src")).unwrap();
        for name in ["a.rs", "b.RS", "c.md"] {
            std::fs::write(temp_dir.path().join(name), "x").unwrap();
        }
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        let selected = |fm: &FileManager| {
            let mut names: Vec<String> = fm
                .get_selected_paths()
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };

        assert_eq!(fm.apply_selection_mask("*.rs", true), 2);
        assert_eq!(selected(&fm), ["a.rs", "b.RS"]);
        fm.apply_selection_mask("*/", true);
        assert_eq!(selected(&fm), ["a.rs", "b.RS", "src"]);
        fm.apply_selection_mask("b*", false);
        assert_eq!(selected(&fm), ["a.rs", "src"]);
        fm.execute_command(keyboard::FmCommand::InvertSelection);
        assert_eq!(selected(&fm), ["b.RS", "c.md"]);
    }

    /// A scrollbar drag must not be undone by the next render: the panel pulls
    /// `scroll_offset` back toward `selected` while drawing, so the command has
    /// to move the cursor into the new viewport as wheel scrolling does.
    #[test]
    fn set_scroll_offset_survives_the_next_render() {
        use ratatui::buffer::Buffer;

        let temp_dir = TempDir::new().unwrap();
        for i in 0..80 {
            std::fs::write(temp_dir.path().join(format!("f{i:03}.txt")), "x").unwrap();
        }
        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        let colors = termide_core::ThemeColors::from(&fm.cached_theme);
        let panel_config = termide_core::PanelConfig {
            tab_size: 4,
            word_wrap: false,
            show_line_numbers: false,
            show_hidden_files: false,
        };
        let area = Rect::new(0, 0, 30, 10);
        let ctx = RenderContext {
            theme: &colors,
            config: &panel_config,
            is_focused: true,
            panel_index: 0,
            terminal_width: 30,
            terminal_height: 12,
            border_right_x: Some(29),
            border_left_x: None,
            border_bottom_y: Some(11),
        };
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 12));
        fm.render(area, &mut buf, &ctx);

        fm.handle_command(PanelCommand::SetScrollOffset {
            axis: termide_core::ScrollAxis::Vertical,
            offset: 40,
        });
        assert_eq!(fm.scroll_offset, 40);
        assert!(
            fm.selected >= 40 && fm.selected < 40 + fm.visible_height.max(1),
            "cursor left outside the new viewport: selected={}, offset=40",
            fm.selected
        );

        fm.render(area, &mut buf, &ctx);
        assert_eq!(
            fm.scroll_offset, 40,
            "render pulled the scroll back to the cursor"
        );
    }

    /// Creating on an expanded directory must land inside it: its children
    /// are what the tree shows under the cursor. A collapsed directory at
    /// the same level keeps the "alongside the cursor" rule.
    #[test]
    fn create_directory_on_expanded_dir_lands_inside_it() {
        let (mut fm, temp_dir) = create_file_manager_in_temp();
        std::fs::create_dir(temp_dir.path().join("sub")).unwrap();
        std::fs::create_dir(temp_dir.path().join("other")).unwrap();
        // The listing is read on a worker thread; apply it before looking
        // rows up, as `tick()` would.
        let reload = |fm: &mut FileManager| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !fm.check_async_reload() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "listing never arrived"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        fm.load_directory().unwrap();
        reload(&mut fm);
        let vis_of = |fm: &FileManager, name: &str| {
            (0..fm.visible_indices.len())
                .find(|&i| fm.tree_entry_at(i).unwrap().file_entry.name == name)
                .unwrap()
        };

        let sub = vis_of(&fm, "sub");
        fm.expand_dir(sub);
        fm.selected = sub;
        fm.create_directory("inside".to_string()).unwrap();
        assert!(canonical_temp_path(&temp_dir).join("sub/inside").is_dir());
        reload(&mut fm);

        fm.selected = vis_of(&fm, "other");
        fm.create_directory("beside".to_string()).unwrap();
        assert!(canonical_temp_path(&temp_dir).join("beside").is_dir());
    }

    #[test]
    fn test_file_manager_new() {
        let (fm, temp_dir) = create_file_manager_in_temp();
        assert_eq!(fm.current_path(), canonical_temp_path(&temp_dir));
    }

    #[test]
    fn test_handle_command_get_fs_watch_info() {
        let (mut fm, temp_dir) = create_file_manager_in_temp();

        let result = fm.handle_command(PanelCommand::GetFsWatchInfo);
        if let CommandResult::FsWatchInfo {
            current_path,
            is_git_repo,
            ..
        } = result
        {
            assert_eq!(current_path, canonical_temp_path(&temp_dir));
            assert!(!is_git_repo);
        } else {
            panic!("Expected FsWatchInfo result");
        }
    }

    #[test]
    fn test_handle_command_set_fs_watch_root() {
        let (mut fm, _temp_dir) = create_file_manager_in_temp();

        let root = PathBuf::from("/some/root");
        let result = fm.handle_command(PanelCommand::SetFsWatchRoot {
            root: Some(root.clone()),
            is_git_repo: true,
        });
        assert!(matches!(result, CommandResult::None));

        // Verify the root was set
        let info = fm.handle_command(PanelCommand::GetFsWatchInfo);
        if let CommandResult::FsWatchInfo {
            watched_root,
            is_git_repo,
            ..
        } = info
        {
            assert_eq!(watched_root, Some(root));
            assert!(is_git_repo);
        }
    }

    #[test]
    fn test_handle_command_reload() {
        let (mut fm, _temp_dir) = create_file_manager_in_temp();

        let result = fm.handle_command(PanelCommand::Reload);
        assert!(result.needs_redraw());
    }

    #[test]
    fn test_handle_command_not_applicable() {
        let (mut fm, _temp_dir) = create_file_manager_in_temp();

        // Commands not applicable to FileManager should return None
        let result = fm.handle_command(PanelCommand::GetModificationStatus);
        assert!(matches!(result, CommandResult::None));
    }

    #[test]
    fn test_file_manager_panel_trait_title() {
        let (fm, temp_dir) = create_file_manager_in_temp();
        let title = fm.title();
        // Title may shorten home prefix to ~, so compare against both forms
        let full_path = temp_dir.path().display().to_string();
        let shortened = termide_core::util::shorten_home_path(&full_path);
        assert!(
            title.contains(&full_path) || title.contains(&shortened),
            "title {:?} should contain {:?} or {:?}",
            title,
            full_path,
            shortened,
        );
    }

    /// Lists every expanded folder still in flight, as `tick()` would.
    fn wait_for_expansions(fm: &mut FileManager) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !fm.pending_expansions.is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "expansion never landed"
            );
            fm.poll_pending_expansions();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A watcher-driven reload, past the debounce window.
    fn watcher_reload(fm: &mut FileManager) {
        fm.navigation.last_reload_time = None;
        fm.start_async_reload();
        wait_for_local_listing(fm);
        wait_for_expansions(fm);
    }

    fn cursor_path(fm: &FileManager) -> PathBuf {
        fm.path_at(fm.selected).cloned().unwrap()
    }

    /// A file appearing above the marked ones must not shift the marks onto
    /// other files: F8 would delete those.
    #[test]
    fn marks_stay_on_their_files_when_a_watcher_reload_adds_one_above() {
        let (mut fm, temp_dir) = create_file_manager_in_temp();
        let root = canonical_temp_path(&temp_dir);
        for name in ["b.txt", "c.txt", "d.txt"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        let c = fm.find_entry_index("c.txt").unwrap();
        fm.selection.select(c);
        fm.selected = fm.find_entry_index("d.txt").unwrap();

        std::fs::write(root.join("a.txt"), "x").unwrap();
        watcher_reload(&mut fm);

        assert_eq!(names(&fm)[1], "a.txt", "the new file is listed first");
        assert_eq!(fm.get_selected_paths(), vec![root.join("c.txt")]);
        assert_eq!(cursor_path(&fm), root.join("d.txt"));
    }

    /// Inside an expanded folder, cursor and marks wait for the folder's
    /// listing after a reload and land on their own entries, not on a
    /// top-level entry of the same name nor on whatever row took their place.
    #[test]
    fn nested_cursor_and_marks_survive_reloads_of_an_expanded_tree() {
        let (mut fm, temp_dir) = create_file_manager_in_temp();
        let root = canonical_temp_path(&temp_dir);
        std::fs::create_dir(root.join("sub")).unwrap();
        for name in ["sub/inner.txt", "sub/z.txt", "inner.txt", "zz.txt"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.expand_dir(fm.find_entry_index("sub").unwrap());
        wait_for_expansions(&mut fm);

        let inner = fm
            .visible_index_of_path(&root.join("sub/inner.txt"))
            .unwrap();
        fm.selection.select(inner);
        fm.selected = fm.visible_index_of_path(&root.join("sub/z.txt")).unwrap();

        // A folder sorting above `sub` shifts every row below it.
        std::fs::create_dir(root.join("a_dir")).unwrap();
        watcher_reload(&mut fm);
        assert_eq!(cursor_path(&fm), root.join("sub/z.txt"));
        assert_eq!(fm.get_selected_paths(), vec![root.join("sub/inner.txt")]);

        // Ctrl+R keeps them by path too.
        fm.navigation.last_reload_time = None;
        fm.reload_directory().unwrap();
        wait_for_local_listing(&mut fm);
        wait_for_expansions(&mut fm);
        assert_eq!(cursor_path(&fm), root.join("sub/z.txt"));
        assert_eq!(fm.get_selected_paths(), vec![root.join("sub/inner.txt")]);
    }

    /// A reload (Ctrl+R, a watcher rescan) keeps the listing and the cursor
    /// while the directory is read again, so keys pressed meanwhile act on
    /// the rows shown; a cursor the user moves meanwhile stays where it went.
    #[test]
    fn a_reload_keeps_the_listing_while_the_directory_is_read() {
        let (mut fm, temp_dir) = create_file_manager_in_temp();
        let root = canonical_temp_path(&temp_dir);
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.selected = fm.find_entry_index("b.txt").unwrap();
        let listed = names(&fm);

        std::fs::write(root.join("0.txt"), "x").unwrap();
        fm.navigation.last_reload_time = None;
        fm.reload_directory().unwrap();
        assert_eq!(names(&fm), listed);
        assert_eq!(cursor_path(&fm), root.join("b.txt"));

        fm.selected = fm.find_entry_index("c.txt").unwrap();
        wait_for_local_listing(&mut fm);
        assert!(names(&fm).contains(&"0.txt".to_string()));
        assert_eq!(cursor_path(&fm), root.join("c.txt"));

        // The reload at the end of an operation drops the marks at once.
        fm.selection.select(fm.find_entry_index("a.txt").unwrap());
        fm.force_reload_directory().unwrap();
        assert!(fm.save_selection_paths().is_empty());
        assert_eq!(cursor_path(&fm), root.join("c.txt"));
        wait_for_local_listing(&mut fm);
        assert_eq!(cursor_path(&fm), root.join("c.txt"));
    }

    /// Rows a folder's listing inserts above the cursor push it down with
    /// its entry.
    #[test]
    fn an_expansion_landing_above_the_cursor_keeps_it_on_its_entry() {
        let (mut fm, temp_dir) = create_file_manager_in_temp();
        let root = canonical_temp_path(&temp_dir);
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.txt"), "x").unwrap();
        std::fs::write(root.join("sub/b.txt"), "x").unwrap();
        std::fs::write(root.join("top.txt"), "x").unwrap();
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.expand_dir(fm.find_entry_index("sub").unwrap());
        fm.selected = fm.find_entry_index("top.txt").unwrap();
        wait_for_expansions(&mut fm);
        assert_eq!(cursor_path(&fm), root.join("top.txt"));
    }

    /// A local change at the path a remote panel (here an archive, rooted at
    /// `/`) shows must not replace its listing with the local directory.
    #[test]
    fn a_remote_panel_ignores_local_changes_at_its_path() {
        use std::io::Write;
        let temp_dir = TempDir::new().unwrap();
        let archive = temp_dir.path().join("pack.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        zip.start_file("inner.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"x").unwrap();
        zip.add_directory("folder/", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.finish().unwrap();

        let mut fm = FileManager::new_with_path(temp_dir.path().to_path_buf());
        fm.load_directory().unwrap();
        wait_for_local_listing(&mut fm);
        fm.selected = fm.find_entry_index("pack.zip").unwrap();
        assert!(fm.enter().is_none());
        wait_for_vfs(&mut fm);
        assert!(fm.vfs.at_archive_root());
        let listed = names(&fm);

        let changed_path = fm.current_path.join("some-local-file");
        let result = fm.handle_command(PanelCommand::OnFsUpdate {
            changed_path: &changed_path,
        });
        assert!(!result.needs_redraw());
        fm.navigation.last_reload_time = None;
        fm.start_async_reload();
        assert!(fm.async_reload_receiver.is_none(), "no local read started");

        // A local result landing for the same path is dropped too.
        let (tx, rx) = mpsc::channel();
        tx.send(dir_load::AsyncDirReloadResult::new(
            fm.current_path.clone(),
            vec![FileEntry {
                name: "local.txt".to_string(),
                os_name: None,
                is_dir: false,
                is_symlink: false,
                is_executable: false,
                is_readonly: false,
                git_status: GitStatus::Unmodified,
                size: Some(1),
                modified: None,
            }],
        ))
        .unwrap();
        fm.async_reload_receiver = Some(rx);
        assert!(!fm.check_async_reload());
        assert_eq!(names(&fm), listed);

        // Nor are folder sizes walked on the local disk under its paths.
        fm.cached_config.dir_size_in_wide_view = true;
        fm.cached_config.dir_size_budget_ms = 100;
        fm.on_tick();
        assert!(fm.dir_size_pending.is_none());
        assert!(fm.dir_size_queue.is_empty());
    }

    /// A panel marked stale while collapsed or in a parked project re-reads
    /// its directory on return even right after another reload: the
    /// debounce defers that read instead of dropping it.
    #[test]
    fn refresh_if_stale_reloads_despite_a_recent_reload() {
        let (mut fm, temp_dir) = create_file_manager_in_temp();
        let root = canonical_temp_path(&temp_dir);
        wait_for_local_listing(&mut fm);
        assert!(fm.handle_command(PanelCommand::MarkStale).needs_redraw());
        std::fs::write(root.join("added.txt"), "x").unwrap();

        fm.navigation.last_reload_time = Some(std::time::Instant::now());
        assert!(fm
            .handle_command(PanelCommand::RefreshIfStale)
            .needs_redraw());
        assert!(!fm.is_stale);
        assert!(fm.reload_dirty, "the debounced read waits for a retry");

        fm.navigation.last_reload_time = None;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !names(&fm).iter().any(|name| name == "added.txt") {
            assert!(std::time::Instant::now() < deadline, "never re-read");
            fm.check_async_reload();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// Going to a file (Go to path, a search result) lands the cursor on it
    /// once the listing, read on a worker, arrives.
    #[test]
    fn navigate_to_file_puts_the_cursor_on_the_file() {
        let (mut fm, temp_dir) = create_file_manager_in_temp();
        let root = canonical_temp_path(&temp_dir);
        std::fs::create_dir(root.join("dir")).unwrap();
        for name in ["dir/a.txt", "dir/b.txt", "dir/target.txt"] {
            std::fs::write(root.join(name), "x").unwrap();
        }
        fm.navigate_to_file(&root.join("dir/target.txt"));
        wait_for_local_listing(&mut fm);
        assert_eq!(cursor_path(&fm), root.join("dir/target.txt"));
    }

    #[test]
    fn test_file_manager_panel_trait_needs_close_confirmation() {
        let (fm, _temp_dir) = create_file_manager_in_temp();
        // FileManager doesn't need close confirmation by default
        assert!(fm.needs_close_confirmation().is_none());
    }
}
