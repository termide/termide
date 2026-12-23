//! Per-section keybinding tables (global, editor, file-manager, git, viewer,
//! terminal, database) with their TOML defaults and key-matching logic.

use serde::{Deserialize, Serialize};

use super::KeyBinding;

/// Sets `$this.$field` to a single key binding unless it is set already.
macro_rules! set_default {
    ($this:ident . $field:ident, $default:expr) => {
        if $this.$field.is_none() {
            $this.$field = Some(KeyBinding::Single($default.into()));
        }
    };
}

/// Sets `$this.$field` to several key bindings unless it is set already.
macro_rules! set_default_multiple {
    ($this:ident . $field:ident, $($default:expr),+) => {
        if $this.$field.is_none() {
            $this.$field = Some(KeyBinding::Multiple(vec![$($default.into()),+]));
        }
    };
}

/// Global keybindings (general.keybindings section).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GlobalKeybindings {
    // Menu & UI
    pub toggle_menu: Option<KeyBinding>,

    // Panel creation
    pub new_file_manager: Option<KeyBinding>,
    pub new_terminal: Option<KeyBinding>,
    pub new_editor: Option<KeyBinding>,
    pub new_journal: Option<KeyBinding>,
    pub open_help: Option<KeyBinding>,
    pub open_preferences: Option<KeyBinding>,
    /// Open the project switcher. The old `open_sessions` spelling is still
    /// accepted so keybindings written before the rename keep working.
    #[serde(alias = "open_sessions")]
    pub open_projects: Option<KeyBinding>,
    /// Start a new project. Old spelling accepted, as above.
    #[serde(alias = "new_session")]
    pub new_project: Option<KeyBinding>,
    pub open_git_status: Option<KeyBinding>,
    pub open_bookmark_add: Option<KeyBinding>,
    pub open_outline: Option<KeyBinding>,
    pub open_agent: Option<KeyBinding>,
    pub open_diagnostics: Option<KeyBinding>,
    pub open_git_log: Option<KeyBinding>,

    // Panel management
    pub close_panel: Option<KeyBinding>,
    pub toggle_stack: Option<KeyBinding>,
    pub swap_left: Option<KeyBinding>,
    pub swap_right: Option<KeyBinding>,
    pub move_first: Option<KeyBinding>,
    pub move_last: Option<KeyBinding>,
    pub resize_smaller: Option<KeyBinding>,
    pub resize_larger: Option<KeyBinding>,
    /// Maximize the focused panel within its group, or restore the heights.
    pub toggle_fullscreen_panel: Option<KeyBinding>,
    /// Grow the focused panel's height in split mode.
    pub panel_grow_vertical: Option<KeyBinding>,
    /// Shrink the focused panel's height in split mode.
    pub panel_shrink_vertical: Option<KeyBinding>,
    /// Open the active panel's action context menu (the `[≡]` button dropdown).
    pub panel_action_menu: Option<KeyBinding>,

    // Navigation
    pub prev_group: Option<KeyBinding>,
    pub next_group: Option<KeyBinding>,
    pub prev_panel: Option<KeyBinding>,
    pub next_panel: Option<KeyBinding>,
    pub goto_panel_1: Option<KeyBinding>,
    pub goto_panel_2: Option<KeyBinding>,
    pub goto_panel_3: Option<KeyBinding>,
    pub goto_panel_4: Option<KeyBinding>,
    pub goto_panel_5: Option<KeyBinding>,
    pub goto_panel_6: Option<KeyBinding>,
    pub goto_panel_7: Option<KeyBinding>,
    pub goto_panel_8: Option<KeyBinding>,
    pub goto_panel_9: Option<KeyBinding>,
    /// Switch to the previous / next open project, in the order the
    /// Projects menu lists them. Unbound by default: every free chord collides with a desktop
    /// shortcut or a shell binding somewhere.
    pub prev_project: Option<KeyBinding>,
    pub next_project: Option<KeyBinding>,
    /// Switch to the open project with this number: `Alt+1`…`Alt+9` by
    /// default.
    pub goto_project_1: Option<KeyBinding>,
    pub goto_project_2: Option<KeyBinding>,
    pub goto_project_3: Option<KeyBinding>,
    pub goto_project_4: Option<KeyBinding>,
    pub goto_project_5: Option<KeyBinding>,
    pub goto_project_6: Option<KeyBinding>,
    pub goto_project_7: Option<KeyBinding>,
    pub goto_project_8: Option<KeyBinding>,
    pub goto_project_9: Option<KeyBinding>,

    // Application
    pub quit: Option<KeyBinding>,
    /// Detach from the attached client, leaving the instance running.
    /// Only meaningful when termide is hosted in a detached instance.
    /// The old `detach_session` spelling is still accepted so keybindings
    /// written before the rename keep working.
    #[serde(alias = "detach_session")]
    pub detach_instance: Option<KeyBinding>,
    pub open_command_palette: Option<KeyBinding>,
    /// Open a file, directory or URL through the prompt with suggestions.
    /// The file manager keeps the key for its own "go to path", and a
    /// terminal passes it on to the program running in it.
    pub open_path: Option<KeyBinding>,

    // Clipboard (routed to the focused panel, which copies/cuts/pastes
    // according to its own capabilities).
    pub copy: Option<KeyBinding>,
    pub cut: Option<KeyBinding>,
    pub paste: Option<KeyBinding>,
}

