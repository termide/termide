# Architecture

This document describes the technical architecture of Termide.

## High-Level Overview

Termide is a terminal-based IDE built with Rust using the `ratatui` TUI framework. It features an adaptive **split panel layout** that resizes to terminal width and gives every stacked panel an independently adjustable height — with a one-key fullscreen preset for the focused panel.

```
┌─────────────────────────────────────────────────────────┐
│ Menu Bar     [CPU] [RAM] [Clock]                        │
├───────────────────┬─────────────────────────────────────┤
│ ┌[≡] 📁 Files ──┐ │ ┌[≡] 📝 Editor: main.rs ──────────┐│
│ │ src/          │ │ │                                  ││
│ │ tests/        │ │ │  fn main() {                     ││
│ │ Cargo.toml    │ │ │      // code here                ││
│ │               │ │ │  }                               ││
│ ├[≡] 💻 Terminal┤ │ │                                  ││
│ │ $ cargo build │ │ │                                  ││
│ │ Compiling...  │ │ │                                  ││
│ └───────────────┘ │ └──────────────────────────────────┘│
├───────────────────┴─────────────────────────────────────┤
│ Status: file.rs:42  Ln 10, Col 5        Disk: 83%      │
└─────────────────────────────────────────────────────────┘
```

The left column above shows two stacked panels sharing the column with their own heights; on the right, a single panel takes the full column. Pressing `Alt+F11` collapses every non-focused panel in the active column to its title row (one-row preset), pressing it again restores the previous heights.

## Core Architectural Components

### 1. Layout System

#### 1.1 LayoutManager

**Location:** `crates/layout/src/lib.rs`

The `LayoutManager` owns the split-layout state. It manages:

**Components:**
- `panel_groups: Vec<PanelGroup>` - Horizontal arrangement of panel groups
- `focus: usize` - Current focus (index of active panel group)

**Key Responsibilities:**
- Adding panels with automatic stacking based on width threshold
- Managing horizontal navigation (Alt+Left/Right)
- Managing vertical focus within a group (Alt+Up/Down)
- Smart panel stacking/unstacking between groups (Alt+Backspace, F11)
- Proportional width redistribution when the terminal resizes
- Closing panels and cleaning up empty groups

**Focus Management:**
Focus is a simple `usize` index indicating which panel group is currently active. The focused group receives keyboard/mouse input and is highlighted in the UI.

#### 1.2 PanelGroup

**Location:** `crates/layout/src/panel_group.rs`

A `PanelGroup` represents a vertical split of panels sharing one column.

**Structure:**
```rust
pub struct PanelGroup {
    panels: Vec<Box<dyn Panel>>,         // Panels in this group
    expanded_index: usize,               // Focused panel (active border)
    pub width: Option<u16>,              // Column width (None = auto-distribute)
    split_heights: Option<Vec<u16>>,     // Cached per-panel heights
    fullscreen_cache: Option<Vec<u16>>,  // Saved heights from before
                                         // entering the fullscreen preset
}
```

**Layout behaviour:**
- Every panel in the group is visible. The minimum height per panel is one row (the title bar).
- `split_heights` is the per-panel height cache. `None` means "no cache — derive equal distribution on first use". Heights are rescaled proportionally whenever the column height changes.
- Pressing `Alt+F11` (or the bound `toggle_fullscreen_panel` action) toggles a fullscreen preset: the focused panel takes the column's full height, the others collapse to one row each. The pre-toggle heights are stashed in `fullscreen_cache` so a second press restores them.
- While the preset is active, switching focus with `Alt+Up` / `Alt+Down` (`prev_panel` / `next_panel`) re-applies the preset to the new focus — visually identical to a classic accordion view.
- `Alt+Shift+=` / `Alt+Shift+-` (`panel_grow_vertical` / `panel_shrink_vertical`) grow / shrink the focused panel by 1 row, taking from / giving to a neighbour with available room (cascade).

**Key Operations:**
- `add_panel()` / `insert_panel()` / `remove_panel()` - mutate panels and rebalance the height caches.
- `set_expanded()` / `next_panel()` / `prev_panel()` - move focus; re-apply the preset when active.
- `toggle_fullscreen()` - turn the preset on or off.
- `grow_focused()` / `shrink_focused()` - adjust the focused panel's height.
- `resize_panel_divider()` - apply a delta to the divider above a given panel (used by the mouse drag handler).

#### 1.3 Automatic Stacking

When adding a new panel via `LayoutManager::add_panel()`:

```rust
let new_width_if_split = available_width / (num_groups + 1);

if new_width_if_split < config.auto_stack_threshold {
    // Stack vertically in the active group (split with cached heights)
    active_group.add_panel(panel);
} else {
    // Create a new horizontal group
    let new_group = PanelGroup::new(panel);
    panel_groups.push(new_group);
}
```

**Default threshold:** `auto_stack_threshold = 80` characters

This ensures panels always have enough space to be usable.

