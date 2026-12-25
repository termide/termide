//! Editor construction: constructors, file opening, and the `Default` impl.

use anyhow::Result;
use std::path::PathBuf;

use termide_buffer::{Cursor, TextBuffer, Viewport};
use termide_core::HotkeyTable;
use termide_git::GitDiffCache;

use crate::{
    config::*,
    file_io,
    state::{FileState, GitIntegration, InputState, LspState, RenderingCache, SearchController},
    vim::VimState,
};

use super::Editor;

impl Editor {
    /// Create new empty editor with default configuration
    pub fn new() -> Self {
        Self::with_config(EditorConfig::default())
    }

    /// Create new empty editor with specified configuration
    pub fn with_config(config: EditorConfig) -> Self {
        let mut file_state = FileState::new();
        file_state.initial_directory = config.initial_directory.clone();

        // Initialize Vim state if vim mode is enabled
        let vim = if config.vim_mode {
            Some(VimState::new())
        } else {
            None
        };

        Self {
            config,
            buffer: TextBuffer::new(),
            cursor: Cursor::new(),
            selection: None,
            viewport: Viewport::default(),
            scrollbars: termide_core::ScrollBars::default(),
            file_state,
            search: SearchController::new(),
            git: GitIntegration::new(),
            render_cache: RenderingCache::new(),
            input: InputState::new(),
            lsp: LspState::new(),
            vfs_manager: None,
            backed_up: Default::default(),
            find_bar: None,
            find_bar_focus_buffer: false,
            modal_request: None,
            pending_upload: None,
            saved_paths: Vec::new(),
            save_gate: false,
            gated_save: false,
            edit_gate: false,
            gated_edit: None,
            not_utf8: false,
            config_update: None,
            status_message: None,
            scroll_follows_cursor: true,
            vim,
            symbol_lines: Vec::new(),
            breakpoints_synced: 0,
            breakpoints_on_disk: Default::default(),
            folding: Default::default(),
            is_stale: false,
            hotkeys: HotkeyTable::default(),
            last_config: termide_core::SeenArc::default(),
            tab_size_override: None,
            syntax_picker: None,
        }
    }

    /// Open file with specified configuration
    pub fn open_file_with_config(path: PathBuf, mut config: EditorConfig) -> Result<Self> {
        // Check file size before loading and get modification time
        let metadata = file_io::check_file_metadata(&path)?;
        let file_size = metadata.size;
        let file_mtime = metadata.mtime;

        let (buffer, not_utf8) = TextBuffer::from_file_lossy(&path)?;

        // A file without write permission opens read-only; an editor not
        // asked to view only keeps following the permission afterwards.
        // A file that is not UTF-8 is shown, never edited: the permission
        // does not matter to it.
        let follows_disk = !config.read_only && !not_utf8;
        let disk_read_only = file_io::is_file_readonly(&path);
        if disk_read_only {
            log::warn!("File detected as read-only: {}", path.display());
            config.read_only = true;
        }
        if not_utf8 {
            log::warn!(
                "File is not valid UTF-8, opened read-only: {}",
                path.display()
            );
            config.read_only = true;
        }

        // Create file state
        let mut file_state = FileState::from_path(&path, file_mtime, file_size);
        file_state.disk_read_only = follows_disk.then_some(disk_read_only);

        // Create rendering cache and set syntax by file extension
        let mut render_cache = RenderingCache::new();
        if config.syntax_highlighting {
            render_cache.highlight.set_syntax_from_path(&path);
        }

        // Initialize git integration: the markers come from a background
        // load started below, so opening never waits for git.
        let mut git = GitIntegration::new();
        git.diff_cache = Some(GitDiffCache::new());

        // Start blame loading immediately (blame is enabled by default)
        if let Some(repo_root) = termide_git::find_repo_root(&path) {
            git.start_blame(&repo_root, &path);
        }

        // Initialize Vim state if vim mode is enabled
        let vim = if config.vim_mode {
            Some(VimState::new())
        } else {
            None
        };

        let mut editor = Self {
            config,
            buffer,
            cursor: Cursor::new(),
            selection: None,
            viewport: Viewport::default(),
            scrollbars: termide_core::ScrollBars::default(),
            file_state,
            search: SearchController::new(),
            git,
            render_cache,
            input: InputState::new(),
            lsp: LspState::new(),
            vfs_manager: None,
            backed_up: Default::default(),
            find_bar: None,
            find_bar_focus_buffer: false,
            modal_request: None,
            pending_upload: None,
            saved_paths: Vec::new(),
            save_gate: false,
            gated_save: false,
            edit_gate: false,
            gated_edit: None,
            not_utf8,
            config_update: None,
            status_message: None,
            scroll_follows_cursor: true,
            vim,
            symbol_lines: Vec::new(),
            breakpoints_synced: 0,
            breakpoints_on_disk: Default::default(),
            folding: Default::default(),
            is_stale: false,
            hotkeys: HotkeyTable::default(),
            last_config: termide_core::SeenArc::default(),
            tab_size_override: None,
            syntax_picker: None,
        };
        editor.reload_breakpoints();
        editor.update_git_diff();
        Ok(editor)
    }

    /// Create editor with text (for displaying help, etc.)
    pub fn from_text(content: &str, title: String) -> Self {
        use ropey::Rope;

        // Create buffer directly through Rope
        let rope = Rope::from_str(content);

        let mut file_state = FileState::new();
        file_state.title = title;

        // view_only mode doesn't have vim enabled
        Self {
            config: EditorConfig::view_only(),
            buffer: TextBuffer::from_rope(rope),
            cursor: Cursor::new(),
            selection: None,
            viewport: Viewport::default(),
            scrollbars: termide_core::ScrollBars::default(),
            file_state,
            search: SearchController::new(),
            git: GitIntegration::new(),
            render_cache: RenderingCache::new(),
            input: InputState::new(),
            lsp: LspState::new(),
            vfs_manager: None,
            backed_up: Default::default(),
            find_bar: None,
            find_bar_focus_buffer: false,
            modal_request: None,
            pending_upload: None,
            saved_paths: Vec::new(),
            save_gate: false,
            gated_save: false,
            edit_gate: false,
            gated_edit: None,
            not_utf8: false,
            config_update: None,
            status_message: None,
            scroll_follows_cursor: true,
            vim: None, // view_only mode doesn't have vim
            symbol_lines: Vec::new(),
            breakpoints_synced: 0,
            breakpoints_on_disk: Default::default(),
            folding: Default::default(),
            is_stale: false,
            hotkeys: HotkeyTable::default(),
            last_config: termide_core::SeenArc::default(),
            tab_size_override: None,
            syntax_picker: None,
        }
    }
}

impl Default for Editor {
    fn default() -> Self {
        Self::new()
    }
}