/// Editor keybindings (editor.keybindings section).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EditorKeybindings {
    // File operations
    pub save: Option<KeyBinding>,
    pub save_as: Option<KeyBinding>,
    pub reload: Option<KeyBinding>,

    // Editing
    pub undo: Option<KeyBinding>,
    pub redo: Option<KeyBinding>,
    pub duplicate_line: Option<KeyBinding>,
    pub delete_line: Option<KeyBinding>,
    pub toggle_comment: Option<KeyBinding>,

    // Search & Replace
    pub search: Option<KeyBinding>,
    pub search_next: Option<KeyBinding>,
    pub search_prev: Option<KeyBinding>,
    pub replace: Option<KeyBinding>,
    pub replace_current: Option<KeyBinding>,
    pub replace_all: Option<KeyBinding>,

    // Selection
    pub select_all: Option<KeyBinding>,

    // LSP
    pub trigger_completion: Option<KeyBinding>,
    pub show_hover: Option<KeyBinding>,
    pub goto_definition: Option<KeyBinding>,
    pub find_references: Option<KeyBinding>,
    pub rename_symbol: Option<KeyBinding>,
    pub code_action: Option<KeyBinding>,

    // Debugging
    pub toggle_breakpoint: Option<KeyBinding>,
    pub start_debug: Option<KeyBinding>,

    // Git changes in the gutter. Staging, unstaging and reverting have no
    // default key: the panel menu offers them on a changed line.
    pub next_change: Option<KeyBinding>,
    pub prev_change: Option<KeyBinding>,
    pub stage_change: Option<KeyBinding>,
    pub unstage_change: Option<KeyBinding>,
    pub revert_change: Option<KeyBinding>,

    // The selection into the agent's prompt; no default key, the panel menu
    // offers it while text is selected.
    pub send_to_agent: Option<KeyBinding>,

    // Folding. Folding and unfolding everything have no default key: the
    // panel menu offers them.
    pub fold: Option<KeyBinding>,
    pub unfold: Option<KeyBinding>,
    pub fold_all: Option<KeyBinding>,
    pub unfold_all: Option<KeyBinding>,
}

/// File manager keybindings (file_manager.keybindings section).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileManagerKeybindings {
    // File operations
    pub rename: Option<KeyBinding>,
    pub view: Option<KeyBinding>,
    pub edit: Option<KeyBinding>,
    pub copy: Option<KeyBinding>,
    pub move_item: Option<KeyBinding>,
    pub create_dir: Option<KeyBinding>,
    pub create_file: Option<KeyBinding>,
    pub delete: Option<KeyBinding>,
    pub delete_permanently: Option<KeyBinding>,
    pub info: Option<KeyBinding>,
    pub pack: Option<KeyBinding>,
    pub unpack: Option<KeyBinding>,

    // Search
    pub search: Option<KeyBinding>,
    pub search_content: Option<KeyBinding>,
    pub search_replace: Option<KeyBinding>,

    // Navigation
    pub refresh: Option<KeyBinding>,
    pub go_parent: Option<KeyBinding>,
    pub go_home: Option<KeyBinding>,
    pub switch_directory: Option<KeyBinding>,
    pub go_to_path: Option<KeyBinding>,

    // Selection
    pub toggle_selection: Option<KeyBinding>,
    pub select_all: Option<KeyBinding>,
    pub select_group: Option<KeyBinding>,
    pub unselect_group: Option<KeyBinding>,
    pub invert_selection: Option<KeyBinding>,

    // Other
    pub open_external: Option<KeyBinding>,
    pub toggle_hidden: Option<KeyBinding>,
}