### 2. Panel System

#### 2.1 Panel Trait

**Location:** `crates/core/src/panel.rs`

All panels implement the `Panel` trait, which defines the interface for interactive terminal panels:

```rust
pub trait Panel: Any {
    /// The panel's type name, stable across sessions
    fn name(&self) -> &'static str;

    /// Panel title, shown in the header
    fn title(&self) -> String;

    /// Take the theme and config before rendering
    fn prepare_render(&mut self, theme: &Theme, config: &Arc<Config>) {}

    /// Render the content; `ctx` carries the theme, the config and the focus
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext);

    /// Handle a key; the events returned ask the app to act
    fn handle_key(&mut self, chord: KeyChord) -> Vec<PanelEvent>;

    /// Handle the mouse
    fn handle_mouse(&mut self, event: MouseEvent, panel_area: Rect) -> Vec<PanelEvent> { vec![] }

    /// Periodic work: background results, animations
    fn tick(&mut self) -> Vec<PanelEvent> { vec![] }

    /// Commands from the app, such as a file change or a resize
    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult { CommandResult::None }

    /// Close with no question once nothing is left to show
    fn should_auto_close(&self) -> bool { false }

    /// The question to ask before closing, if any
    fn needs_close_confirmation(&self) -> Option<String> { None }

    /// Working directory for new panels
    fn get_working_directory(&self) -> Option<PathBuf> { None }

    // ... other methods
}
```

#### 2.2 Panel Implementations

**FileManager** (`crates/panel-file-manager/src/lib.rs`)
- Browse files and directories
- File operations (create, delete, copy, move)
- Git status integration
- Clipboard support
- Batch operations
- Drag-and-drop selection

**Editor** (`crates/panel-editor/src/lib.rs`)
- Text editing with undo/redo
- Syntax highlighting via tree-sitter (23 languages)
- Search and replace with inline find bars
- Line numbers, cursor position, word wrap
- Word navigation (Ctrl+Left/Right), paragraph/symbol navigation (Ctrl+Up/Down)
- Auto-indentation with split-bracket indent
- Auto-close brackets and quotes
- Git diff visualization in line numbers
- LSP integration (completion, hover, go to definition)
- File saving with Save As and executable checkbox

**Terminal** (`crates/panel-terminal/src/lib.rs`)
- Full PTY (pseudo-terminal) support
- Shell integration
- Scrollback buffer
- Text search across scrollback and visible buffer (`Searchable` trait)
- ANSI color support
- Resize handling

**Journal** (`crates/panel-misc/src/journal/`)
- Application log viewer
- Panel information

**GitStatus** (`crates/panel-git-status/src/lib.rs`)
- Repository status overview
- File staging/unstaging
- Branch switching
- Commit creation

**GitLog** (`crates/panel-git-log/src/lib.rs`)
- Commit history with ASCII graph
- Diff viewing
- Commit hash copying

**GitDiff** (`crates/panel-git-diff/src/lib.rs`)
- Inline diff view
- Syntax-highlighted diffs

**Diagnostics** (`crates/panel-diagnostics/src/lib.rs`)
- LSP diagnostics display
- Error/warning navigation

**Operations** (`crates/panel-operations/src/lib.rs`)
- Background file operation tracking
- Progress display for copy/move/delete

**Outline** (`crates/panel-outline/src/lib.rs`)
- Structural code navigation with tree-sitter queries
- Symbol list synced with active editor
- Navigate to symbol on Enter
- Cursor tracking and live updates

**Image** (`crates/panel-image/src/lib.rs`)
- Native image rendering (Kitty, iTerm2, Sixel protocols)
- Fallback to Unicode block characters

**Agent** (`crates/panel-agent/src/lib.rs`)
- A coding agent's transcript above a multi-line input, tool calls folded to one line each
- Permission cards, questions and cards the agent offers (a command, a `/goal`, a `/loop`)
- Runs termide's own loop or an external agent over ACP (see [Coding agent](#12-coding-agent))

**Debug** (`crates/panel-debug/src/lib.rs`)
- A DAP session: the call stack of the stopped thread, the selected frame's variables, the program's output
- Evaluated expressions listed under the scopes

**Previews** — read-only views of a file, re-read when it changes
- Markdown (`crates/panel-markdown`) and HTML (`crates/panel-html`), rendered through `crates/richtext`
- Mermaid diagrams (`crates/panel-mermaid`, layout in `crates/mermaid`)
- Delimited tables (`crates/panel-csv`) and databases (`crates/panel-db`)

**Binary** (`crates/panel-binary/src/lib.rs`)
- Hex/ASCII view and editing of a binary file

**Plugin list** (`crates/panel-plugin-list/src/lib.rs`)
- A plugin's panel: groups of rows with the actions the plugin offers on each, drawn and driven by termide