/// Git status panel keybindings (git_status.keybindings section).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitStatusKeybindings {
    /// Stage selected file
    pub stage: Option<KeyBinding>,
    /// Unstage selected file
    pub unstage: Option<KeyBinding>,
    /// View diff for selected file
    pub view: Option<KeyBinding>,
    /// Edit selected file in editor
    pub edit: Option<KeyBinding>,
    /// Show file info / context menu
    pub info: Option<KeyBinding>,
    /// Revert (discard changes) for selected file
    pub revert: Option<KeyBinding>,
    /// Refresh git status
    pub refresh: Option<KeyBinding>,
    /// Fold every folder when any is open, otherwise unfold them all
    pub toggle_folds: Option<KeyBinding>,
}

/// Whether `field` holds exactly `keys`.
fn holds(field: &Option<KeyBinding>, keys: &[&str]) -> bool {
    match field {
        Some(KeyBinding::Single(key)) => keys == [key.as_str()],
        Some(KeyBinding::Multiple(held)) => held.iter().eq(keys),
        None => false,
    }
}

impl GitStatusKeybindings {
    /// Drop the defaults an older version froze into the file (see
    /// `GlobalKeybindings::drop_superseded_defaults`). Only all three
    /// together mark such a copy: one of them alone is the user's choice.
    fn drop_superseded_defaults(&mut self) {
        if holds(&self.view, &["F3"])
            && holds(&self.edit, &["F4"])
            && holds(&self.revert, &["Backspace", "Delete"])
        {
            self.view = None;
            self.edit = None;
            self.revert = None;
        }
    }

    /// Fill None values with default keybindings
    pub fn with_defaults(&mut self) {
        self.drop_superseded_defaults();
        set_default!(self.stage, "S");
        set_default!(self.unstage, "U");
        if self.view.is_none() {
            self.view = Some(KeyBinding::Multiple(vec!["F3".into(), "V".into()]));
        }
        if self.edit.is_none() {
            self.edit = Some(KeyBinding::Multiple(vec!["F4".into(), "E".into()]));
        }
        if self.info.is_none() {
            self.info = Some(KeyBinding::Multiple(vec!["Space".into(), "F12".into()]));
        }
        if self.revert.is_none() {
            // Not `Backspace`: it goes back elsewhere, and must not lose work.
            self.revert = Some(KeyBinding::Multiple(vec!["Delete".into(), "F8".into()]));
        }
        set_default!(self.refresh, "Ctrl+R");
        set_default!(self.toggle_folds, "Ctrl+O");
    }
}

/// Git diff panel keybindings (git_diff.keybindings section).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitDiffKeybindings {
    /// Toggle collapse of file diff section
    pub toggle_collapse: Option<KeyBinding>,
    /// Fold every file when any is open, otherwise unfold them all
    pub toggle_folds: Option<KeyBinding>,
    /// Edit file in editor
    pub edit: Option<KeyBinding>,
    /// Refresh diff
    pub refresh: Option<KeyBinding>,
    /// Scroll half page up
    pub scroll_half_up: Option<KeyBinding>,
    /// Scroll half page down
    pub scroll_half_down: Option<KeyBinding>,
    /// Stage the hunk or lines under the cursor, or unstage them on the
    /// staged side
    pub toggle_stage: Option<KeyBinding>,
    /// Stage the hunk or lines under the cursor, as git status does a file
    pub stage: Option<KeyBinding>,
    /// Unstage the hunk or lines under the cursor
    pub unstage: Option<KeyBinding>,
    /// Discard the hunk or lines under the cursor from the working tree
    pub discard: Option<KeyBinding>,
    /// Bring back what the last discard took
    pub undo_discard: Option<KeyBinding>,
    /// Start or drop a selection of lines
    pub select_lines: Option<KeyBinding>,
    /// Jump to the previous hunk
    pub prev_hunk: Option<KeyBinding>,
    /// Jump to the next hunk
    pub next_hunk: Option<KeyBinding>,
    /// In an agent review: keep every change that waits
    pub keep_all: Option<KeyBinding>,
    /// In an agent review: reject every change that waits
    pub reject_all: Option<KeyBinding>,
}

impl GitDiffKeybindings {
    /// Fill None values with default keybindings
    pub fn with_defaults(&mut self) {
        set_default!(self.toggle_collapse, "Enter");
        set_default!(self.toggle_folds, "Ctrl+O");
        if self.edit.is_none() {
            self.edit = Some(KeyBinding::Multiple(vec!["F4".into(), "E".into()]));
        }
        if self.refresh.is_none() {
            self.refresh = Some(KeyBinding::Multiple(vec!["F5".into(), "Ctrl+R".into()]));
        }
        set_default!(self.scroll_half_up, "Ctrl+U");
        set_default!(self.scroll_half_down, "Ctrl+D");
        set_default!(self.toggle_stage, "Space");
        set_default!(self.stage, "S");
        set_default!(self.unstage, "U");
        if self.discard.is_none() {
            self.discard = Some(KeyBinding::Multiple(vec![
                "D".into(),
                "Delete".into(),
                "F8".into(),
            ]));
        }
        set_default!(self.undo_discard, "Ctrl+Z");
        set_default!(self.select_lines, "V");
        set_default!(self.prev_hunk, "[");
        set_default!(self.next_hunk, "]");
        set_default!(self.keep_all, "A");
        set_default!(self.reject_all, "X");
    }
}

/// Git log panel keybindings (git_log.keybindings section).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitLogKeybindings {
    /// Show commit info
    pub info: Option<KeyBinding>,
    /// View commit diff
    pub view_diff: Option<KeyBinding>,
    /// Reload the log
    pub refresh: Option<KeyBinding>,
    /// Open the find bar that filters the commits
    pub search: Option<KeyBinding>,
}

impl GitLogKeybindings {
    /// As `GitStatusKeybindings::drop_superseded_defaults`.
    fn drop_superseded_defaults(&mut self) {
        if holds(&self.info, &["Space"]) && holds(&self.view_diff, &["D"]) {
            self.info = None;
            self.view_diff = None;
        }
    }

    /// Fill None values with default keybindings
    pub fn with_defaults(&mut self) {
        self.drop_superseded_defaults();
        if self.info.is_none() {
            self.info = Some(KeyBinding::Multiple(vec!["Space".into(), "F12".into()]));
        }
        // `Enter` opens it too, whatever the binding.
        set_default!(self.view_diff, "F3");
        set_default!(self.refresh, "Ctrl+R");
        set_default!(self.search, "Ctrl+F");
    }
}

/// Database viewer panel keybindings (database.keybindings section).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DatabaseKeybindings {
    /// Sort by the current column (cycles ascending → descending → unsorted)
    pub sort: Option<KeyBinding>,
    /// Filter the current column
    pub filter: Option<KeyBinding>,
    /// Clear all filters
    pub clear_filter: Option<KeyBinding>,
    /// Show the full current row (detail dialog)
    pub detail: Option<KeyBinding>,
    /// Copy the current row (tab-separated)
    pub copy_row: Option<KeyBinding>,
    /// Reload tables and the current view
    pub refresh: Option<KeyBinding>,
}

impl DatabaseKeybindings {
    /// Fill None values with default keybindings
    pub fn with_defaults(&mut self) {
        set_default!(self.sort, "S");
        // Filter is the table's "search" — mirror the editor/FM find binding.
        if self.filter.is_none() {
            self.filter = Some(KeyBinding::Multiple(vec!["Ctrl+F".into(), "F3".into()]));
        }
        // Beside the `F3` filter; `Alt+F` is the global new file manager.
        set_default!(self.clear_filter, "Shift+F3");
        if self.detail.is_none() {
            self.detail = Some(KeyBinding::Multiple(vec!["Space".into(), "F12".into()]));
        }
        set_default!(self.copy_row, "Ctrl+Y");
        set_default!(self.refresh, "Ctrl+R");
    }
}

/// File viewer panel keybindings (viewer.keybindings section).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ViewerKeybindings {
    /// Toggle between hex and plain-text rendering (binary viewer).
    pub toggle_hex: Option<KeyBinding>,
    /// Toggle between rendered preview and source editing (markdown viewer).
    pub toggle_view: Option<KeyBinding>,
    /// Open the link under the cursor outside termide — a web address in the
    /// browser, a file in its system application (HTML/Markdown viewers).
    /// `Enter` and a click follow it inside; `Alt+Click` is the mouse twin.
    pub open_external: Option<KeyBinding>,
}

impl ViewerKeybindings {
    /// Fill None values with default keybindings.
    pub fn with_defaults(&mut self) {
        set_default!(self.toggle_hex, "Ctrl+L");
        set_default!(self.toggle_view, "Ctrl+E");
        if self.open_external.is_none() {
            self.open_external = Some(KeyBinding::Multiple(vec!["O".into(), "Alt+Enter".into()]));
        }
    }
}