**Help window** (`crates/modal/src/help.rs`) — a modal, not a panel
- Dynamic help content generated from keybindings config (`crates/modal/src/help_content.rs`)
- Opens on the section of the focused panel (sections name their panels)
- Filtered by typed text; pseudo-graphic tables with full-width layout

### 3. Event Handling

#### 3.1 Event Loop

**Location:** `crates/app/src/app/mod.rs`

Main event loop structure:

```rust
while !state.should_quit {
    match event_handler.next()? {
        Event::Key(key) => self.handle_key_event(key)?,
        Event::Mouse(mouse) => self.handle_mouse_event(mouse)?,
        Event::Resize(w, h) => state.update_terminal_size(w, h),
        Event::Tick => {
            // Periodic updates
            self.update_panels_tick()?;
            self.system_monitor.update(&mut self.state);
        }
    }
    self.render(terminal)?;
}
```

**Event Types:**
- **Key** - Keyboard input (hotkeys, text input)
- **Mouse** - Mouse clicks, drags, scroll
- **Resize** - Terminal size change
- **Tick** - Periodic timer (resource monitoring, panel updates)

#### 3.2 Key Handler

**Location:** `crates/app/src/app/key_handler.rs`

Handles keyboard input with priority:

1. **Modal captures input first** (if open)
2. **Global hotkeys** (Alt+M, Alt+H, Alt+Q, etc.)
3. **Panel management** (Alt+Left/Right, Alt+Up/Down, Alt+X, etc.)
4. **Active panel** (via `panel.handle_key()`)

**Cyrillic Support:**
Keyboard layout translation via `termide_keyboard::KeyNormalizer::canonicalize()` allows hotkeys to work with Russian keyboard layout.

#### 3.3 Mouse Handler

**Location:** `crates/app/src/app/mouse_handler.rs`

Handles mouse input:

**Panel Title Bar:**
- Click `[≡]` button → Open panel action context menu (Close / Split / Merge / Move)
- Click title area → Activate panel (double-click on file manager → directory picker)
- **Drag title area** → Two-mode gesture:
  - Drop inside the source group's column → vertical resize (the divider above the dragged panel snaps to the cursor).
  - Drop in another column or between columns → panel move: a thick line shows where the panel would land; release over another panel's header inserts into that group, between groups creates a new one. `Escape` cancels.

**Panel Content:**
- Clicks forwarded to `panel.handle_mouse()`
- Each panel handles its own mouse interactions

**Menu Bar:**
- Click menu items to activate

#### 3.4 Modal Handler

**Location:** `crates/app/src/app/modal_handler.rs` and `crates/modal/src/`

Handles interactive modal dialogs:

**Modal Types** (crate `termide-modal`):
- **Input** — text input (file name, directory name, etc.)
- **Confirm** — Yes/No confirmation
- **Select** / **EditableSelect** — choose from options (with optional editing)
- **Choice** — horizontal choice buttons
- **Info** — informational display with **scrollable content** (script reports, system info); scrollbar on the right border, `↑↓/PageUp/PageDown/Home/End` and mouse-wheel
- **InfoAction** — info window with extra action buttons
- **Settings** — full-screen configuration modal with **sidebar layout**. Split into submodules under `crates/modal/src/settings/`:
  - `settings.rs` — `SettingsModal` struct, rendering, key/mouse handling
  - `settings/fields.rs` — declarative field data (`FieldType`, `FieldDescriptor`, `ContentRow`, helpers `fields_for_tab`, `get_field_value`, `toggle_field`, `cycle_enum_*`)
  - `settings/kb.rs` — keybinding tables and macros (`kb_get!`/`kb_set!`, `KB_SECTIONS`, `kb_binding_names`, `get/set_kb_value`, `format_key_event`)
- **Progress** — progress bar for long-running operations
- **Commit** / **Conflict** / **RenamePattern** / **Projects** / **DirectoryPicker** / **SaveAs** / **BookmarkAdd** / **Calendar** / **CommandPalette** / **ScriptCreate** — specialised dialogs for individual operations

Shared helpers live in `crates/modal/src/base.rs` (`render_modal_block`, `button_style`).

**Input Capture:**
When modal is open, keyboard input goes to modal first. Escape closes modal.

### 4. Rendering Pipeline

#### 4.1 Main Rendering

**Location:** `src/ui.rs` (`render_layout_with_accordion`)

Rendering flow:

```rust
fn render_main_area(frame, layout_manager, state) {
    // 1. Compute column widths (proportional, with min_panel_width floor).
    let horizontal_chunks = calculate_horizontal_layout();

    // 2. For each column, drive vertical constraints from the group's
    //    cached split heights (or equal distribution as a fallback).
    for group in groups {
        let vertical_chunks =
            termide_layout::compute_vertical_constraints(group, area_height);

        // 3. Render each panel. Panels with height >= 2 render their
        //    full content + complete border (top, sides, AND bottom);
        //    height==1 panels fall back to header-only rendering.
        let mut prev_was_accordion = false;
        for (idx, panel) in group.panels().enumerate() {
            let area = vertical_chunks[idx];
            let omit_bottom_border = area.height < 2;
            if !omit_bottom_border {
                render_expanded_panel(panel, area, omit_bottom_border, ...);
            } else {
                render_collapsed_panel(panel, area, ...);
            }
            // Top-row corners chosen by context: └┘ for the last
            // panel when collapsed (group closes off visually),
            // ├┤ when both this and the previous panel are
            // accordions (continuity), otherwise ┌┐.
            patch_top_corners(area, idx, prev_was_accordion, &group);
            prev_was_accordion = area.height < 2;
        }
    }

    // 4. Render modal (if open).
    if let Some(modal) = state.active_modal {
        render_modal(modal, ...);
    }
}
```

Every panel with `height >= 2` draws its own complete border; two adjacent panels show two consecutive border rows (bottom of upper + top of lower) so the focused panel is fully framed in its accent colour on all four sides. Accordion-collapsed `height == 1` panels keep top-only borders, with their top corners switching between `┌┐`, `├┤`, and `└┘` depending on what sits above and whether they are the last panel in the group.

#### 4.2 Panel Rendering

**Location:** `crates/ui-render/src/panel_rendering.rs`

**Full panel (height ≥ 2 rows):**
- Border with the `[≡]` action button and emoji + title (e.g. `[≡] 📁 Files`)
- Full content area
- Scrollable if content exceeds area
- The bottom border is always rendered for `height >= 2` panels; between two adjacent panels you see two consecutive border rows so the focused panel is fully framed in its accent colour on all four sides

**Collapsed panel (height = 1 row, only when shrunk to the minimum):**
- Title bar only: `─[≡] 📁 Files ─────`
- Takes one row
- Click the title to focus the panel; press `Alt+F11` or `Alt+Shift+=` to grow it

**Icon Mode:**
Panel titles show emoji icons based on panel type (📁 file manager, 💻 terminal, 📝 editor, 🔄 operations, 🚧 diagnostics, 📑 outline, 🎨 image, etc.). All icons are chosen to be reliably 2-cells wide in modern terminals so the title alignment after the icon stays stable. Icon mode is configured via `icon_mode` in `[general]` settings:
- `auto` (default) — emoji if terminal supports it, plain `[≡]` otherwise
- `emoji` — always show emoji icons
- `unicode` — no icons, no arrows, just `[≡]`

**Drag Overlay:**
When a panel is being dragged by its top border, `render_drag_overlay()` (in `src/ui.rs`) runs after the main panel render and before dropdowns/modals. The intent (`PanelDragIntent::ResizeAbove`, `PanelDragIntent::Move { target: IntoGroup, drop_y }`, or `PanelDragIntent::Move { target: NewGroup, .. }`) drives what is drawn: a thick `━` line at `drop_y` for `ResizeAbove` and `IntoGroup` (the prospective divider / split row), or a thick `┃` line at the gutter column for `NewGroup`. No ghost icon — the user reads the operation from the line shape and position. Hit-testing reuses `calculate_panel_rects` / `classify_panel_drag` / `compute_drop_target` from `termide_layout` so the mouse handler and the renderer agree on geometry. A separate `render_v_divider_ghost` overlay handles the in-group bottom-border drag (`Vertical­Divider­Drag­State`), drawing a `━` line across the affected group's width.

**Border Rendering:**
Borders and buttons are drawn by `panel_rendering.rs`, then panel's `render()` method draws content in the inner area.

### 5. State Management

#### 5.1 AppState

**Location:** `crates/app/src/state.rs`; the parts it is made of live in `crates/state/src/` (`ai_section.rs`, `batch.rs`, `operations.rs`, `pending_action.rs`, `ui.rs`)

Central state container (an excerpt):

```rust
pub struct AppState {
    pub should_quit: bool,                        // Exit flag
    pub ui: UiState,                              // Focus, messages, menus
    pub terminal: TerminalState,                  // Width, height
    pub active_modal: Option<ActiveModal>,        // Current modal
    pub pending_action: Option<PendingAction>,    // What the modal's answer does
    pub batch: BatchOperationState,               // Running batch, those waiting, uploads
    pub operation_manager: Option<OperationManager>, // Background file operations
    pub theme: &'static Theme,                    // Current theme
    pub config: Arc<Config>,                      // User configuration
    // ... other fields
}
```

**Thread Safety:**
Most state is single-threaded (TUI runs on main thread). File system watcher uses channels for cross-thread communication.

#### 5.2 Configuration

**Location:** `crates/config/src/settings.rs`

User configuration loaded from TOML:

```rust
pub struct Config {
    pub general: GeneralSettings,                  // General: theme, language, icon_mode, vim_mode, resource monitor interval, keybindings
    pub editor: EditorSettings,                    // Tab size, word wrap, git diff, auto-indent, blame
    pub file_manager: FileManagerSettings,         // Extended view width, directory sizes, keybindings
    pub git_status: GitStatusSettings,             // Keybindings
    pub git_diff: GitDiffSettings,                 // Keybindings
    pub git_log: GitLogSettings,                   // Keybindings, Unicode graph
    pub database: DatabaseSettings,                // Keybindings
    pub viewer: ViewerSettings,                    // Keybindings
    pub terminal: TerminalSettings,                // Shell, scrollback, shell integration, keybindings
    pub lsp: LspSettings,                          // LSP servers, completion, hover
    pub debug: DebugSettings,                      // Debugger launch settings
    pub logging: LoggingSettings,                  // Log file, minimum level
    pub vfs: VfsSettings,                          // VFS connection timeout
    pub vault: VaultSettings,                      // Password vault auto-lock
    pub highlight: HighlightSettings,              // Custom keyword languages
    pub ai: AiSettings,                            // Model connections and the coding agent
    pub plugins: BTreeMap<String, PluginSettings>, // Per-plugin switches and settings
}
```

**Default Locations:**
- Linux: `~/.config/termide/config.toml`
- macOS: `~/Library/Application Support/termide/config.toml`
- Windows: `%APPDATA%\\termide\\config.toml`

### 6. Theme System

**Location:** `crates/theme/src/lib.rs`

**Built-in Themes:** 44 themes (Dracula, Nord, Monokai, Matrix, Pip-Boy, etc.)

**Custom Themes:** Load from `~/.config/termide/themes/*.toml`

**Theme Structure:**
```rust
pub struct Theme {
    pub fg: Color,                // Foreground
    pub bg: Color,                // Background
    pub accented_fg: Color,       // Focused elements
    pub disabled: Color,          // Disabled/unfocused
    pub selected_bg: Color,       // Selection background
    // ... syntax highlighting colors
}
```

**Loading Priority:**
1. User themes (in config dir)
2. Built-in themes
3. Fallback to default

### 7. Internationalization

**Location:** `crates/i18n/`

Language support via TOML-based translation files loaded at compile time:

```
crates/i18n/
├── src/
│   ├── lib.rs      # Translation trait and runtime
│   └── runtime.rs  # Language detection and loading
└── i18n/           # Translation files
    ├── bn.toml     # Bengali
    ├── de.toml     # German
    ├── en.toml     # English
    ├── es.toml     # Spanish
    ├── fr.toml     # French
    ├── hi.toml     # Hindi
    ├── id.toml     # Indonesian
    ├── ja.toml     # Japanese
    ├── ko.toml     # Korean
    ├── pt.toml     # Portuguese
    ├── ru.toml     # Russian
    ├── th.toml     # Thai
    ├── tr.toml     # Turkish
    ├── vi.toml     # Vietnamese
    └── zh.toml     # Chinese
```

**Languages:** 15 supported (Bengali, Chinese, English, French, German, Hindi, Indonesian, Japanese, Korean, Portuguese, Russian, Spanish, Thai, Turkish, Vietnamese)

**Detection:**
1. `config.language` setting
2. `LANG` / `LC_ALL` system variables
3. Default to English

### 8. Project Layouts

**Location:** `crates/project/src/lib.rs`

Each project's panel layout is saved and restored (`ProjectLayout`):

**Storage Location:** everything termide keeps for a project, but its agent
sessions, lives in one flat directory per project
(`crates/project/src/store.rs`):

- Linux: `~/.local/share/termide/projects/<name>-<hash>/`
- macOS: `~/Library/Application Support/termide/projects/<name>-<hash>/`

`<name>` is the root's directory name reduced to `[A-Za-z0-9_-]`, `<hash>` 12
hex digits of the root's canonical path, so no character of a path needs
escaping. The root itself is read from `project.toml`, never from the name.

```
projects/<name>-<hash>/
├── project.toml   # root = "/path"; [layout]
├── trust.toml     # [ai.permissions] "allow always" rules; [approved]
├── owner.lock     # held by the instance that has the project open
├── owner.toml     # which instance that is
├── logs/          # <date>-<time>.log, one per run, kept 24 hours
└── buffers/       # <date>-<time>.txt, unsaved editor contents
```

The agent sessions stay under `ai/sessions/<project path>/`, beside the
agents. A project lives as long as the user keeps it: deleting it from the
Projects menu or the switcher (`F8`) removes its directory, and its agent
sessions too when the user says so. Nothing is deleted by age but the logs; a
directory left with nothing in it is dropped at startup.

A delete or a move first claims the project's `owner.lock`, so a project open
in another instance is never taken from under it, and the lock file goes last,
still held.

A data directory from before this layout — `sessions/`, or `projects/` as a
tree mirroring the project paths with `session.toml`, `session-*.log` and
`unsaved-*` files, plus the `trust/` and `locks/` trees — is folded into it on
the first start; the **Journal** panel reports each move and any failure. An
older termide running beside a newer one does not see the other's locks.