/// Terminal panel keybindings (terminal.keybindings section).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TerminalKeybindings {
    pub scroll_up: Option<KeyBinding>,
    pub scroll_down: Option<KeyBinding>,
    pub scroll_top: Option<KeyBinding>,
    pub scroll_bottom: Option<KeyBinding>,
    pub search: Option<KeyBinding>,
    pub switch_directory: Option<KeyBinding>,
    /// The selection, the last command or the last lines into the agent's
    /// prompt; no default key, the panel menu offers it.
    pub send_to_agent: Option<KeyBinding>,
    /// Scroll the prompt of the command before the view's top to the top.
    pub prev_prompt: Option<KeyBinding>,
    /// Scroll the prompt of the command after the view's top to the top.
    pub next_prompt: Option<KeyBinding>,
    /// Copy the last command's output; no default key, the panel menu
    /// offers it.
    pub copy_command_output: Option<KeyBinding>,
}

// =============================================================================
// Default value implementations for config normalization
// =============================================================================

impl GlobalKeybindings {
    /// The `goto_project_1..9` bindings, by number.
    pub fn goto_project(&self) -> [&Option<KeyBinding>; 9] {
        [
            &self.goto_project_1,
            &self.goto_project_2,
            &self.goto_project_3,
            &self.goto_project_4,
            &self.goto_project_5,
            &self.goto_project_6,
            &self.goto_project_7,
            &self.goto_project_8,
            &self.goto_project_9,
        ]
    }

    /// The `goto_panel_1..9` bindings, by number.
    pub fn goto_panel(&self) -> [&Option<KeyBinding>; 9] {
        [
            &self.goto_panel_1,
            &self.goto_panel_2,
            &self.goto_panel_3,
            &self.goto_panel_4,
            &self.goto_panel_5,
            &self.goto_panel_6,
            &self.goto_panel_7,
            &self.goto_panel_8,
            &self.goto_panel_9,
        ]
    }

    /// Drop bindings that are verbatim copies of defaults this version no
    /// longer ships, so the new default can take their place.
    ///
    /// Needed because older versions wrote the whole binding table into
    /// config.toml on the first save (see `Config::save_global`). Those frozen
    /// copies outrank any new default, so `Alt+D` would keep switching panel
    /// groups instead of detaching, and `Alt+W` would keep moving between
    /// panels instead of closing one.
    ///
    /// Only an exact match is dropped. A user who deliberately bound
    /// `next_group` to something of their own — even something containing the
    /// old keys — keeps it.
    fn drop_superseded_defaults(&mut self) {
        fn drop_if_exactly(field: &mut Option<KeyBinding>, legacy: &[&str]) {
            let matches_legacy = match field {
                Some(KeyBinding::Multiple(keys)) => {
                    keys.len() == legacy.len() && keys.iter().zip(legacy).all(|(k, l)| k == l)
                }
                _ => false,
            };
            if matches_legacy {
                *field = None;
            }
        }

        drop_if_exactly(&mut self.prev_group, &["Alt+Left", "Alt+A"]);
        drop_if_exactly(&mut self.next_group, &["Alt+Right", "Alt+D"]);
        drop_if_exactly(&mut self.prev_panel, &["Alt+Up", "Alt+W"]);
        drop_if_exactly(&mut self.next_panel, &["Alt+Down", "Alt+S"]);
        drop_if_exactly(&mut self.close_panel, &["Alt+X", "F10"]);

        // `Alt+<digit>` moved from panels to projects. A frozen
        // `goto_panel_N = "Alt+N"` gives way only while `goto_project_N` is
        // absent from the file: old tables never hold it (it shipped
        // unbound), while a user who takes the digits back for panels has to
        // put projects somewhere else, and so keeps both choices.
        let panels = [
            &mut self.goto_panel_1,
            &mut self.goto_panel_2,
            &mut self.goto_panel_3,
            &mut self.goto_panel_4,
            &mut self.goto_panel_5,
            &mut self.goto_panel_6,
            &mut self.goto_panel_7,
            &mut self.goto_panel_8,
            &mut self.goto_panel_9,
        ];
        let projects = [
            &self.goto_project_1,
            &self.goto_project_2,
            &self.goto_project_3,
            &self.goto_project_4,
            &self.goto_project_5,
            &self.goto_project_6,
            &self.goto_project_7,
            &self.goto_project_8,
            &self.goto_project_9,
        ];
        for (n, (panel, project)) in panels.into_iter().zip(projects).enumerate() {
            let old_default = format!("Alt+{}", n + 1);
            let frozen = matches!(panel, Some(KeyBinding::Single(key)) if *key == old_default);
            if frozen && project.is_none() {
                *panel = None;
            }
        }
    }