**Features:**
- Automatic layout save on exit
- Panel layout restoration on startup
- Project switching via the Projects menu
- Projects whose root no longer exists are marked ✗ in the menu

`project.toml` is replaced atomically (written to a temporary file, synced,
renamed), as are the unsaved buffers, so a crash never leaves half a file. A
`project.toml` that cannot be parsed — damaged, or written by a newer termide
— is renamed to `project.toml.broken-<time>` and reported in the **Journal**;
the project then opens in the default layout with its unsaved buffers
recovered as editor panels, and the next save writes a fresh file without
destroying the old one.

**Layout File Format:**
```toml
root = "/home/user/project"

[layout]
focused_group = 0

[[layout.panel_groups]]
expanded_index = 1            # focused panel within the group
width = 80                    # column width (None = auto-distribute)
split_heights = [12, 6]       # per-panel heights (omitted when uncached)
fullscreen_cache = [10, 8]    # heights to restore on Alt+F11 toggle-off

[[layout.panel_groups.panels]]
type = "file_manager"
path_or_url = "/home/user/project"

[[layout.panel_groups.panels]]
type = "editor"
path = "/home/user/project/main.rs"
```

A legacy `mode = "accordion"` field is still accepted on read and triggers a one-time migration to the fullscreen preset (current code never writes it).

### 9. VFS (Remote Filesystems)

**Location:** `crates/vfs/src/`

A pure-Rust VFS layer makes remote servers look like local
directories to the rest of the app. No native OpenSSL or libssh —
SFTP runs on `russh` + `russh-sftp`, FTPS on `rustls`, SMB on `smb2`,
NFSv3 on `nfs3_client`. Builds work
statically on Alpine / musl.

**Supported protocols:** `sftp://`, `ftp://`, `ftps://`, `smb://`,
`nfs://`.

**Key components:**
- **`VfsProvider` trait** (`crates/vfs/src/traits.rs`) — abstract
  filesystem API used by FileManager, file-ops, editor: `list_dir`,
  `read_file`, `write_file`, `delete`, `upload`,
  `upload_with_progress`, etc. Every call returns a `VfsOperation<T>`
  whose receiver the caller polls — there is no blocking variant.
- **`VfsManager`** (`crates/vfs/src/lib.rs`) — provider cache keyed
  by `(scheme, host, port, user)`; evicts entries whose actor died.
- **SFTP actor** (`crates/vfs/src/sftp/`) — a single tokio task
  owns the `russh-sftp` session and handles small atomic commands
  (`OpenRead` / `ReadChunk` / `WriteChunk` / `CloseHandle` / `Stat`
  / `ListDir` / `MkdirRecursive` / …). Chunk loops live on the sync
  worker side, polling pause/cancel between dispatches.
- **SMB and NFS** (`crates/vfs/src/smb.rs`, `nfs.rs`) — async clients
  driven on one shared tokio runtime (`rt.rs`). Their uploads and
  downloads, a file or a whole tree, run in `chunked.rs` on a thread of
  their own, a piece per blocking call, with progress, pause and cancel
  between pieces.
- **URL parsing** (`crates/vfs/src/url.rs`) — UTF-8 round-trip with
  percent-decoded paths so non-ASCII filenames survive.
- **Authentication** — SSH agent → `~/.ssh/config` `IdentityFile`
  → default keys (`id_ed25519` / `id_rsa` / `id_ecdsa` / `id_dsa`)
  → password, with all four selectable as explicit `AuthMethod`
  variants for users who don't want the auto chain.

**Cancel safety:** transfers cancel between chunks. Uploads go to a part
beside the target and are renamed over it once whole (`remote_part.rs`,
shared by all remote providers), so a cancel leaves the old file and
nothing else. Same-connection renames stay server-side
(no download-then-upload). See `doc/en/vfs.md` for the user view
and `doc/en/operations.md` for the cancel flow.

### 10. Password Vault

**Location:** `crates/secrets/` (storage), `crates/app/src/app/vault.rs`
(prompts and routing), `crates/core/src/credentials.rs` (contract).

`termide-secrets` is a UI-free vault: one TOML file whose secrets are
sealed to an X25519 public key, with the private key encrypted under an
Argon2id-derived master key. Storing needs only the public key; reading
needs the unlocked private key. Writes are read-modify-write under a lock
file, then an atomic rename.

Panels never see the vault. A panel whose login was refused emits
`PanelEvent::CredentialsRequired { url, attempt }` with a password-free
URL. The app answers in one of two ways:

- from the vault, after asking for the master password if it is locked;
- by asking the user.

It then broadcasts `PanelCommand::ProvideCredentials` (or
`CancelCredentials`), and the panel waiting for that URL takes it. On
success the panel emits `CredentialsAccepted`, and only then is a password
the user asked to keep written. Git network operations take the same path
from the app side, recognised from git's stderr and retried through the
askpass helper. The pending action of every vault prompt is a bare
`PendingAction::Vault`; what the prompt is for, secrets included, stays in
the app's `VaultState`. See `doc/en/passwords.md` for the user view.

### 11. Key Dependencies

**Ratatui** - Terminal UI framework
- Widget-based rendering
- Buffer system for efficient updates
- Layout system (Rect, Constraints)

**Crossterm** - Cross-platform terminal manipulation
- Event handling (keyboard, mouse, resize)
- Terminal control (cursor, colors, clear)
- Raw mode management

**Tree-sitter** - Syntax highlighting
- Parser generators for 23 languages
- Incremental parsing for performance
- Query system for syntax highlighting

**Ropey** - Text buffer
- Efficient line-based text storage
- UTF-8 aware
- Rope (B-tree of text chunks) internally

**Portable-pty** - PTY implementation
- Cross-platform pseudo-terminal
- Shell integration
- Resize support

**Sysinfo** - System monitoring
- CPU usage
- Memory usage
- Disk space

### 12. Coding Agent

The agent panel is a front end; the agent itself is split into crates
with no UI:

| Crate | Role |
|---|---|
| `agent-core` | Messages, the tool trait, the agent loop, steering queues, sessions on disk, `AGENT.md` definitions |
| `agent-providers` | Model endpoints: OpenAI-compatible and Anthropic-compatible chat APIs |
| `agent-tools` | Built-in tools: `read`, `edit`, `write`, `shell`, `start_session` and the rest |
| `agent-acp` | An external agent (Claude Code, Codex, Gemini CLI) over ACP behind the same panel |
| `agent-mcp` | Tools from MCP servers, over stdio or Streamable HTTP |
| `agent-hooks` | Command hooks run before and after tool calls |
| `agent-recall` | The `recall` tool: ranked search over sessions, git history and files |
| `agent-web` | `fetch` and `web_search`, over HTTP or a local Chrome |

`crates/app/src/app/agent_panel/` wires them to the app: the connections
a panel runs on, the tools each agent gets, delegated tasks and their
routes, and the bridges through which a tool reaches the app's state
(debugger, language servers, other panels). See `doc/en/agent.md` for the
user view and `doc/en/agent-design.md` for the design.

## Design Decisions

### Why Split Layout with a Fullscreen Preset?

**Problem:** Terminal space is limited and multi-panel IDEs often feel cramped, but binary "one-expanded, rest collapsed" layouts also throw away cases where the user wants to see two or three panels at adjusted heights at once.