    /// Fill None values with default keybindings
    pub fn with_defaults(&mut self) {
        self.drop_superseded_defaults();

        // Menu & UI (toggle_menu uses set_default_multiple, set below)

        // Panel creation
        set_default!(self.new_file_manager, "Alt+F");
        set_default!(self.new_terminal, "Alt+T");
        set_default!(self.new_editor, "Alt+E");
        set_default!(self.new_journal, "Alt+L");
        // open_help gets F1 alternative below (needs set_default_multiple)
        set_default!(self.open_preferences, "Alt+P");
        set_default!(self.open_projects, "Alt+\\");
        set_default!(self.new_project, "Alt+N");
        set_default!(self.open_git_status, "Alt+G");
        set_default!(self.open_bookmark_add, "Alt+B");
        set_default!(self.open_outline, "Alt+O");
        set_default!(self.open_agent, "Alt+A");
        set_default!(self.open_diagnostics, "Alt+I");
        set_default!(self.open_git_log, "Alt+C");

        // Panel management (close_panel and toggle_stack get F-key alternatives below)
        set_default!(self.swap_left, "Alt+PageUp");
        set_default!(self.swap_right, "Alt+PageDown");
        set_default!(self.move_first, "Alt+Home");
        set_default!(self.move_last, "Alt+End");
        set_default!(self.resize_smaller, "Alt+-");
        set_default!(self.resize_larger, "Alt+=");
        set_default!(self.toggle_fullscreen_panel, "Alt+F11");
        // Vertical resize: `Alt+Shift+=` / `Alt+Shift+-`. Parallel to
        // horizontal `Alt+=` / `Alt+-` with Shift as the dimension
        // discriminator.
        //
        // Why these work in VTE despite Phase 12's failed
        // `Alt+Shift+Up/Down` attempt: VTE encodes a Shift+punctuation
        // chord by sending the *shifted glyph* (`+` for `Shift+=`,
        // `_` for `Shift+-`) without the Shift modifier. With Alt
        // prefix it becomes `\e+` / `\e_`, which crossterm parses as
        // `Char('+') + Alt` / `Char('_') + Alt`. `KeyNormalizer`
        // (canonicalize step b) reverses that — `'+' → '=' + Shift`,
        // `'_' → '-' + Shift` — yielding `Char('=') + Alt|Shift` /
        // `Char('-') + Alt|Shift`, which match these bindings strictly.
        //
        // The same reversal covers REPORT_ALTERNATE_KEYS, which substitutes
        // the shifted codepoint and clears Shift. It does NOT cover macOS,
        // where the substitute is the Option-composed glyph — `±` on a Latin
        // layout, `«` on a Russian one — so no table can map it back and these
        // two chords do not fire there. `Alt+F11` and the mouse remain.
        set_default!(self.panel_grow_vertical, "Alt+Shift+=");
        set_default!(self.panel_shrink_vertical, "Alt+Shift+-");

        // Navigation
        set_default_multiple!(self.toggle_menu, "Alt+M", "F9");
        set_default_multiple!(self.open_help, "Alt+H", "F1");
        set_default_multiple!(self.close_panel, "Alt+W", "Alt+X", "F10");
        set_default_multiple!(self.toggle_stack, "Alt+Backspace", "F11");
        set_default_multiple!(self.panel_action_menu, "Alt+K", "Shift+F10");

        // Arrows only. The WASD alternatives used to double as a workaround
        // for terminals that swallow `Alt+<arrow>` — Ghostty rebinds
        // `Option+Left`/`Right` to `ESC b`/`ESC f` by default — but they held
        // the two letters users reach for first: `D` for detach, as in tmux
        // and screen, and `W` for closing, as everywhere else. Affected
        // terminals are configured directly instead; see doc/*/keybindings.md.
        set_default!(self.prev_group, "Alt+Left");
        set_default!(self.next_group, "Alt+Right");
        set_default!(self.prev_panel, "Alt+Up");
        set_default!(self.next_panel, "Alt+Down");
        // `Alt+<digit>` switches projects, like tabs elsewhere; jumping to a
        // panel by number (`goto_panel_N`) ships unbound.
        set_default!(self.goto_project_1, "Alt+1");
        set_default!(self.goto_project_2, "Alt+2");
        set_default!(self.goto_project_3, "Alt+3");
        set_default!(self.goto_project_4, "Alt+4");
        set_default!(self.goto_project_5, "Alt+5");
        set_default!(self.goto_project_6, "Alt+6");
        set_default!(self.goto_project_7, "Alt+7");
        set_default!(self.goto_project_8, "Alt+8");
        set_default!(self.goto_project_9, "Alt+9");

        // Application
        set_default!(self.quit, "Alt+Q");
        // Universal tier on purpose: detaching matters most over SSH, where
        // the terminal is least likely to speak the Kitty protocol that an
        // `Alt+Shift+<letter>` default would require. `Alt+Z` would be the
        // obvious mnemonic and is unusable on macOS: `Option+Z` is the one
        // combination on the US layout that composes an *uppercase* glyph
        // (`Ω`), reported as `Shift+Ω` with no ALT bit at all.
        set_default!(self.detach_instance, "Alt+D");
        set_default!(self.open_command_palette, "Ctrl+P");
        set_default!(self.open_path, "Ctrl+G");

        // Clipboard (routed to the focused panel)
        set_default!(self.copy, "Ctrl+C");
        set_default!(self.cut, "Ctrl+X");
        set_default!(self.paste, "Ctrl+V");
    }
}

impl EditorKeybindings {
    /// Fill None values with default keybindings
    pub fn with_defaults(&mut self) {
        // File operations
        set_default_multiple!(self.save, "F2", "Ctrl+S");
        set_default!(self.save_as, "Ctrl+Shift+S");
        set_default!(self.reload, "Ctrl+Shift+R");

        // Editing
        set_default!(self.undo, "Ctrl+Z");
        set_default_multiple!(self.redo, "Ctrl+Y", "Ctrl+Shift+Z");
        set_default!(self.duplicate_line, "Ctrl+D");
        // F8 mirrors the FileManager "delete" binding — both are
        // "delete the thing under the cursor", and the editor and
        // FM hotkey tables are isolated at runtime, so the clash is
        // semantic, not functional.
        set_default!(self.delete_line, "F8");
        // De-facto editor standards: `Ctrl+/` and `Ctrl+.`. On VTE
        // legacy terminals `Ctrl+/` reaches us via the `Ctrl+7→Ctrl+/`
        // quirk in `KeyNormalizer`. `Ctrl+.` requires Kitty proto.
        set_default_multiple!(self.toggle_comment, "Ctrl+/", "Ctrl+.");

        // Search & Replace
        set_default!(self.search, "Ctrl+F");
        set_default!(self.search_next, "F3");
        set_default!(self.search_prev, "Shift+F3");
        set_default!(self.replace, "Ctrl+H");
        set_default!(self.replace_current, "Ctrl+R");
        // `Ctrl+Alt+R` is the de-facto IDE standard; `Alt+R` is the
        // universal-tier fallback for terminals that drop Ctrl+Alt.
        set_default_multiple!(self.replace_all, "Ctrl+Alt+R", "Alt+R");

        // Selection
        set_default!(self.select_all, "Ctrl+A");

        // LSP
        // - `Ctrl+J` (`\x0A`, control char): universal — always reaches
        //   termide, does not collide with the `Enter` byte (`\r`).
        // - `Ctrl+Space`: convenient where IBus / window manager does
        //   not intercept it as the layout-switch shortcut.
        //
        // `Ctrl+.` is intentionally NOT a fallback here: it is bound to
        // `toggle_comment` in the same section.
        set_default_multiple!(self.trigger_completion, "Ctrl+J", "Ctrl+Space");
        set_default!(self.show_hover, "Ctrl+K");
        set_default!(self.goto_definition, "F12");
        set_default!(self.rename_symbol, "F4");
        set_default_multiple!(self.find_references, "Shift+F12", "F24");
        // `Ctrl+.` (VS Code's quick-fix) is taken by `toggle_comment` here, so
        // default to `Alt+Enter` — the classic "show intentions" key, which
        // terminals deliver reliably.
        set_default!(self.code_action, "Alt+Enter");

        // Debugging. `F9` (VS Code's breakpoint key) is the menu here, so
        // take JetBrains' `Ctrl+F8`; `F5` starts debugging as in VS Code.
        set_default!(self.toggle_breakpoint, "Ctrl+F8");
        set_default!(self.start_debug, "F5");

        // JetBrains' diff viewer steps through differences with F7.
        set_default!(self.next_change, "F7");
        set_default!(self.prev_change, "Shift+F7");

        // VS Code's `Ctrl+Shift+[`/`]` reach an application only through
        // the kitty keyboard protocol, and `Alt+[` arrives as `ESC [`, the
        // start of an escape sequence: take the keys beside them.
        set_default!(self.fold, "Alt+,");
        set_default!(self.unfold, "Alt+.");
    }
}