**Solution:** Adjustable split layout per group, plus a one-key fullscreen preset:
- Every panel in a group is visible by default; the user picks heights via mouse drag (the panel's bottom border or its title bar), `Alt+Shift+=` / `Alt+Shift+-`, or any combination thereof.
- `Alt+F11` toggles a "fullscreen current panel" preset that mirrors the legacy accordion view (one panel takes the full column, others collapse to one row), with the previous heights stashed for instant restore.
- Heights are cached and rescaled proportionally when the terminal resizes.
- Automatic stacking still kicks in when the terminal is too narrow (`auto_stack_threshold`).

### Why Dynamic Panels?

**Benefit:** Users can open as many panels as needed:
- Multiple editors for different files
- Multiple terminals for different tasks
- Multiple file managers for different directories

**Challenge:** Managing many panels efficiently
- The fullscreen preset gives a clutter-free single-panel view on demand
- Hotkeys provide fast navigation
- Welcome screen auto-closes

### Why Trait-Based Panels?

**Flexibility:** New panel types can be added without changing core code
- Implement `Panel` trait
- Add to panel creation logic
- Works with existing layout system

**Polymorphism:** `Box<dyn Panel>` allows heterogeneous collections
- Single `Vec<Box<dyn Panel>>` holds all panel types
- Uniform rendering and event handling
- Dynamic dispatch overhead is negligible for TUI

## Performance Characteristics

**Rendering:** O(n) where n = number of panels in visible groups
- Panels with height ≥ 2 render their full content; panels collapsed to one row render only the title bar
- Each `height >= 2` panel draws its own bottom border so adjacent panels show two consecutive border rows — the focused panel is framed in its accent colour on all four sides

**Event Handling:** O(1) for most operations
- Direct index access to focused panel
- Hash map lookups for key bindings

**Memory:** Linear with panel count
- Each panel owns its state
- Shared AppState is small
- No excessive cloning (uses references)

**File Operations:** Asynchronous where possible
- FS watcher uses separate thread
- Debouncing prevents excessive updates

### Async Pipelines

Several startup and hot-path operations that used to block the
render loop now run on worker threads, polled from each panel's
`tick()`. The pattern is the same in every case: spawn a worker,
park a `mpsc::Receiver` on the panel, swap the result in when
`try_recv()` returns. References below point to where each pipeline
lives.

| Pipeline                              | Worker location                                                 | Polled in                                                                          |
|---------------------------------------|-----------------------------------------------------------------|------------------------------------------------------------------------------------|
| FileManager initial directory read    | `crates/panel-file-manager/src/lib.rs` (`start_async_reload`)   | `check_async_reload` from app's per-tick `check_background_panel_updates`          |
| FileManager subtree expand            | `crates/panel-file-manager/src/lib.rs` (`start_listing`)        | `poll_pending_expansions` from same path; placeholder rows show `…` until resolved |
| FileManager per-entry git status      | `crates/panel-file-manager/src/git_status.rs`                   | `check_git_status_async`; `apply_git_statuses` reapplies if dir read raced ahead   |
| Git status / log panel refresh        | `crates/panel-git-status/src/lib.rs`, `panel-git-log/src/lib.rs`| `poll_refresh` in each panel's `tick`                                              |
| Git repo discovery (RepoManager)    | `crates/git/src/repo_manager.rs` (`spawn_repo_walk`)            | `RepoManager::poll` from git panel `tick`; nested repos and submodules to depth 3, clones a repo ignores or does not track from one `git ls-files --others --directory`, repositories enclosing the project dropped once the walk lands |
| Layout restore — panels in parallel   | `crates/app/src/layout_store.rs` (`construct_panel` per panel)| Joined synchronously after spawn so the slowest panel still gates the first frame  |
| Watcher repo registration             | `crates/watcher/src/lib.rs` (`watch_repository`)                | `poll_pending` in app main loop; inotify installs chunked at `INSTALL_CHUNK`/tick, FSEvents (macOS) one recursive root watch with `.gitignore` filtering on delivery |
| Directory size walk (wide-view)       | `crates/panel-file-manager/src/utils.rs` (`shared_dir_size_cache`) | Per-frame `try_recv` against shared cache; budget enforced per walk             |

The SFTP/FTP backend uses a different pattern — a dedicated tokio
runtime owns the connection and a chunk-as-command actor (see
`crates/vfs/src/sftp/`). The sync worker drives the chunk loop and
polls pause/cancel flags between dispatches, so a paused transfer
leaves the actor free to serve other panels' metadata requests.

## Future Architecture Considerations

**Potential Improvements:**

1. **Plugin panels beyond lists**
   - Plugins (`crates/plugins`, see `plugins-design.md`) already open list
     panels (`crates/panel-plugin-list`); panels drawn from a rich-text model
     a plugin sends are the next stage

2. **Collaborative editing**
   - Several people, or several instances, editing one buffer

## Debugging Architecture

**Log System:**
- Each run logs to its own file in the project's `logs/` directory, or to `[logging] file_path` (see the developer guide)
- Levels: trace, debug, info, warn, error
- Timestamp and component prefixes
- Logs older than 24 hours are removed at startup

**Debug Panel:**
- Live view of application state
- Recent log entries
- Panel inspection
- Performance metrics

**Panic Handling:**
- Restore terminal on panic
- Write panic info to log
- Show error message to user

## Security Considerations

**Terminal Injection:**
- ANSI escape sequences filtered in terminal panel
- User input sanitized before shell execution

**File Operations:**
- Symlink attacks prevented
- Path traversal checks
- Permission checks before operations

**Resource Limits:**
- File size limit (50 MB) for editor
- Scrollback buffer limit for terminal
- A log file past 10 MB is set aside as `<name>.1` and begun afresh

**Untrusted projects:**
A project's files come with the repository, so nothing in them decides what
termide runs, where a key is sent, or how freely the agent acts.
- `.termide/config.toml` passes through `config::layer_rules`: programs
  (debuggers, LSP servers, shell, browser), the log file, a connection's
  address and key variable, the agent's mode and `allow` rules, the `auto`
  mode reviewer, where the agents run, the limit on the messages agents pass one another and the vault's lock time are dropped
  from it; the settings modal shows those fields as global-only
- Plugins live only in the global plugins directory; a project switches one
  within the mode the global config gives it
- A project's MCP servers, hooks and `commands.toml` commands start only once
  approved as they are configured (`agent_core::approvals`), and its agents
  start only in `plan` or `ask` and are never external ones
- git is started through `fsutil::git_in_path`: a directory of a clone laid out
  as a bare repository, whose `config` could name a program for git to run, is
  refused (`safe.bareRepository=explicit`), and `core.fsmonitor` is off. Git
  filters of a `.git/config` unpacked from an archive are still run
- What the user decides for a project — approvals, "allow always" rules — is
  kept in the project's `trust.toml` in termide's data directory, never in
  the project

## Conclusion

Termide's architecture prioritizes:
- **Flexibility** - Dynamic panel system adapts to user needs
- **Efficiency** - Adjustable split layout with a one-key fullscreen preset maximises usable space without giving up multi-panel views
- **Extensibility** - Trait-based design allows easy additions
- **Robustness** - Defensive programming prevents crashes
- **Performance** - Efficient rendering and event handling

The split-with-fullscreen layout system is the key innovation that differentiates Termide from traditional multi-panel terminal applications.