impl FileManagerKeybindings {
    /// Fill None values with default keybindings
    pub fn with_defaults(&mut self) {
        // File operations
        if self.rename.is_none() {
            self.rename = Some(KeyBinding::Multiple(vec!["F2".into(), "R".into()]));
        }
        if self.view.is_none() {
            self.view = Some(KeyBinding::Multiple(vec!["F3".into(), "V".into()]));
        }
        if self.edit.is_none() {
            self.edit = Some(KeyBinding::Multiple(vec!["F4".into(), "E".into()]));
        }
        if self.copy.is_none() {
            self.copy = Some(KeyBinding::Multiple(vec!["F5".into(), "C".into()]));
        }
        if self.move_item.is_none() {
            self.move_item = Some(KeyBinding::Multiple(vec!["F6".into(), "M".into()]));
        }
        if self.create_dir.is_none() {
            self.create_dir = Some(KeyBinding::Multiple(vec!["F7".into(), "D".into()]));
        }
        if self.create_file.is_none() {
            self.create_file = Some(KeyBinding::Multiple(vec![
                "F".into(),
                "Ctrl+N".into(),
                "Shift+F4".into(),
            ]));
        }
        if self.delete.is_none() {
            self.delete = Some(KeyBinding::Multiple(vec!["Delete".into(), "F8".into()]));
        }
        // `delete` moves to the trash where there is one; this one deletes
        // for good.
        if self.delete_permanently.is_none() {
            self.delete_permanently = Some(KeyBinding::Multiple(vec![
                "Shift+Delete".into(),
                "Shift+F8".into(),
            ]));
        }
        if self.info.is_none() {
            self.info = Some(KeyBinding::Multiple(vec!["F12".into(), "Space".into()]));
        }
        // `Alt+F5` (pack), `Alt+F7` (search) and `Shift+F4` (new file) are
        // aliases from the Far / Total Commander tradition.
        if self.pack.is_none() {
            self.pack = Some(KeyBinding::Multiple(vec!["P".into(), "Alt+F5".into()]));
        }
        // Total Commander's partner of `Alt+F5`.
        set_default!(self.unpack, "Alt+F9");

        // Search
        if self.search.is_none() {
            self.search = Some(KeyBinding::Multiple(vec!["Ctrl+F".into(), "Alt+F7".into()]));
        }
        set_default!(self.search_content, "Ctrl+Shift+F");
        set_default!(self.search_replace, "Ctrl+Shift+H");

        // Navigation
        set_default!(self.refresh, "Ctrl+R");
        set_default!(self.go_parent, "Backspace");
        set_default!(self.go_home, "~");
        // Parallel to global `open_projects = "Alt+\\"`: `Ctrl+\\` for
        // the analogous "switch directory" action. Reaches VTE via
        // the `Ctrl+4→Ctrl+\\` quirk in `KeyNormalizer`. `Alt+F1` is the
        // Far spelling of its drive list, which the switcher also is.
        if self.switch_directory.is_none() {
            self.switch_directory = Some(KeyBinding::Multiple(vec![
                "Ctrl+\\".into(),
                "Alt+F1".into(),
            ]));
        }
        set_default!(self.go_to_path, "Ctrl+G");

        // Selection
        set_default!(self.toggle_selection, "Insert");
        set_default!(self.select_all, "Ctrl+A");
        // The Far / Total Commander / mc group keys, without the numeric
        // keypad most laptops lack: `+` and `-` ask for a mask, `*` inverts.
        set_default!(self.select_group, "+");
        set_default!(self.unselect_group, "-");
        set_default!(self.invert_selection, "*");

        // Other
        if self.open_external.is_none() {
            self.open_external = Some(KeyBinding::Multiple(vec!["O".into(), "Alt+Enter".into()]));
        }
        set_default!(self.toggle_hidden, ".");
    }
}

impl TerminalKeybindings {
    /// Fill None values with default keybindings
    pub fn with_defaults(&mut self) {
        set_default!(self.scroll_up, "Shift+PageUp");
        set_default!(self.scroll_down, "Shift+PageDown");
        set_default!(self.scroll_top, "Shift+Home");
        set_default!(self.scroll_bottom, "Shift+End");
        set_default!(self.search, "Ctrl+F");
        set_default!(self.switch_directory, "Ctrl+\\");
        set_default!(self.prev_prompt, "Ctrl+Shift+Up");
        set_default!(self.next_prompt, "Ctrl+Shift+Down");
    }
}
