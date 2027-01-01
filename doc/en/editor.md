# Text Editor

The text editor panel provides a functional editor for working with text files with syntax highlighting support for various programming languages.

## Key Features

- **Syntax Highlighting**: Automatic highlighting for popular programming languages (Rust, Python, JavaScript, C/C++, Go, etc.)
- **Git Diff Visualization**: Real-time visualization of changes compared to HEAD with background-colored line numbers (green for added, yellow for modified) and auto-contrast foreground, deletion markers showing count of deleted lines
- **Search and Replace**: Text search with case-sensitivity support and replacement of found matches
- **Edit History**: Undo and Redo actions
- **Clipboard**: Copy, cut, and paste via system clipboard
- **Auto-save**: Prompt to save when closing a file with unsaved changes
- **Word Navigation**: Move cursor by words with Ctrl+Left/Right, select by words with Ctrl+Shift+Left/Right
- **Auto-Indentation**: New lines automatically inherit the indentation of the current line; smart indent adds an extra level after `{`, `(`, `[`, `:`
- **Auto-Close Brackets**: Automatically insert matching closing brackets and quotes (`()`, `[]`, `{}`, `""`, `''`); typing a closing bracket skips over existing one; backspace between a pair deletes both

## Navigation

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `↑` / `↓`         | Move cursor up/down                        |
| `←` / `→`         | Move cursor left/right                     |
| `Home`            | Go to beginning of line                    |
| `End`             | Go to end of line                          |
| `PageUp` / `PageDown` | Scroll by one page                      |
| `Ctrl+Home`       | Go to beginning of document                |
| `Ctrl+End`        | Go to end of document                      |
| `Ctrl+Left`       | Move cursor to previous word               |
| `Ctrl+Right`      | Move cursor to next word                   |
| `Ctrl+Shift+Left` | Select to previous word                    |
| `Ctrl+Shift+Right`| Select to next word                        |
| `Ctrl+Up`         | Jump to previous paragraph/symbol boundary |
| `Ctrl+Down`       | Jump to next paragraph/symbol boundary     |
| `Ctrl+Shift+Up`   | Select to previous paragraph/symbol boundary |
| `Ctrl+Shift+Down` | Select to next paragraph/symbol boundary   |

`↑`/`↓` and `PageUp`/`PageDown` keep the cursor in its screen column, tabs and
wide characters counted as drawn. Passing through a shorter line does not lose
that column: the cursor returns to it on the next line long enough. Moving the
cursor any other way (arrows sideways, a click, a jump, an edit) starts from
its new column.

## Editing

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Ctrl+S` / `F2`   | Save file                                  |
| `Ctrl+Shift+S`    | Save As (with executable checkbox); asks before replacing another file |
| `Ctrl+Z`          | Undo last action                           |
| `Ctrl+Y` / `Ctrl+Shift+Z` | Redo undone action               |
| `Ctrl+D`          | Duplicate current line or selection        |
| `F8`              | Delete current line                        |
| `Ctrl+A`          | Select all                                 |
| `Backspace`       | Delete character to the left of cursor     |
| `Delete`          | Delete character to the right of cursor    |
| `Ctrl+Backspace`  | Delete word to the left (`Alt+Backspace` too once unbound from the global `toggle_stack`) |
| `Ctrl+Delete`     | Delete word to the right                   |
| `Enter`           | Insert new line (with auto-indentation)    |
| `Tab`             | Insert indent (configurable, default 4)    |
| `Ctrl+/` / `Ctrl+.` | Toggle comment (line/block); `Ctrl+.` needs a terminal with the Kitty keyboard protocol |

## Changes on disk

When the file changes outside the editor (a formatter, `git checkout`, the
[agent](agent.md)), a buffer without unsaved work reloads on its own and keeps
the cursor and the scroll position, clamped if the file got shorter. A buffer
with unsaved work keeps it: the title shows `[changed on disk]`, saving is
refused, and you choose between `Ctrl+Shift+R` to take the disk version
(discarding your changes) and `Ctrl+Shift+S` to save yours elsewhere.

Saving looks at the file itself first, so a write made a moment earlier is
caught even before the file watcher reports it: any other modification time,
older or newer, or another size counts as a change. A file that grew past the
50 MB limit while open is not reloaded, as it would not be opened: the buffer
keeps its text, the title shows `[changed on disk]`, and `Ctrl+Shift+R` says
the file is too large.

A file opened from a server is checked against the server before each save:
when it changed there since it was opened or last saved, the editor asks
whether to overwrite it with your version. Declining keeps your edits
unsaved.

Such a file is still the server's after a restart of termide: its editor opens
again, unsaved changes included, without connecting. The first save needs the
connection: when no file panel has one to that server, the file's folder opens
in a new panel, which connects and asks for a password if it must, and the
edits stay unsaved until you save again. When the local copy is gone (a reboot
may empty the temporary directory), the editor comes back only if it had
unsaved changes.

A file without write permission opens read-only, and the editor follows the
permission afterwards: once a version control system that keeps files
read-only until they are checked out (`p4 edit`) makes it writable, the editor
becomes editable, and it turns read-only again when the file does (`p4
revert`). A buffer with unsaved work is not made read-only. `Ctrl+E` overrides
the mode until the permission changes next; a file opened to view only stays
read-only. A plugin may take `Ctrl+E` over for a file that is read-only on
disk: the built-in Perforce plugin answers it with `p4 edit`, so the file is
checked out and the editor follows. Turning editing off in a file that is
opened in Perforce asks whether to revert it or only stop editing, and, with
unsaved changes, whether to save or discard them (see [Plugins](plugins.md)).

## Ending termide from outside

Quitting asks about unsaved changes. When termide is ended from outside
instead — its terminal window closed or the SSH connection dropped (SIGHUP),
`termide --kill` or `kill` (SIGTERM), SIGINT from another process — there is
nobody to ask, so nothing is discarded: each buffer with unsaved changes, file
or unnamed, is written to a backup in the project's state directory, the
layouts of all open projects are saved, and termide exits with status 128 plus
the signal's number (129 for SIGHUP), never 0. A crash of termide itself ends
the same way, with status 1 and the error on stderr.

An end termide cannot see coming — `kill -9`, a power cut — loses only the last
seconds: while it runs, changes are written to the same backups three seconds
after the last key or click, or after thirty while you keep typing. A backup
is deleted once its file is saved, its editor closed, or the changes discarded
by quitting anyway. A buffer over 8 MB is not backed up this way, and neither is
anything when termide was started with file arguments.

On the next start the file reopens with your changes on top of it: the buffer
shows as modified and the file on disk is untouched until you save, so undo
goes back to the disk version. If another program wrote the file in between,
the title shows `[changed on disk]` and saving is refused, as for a file
changed while it is open. If the file is gone, the changes open in an editor of
their own. The **Journal** lists what was kept and what was restored. Started
with file arguments (as `$EDITOR`), termide saves no layout, so the changes are
recovered as separate editors the next time termide opens that directory as a
project.

## Search and Replace

### Inline Search Bar (Ctrl+F)

Press `Ctrl+F` to open a find bar **docked at the bottom of the editor** (like
the file manager), with a titled top border (`─ Find ─` / `─ Replace ─`) that
separates it from the buffer above; the buffer stays visible and
matches highlight as you type. `Tab` switches focus between the bar and the
buffer zone: in the buffer zone the cursor moves and scrolls normally while the
bar stays open; `Tab` returns to the bar.

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Ctrl+F`          | Open the find bar                          |
| Type text         | Live search updates as you type            |
| `F3` / `Enter`    | Go to next match                           |
| `Shift+F3`        | Go to previous match                       |
| `Tab`             | Switch between the bar and the buffer zone |
| Arrows            | Move between fields/buttons (bar zone)     |
| `Escape`          | Close the bar                              |
| Mouse click       | Click the buttons / toggles                |

**Features:**
- Live search preview as you type; match counter (e.g., "3 of 12")
- Navigation buttons: ◄ Prev, Next ►
- `[.*] Regex` and `[Aa] Case` toggles — click them, or focus the buttons row
  and press `Enter` / `Space`. Regex is **off by default** (literal search).
- `Ctrl+R` re-runs the search against the current buffer (refresh).
- The query is preserved when the bar is closed

**Search behavior with the bar closed:**
- `F3` / `Shift+F3` step through matches in the buffer
- Any navigation/editing key deactivates search mode
- Reopening with `F3` restores the last query

### Inline Replace Bar (Ctrl+H)

Press `Ctrl+H` to open the find bar with a Replace field added.

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Ctrl+H`          | Open the find/replace bar                  |
| Type in Find      | Live search updates as you type            |
| `Tab` / arrows    | Move between Find, Replace and the buttons |
| `F3`              | Go to next match                           |
| `Shift+F3`        | Go to previous match                       |
| `Enter` (in Find) | Go to next match                           |
| `Enter` (in Repl) | Replace the current match                  |
| `Escape`          | Close the bar                              |
| Mouse click       | Click buttons (◄ Prev, Next ►, Replace, Replace all) or toggles |

**Features:**
- Two input fields: Find and Replace; live preview + match counter
- Button row, in order: `[Aa]` / `[.*]` toggles, **◄ Prev**, **Next ►**,
  **Replace**, **Replace all** (focus the row with `Tab` / arrows, then
  `Enter` / `Space`, or click):
  - **◄ Prev** / **Next ►** — navigate matches
  - **Replace** — replace the current match and move to the next
  - **Replace all** — replace every match (the status bar reports the count)
  as one undo step
- `[.*] Regex` and `[Aa] Case` toggles. With regex on, the Replace field
  supports `$1` / `${name}` capture groups; off (the default) it is literal.
  Each line is matched without its line break, so `$` matches at the end of
  every line and `\s+$` trims trailing whitespace without joining lines.
- Both find and replace text are preserved when the bar is closed.

The configurable `replace_current` (`Ctrl+R`) and `replace_all`
(`Ctrl+Alt+R` / `Alt+R`) editor keybindings still act on the active search
directly, with or without the bar (see [Keybindings](keybindings.md)).

## Status bar

The status bar uses a uniform `Label: value` layout. The mode toggles come
first with a fixed width so flipping them never shifts the fields to their
right, shared info follows, and the variable-width position sits last:

- **`View: Text`** — switches to the hex viewer (same as `Ctrl+L`). The
  edit/view mode carries over: leaving an editable buffer opens an editable
  hex editor, and vice versa.
- **`Edit: Yes`/`Edit: No`** — toggles read-only, also bound to `Ctrl+E`
  (`[viewer.keybindings] toggle_view`). Turning editing off over unsaved
  changes first asks whether to save them, discard them (the file is read
  again) or keep editing. A file that is not valid UTF-8 — a build log with
  raw compressed bytes in it, a file in another encoding — opens read-only
  with each invalid byte sequence shown as `�`, and stays so: a save would
  destroy those bytes. Edit it in the hex editor (`Ctrl+L`).
- **`Highlight: <lang>`** — opens the language picker (below).
- **`Tab: <n>`** — sets the tab size. A tab character is drawn as blank
  space up to the next multiple of it; with word wrap, tab stops start over
  on each wrapped row.
- **`EOL`** / **`Encoding`** — informational.
- **`Pos: <line>:<col>`** — opens go-to-line; accepts a line (`12`) or a
  line and column (`12:4`).

## Overriding the Detected Language

The language is auto-detected from the file extension. If it's wrong (or absent
for an unknown extension), click the **file-type indicator** in the status bar to
open a dropdown of all available highlighters — built-in languages plus your
configured custom languages, with an **Auto-detect** entry to go back to
extension-based detection. Navigate with the arrows or the mouse (the list
scrolls), `Enter` / click to apply, `Esc` to dismiss.

## Custom Syntax Highlighting

Built-in languages are highlighted with tree-sitter. For a file type that has
no tree-sitter grammar yet — for example a language you are still designing —
you can define a **lightweight keyword highlighter** in `config.toml` without
rebuilding Termide. It colours line/block comments, strings, numbers, and your
keyword/type word lists, reusing the active theme's palette.

```toml
[[highlight.custom_languages]]
name = "Alatyr"
extensions = ["al"]          # file extensions, without the leading dot
line_comment = "##"          # rest of the line after this is a comment
# block_comment = ["/*", "*/"]  # optional; matched within a single line
keywords = ["pub", "struct", "enum", "match", "if", "else", "and", "or", "not"]
types = ["u8", "i64", "usize", "ptr"]
```

Add more `[[highlight.custom_languages]]` blocks for other file types. A
tree-sitter grammar (when one exists) always takes precedence over a custom
entry for the same extension. This is a per-line tokenizer, so it does not
track multi-line constructs (a block comment must open and close on one line);
when the language stabilises, a real tree-sitter grammar gives richer,
scope-aware highlighting.

The Outline panel also recognizes Alatyr `.al` files. It lists bindings and
classifies `fn`, `struct`, `enum`, `union`, `mod`, and `brand` right-hand-side
introducers, including declarations inside inline `mod { ... }` values.

## Hover Documentation

`Ctrl+K` (or `Ctrl`+click on a symbol) asks the language server what it knows
about the symbol under the cursor — its type, signature and doc comment — and
shows the answer in a popup. Long content scrolls; `Esc` or moving the cursor
closes it. Resting the mouse on a symbol opens the same popup after
`hover_delay_ms` under `[lsp]` (default `1000`).

**`Ctrl+C` while the popup is open copies its text** rather than the editor
selection. What lands in the clipboard is the text as the server sent it, not
as the popup wrapped it, so a signature pasted into a search engine or a chat
arrives in one piece.

## Clipboard

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Ctrl+C`          | Copy selected text (or the hover popup, when one is open) |
| `Ctrl+X`          | Cut selected text                          |
| `Ctrl+V`          | Paste from system clipboard                |

Over SSH or on a host with no display server a copy reaches your terminal's
clipboard through OSC 52, which termide cannot read back; `Ctrl+V` inside
termide then pastes the text termide last copied.

## Sending to the Agent

While text is selected, the panel's `[≡]` menu (`Alt+K`) offers **Send to
agent**: the selection goes into the prompt of the agent panel you last used,
or of a new one, under a placeholder naming the file and its lines, and that
panel takes focus. The selection is sent as it is at that moment, with the
lines it spans; a selection ending at the start of a line leaves that line
out. `send_to_agent` under `[editor.keybindings]` has no key by default. From
the agent's side, `@selection` takes the same text; see the
[agent](agent.md) page.

## Folding

`Alt+,` folds the innermost block around the cursor: its first line stays,
with `▸` in the gutter and `⋯ N lines` after the text, and the lines under it
are hidden. Pressed again, it folds the block around that one. `Alt+.` on a
folded line opens it, as does a click on the `▸`. **Fold all** in the panel's
`[≡]` menu (`Alt+K`) folds every block, and **Unfold all** opens them again;
`fold_all` and `unfold_all` under `[editor.keybindings]` have no key by
default. In Vim mode `zc`, `zo` and `za` fold, unfold and toggle the block at
the cursor, `zM` folds everything and `zR` unfolds everything.

The blocks come from the file's language server when it offers folding ranges
and answers within half a second, and from the indentation otherwise: a line
heads the lines below it that are indented deeper, up to the line that closes
the block. A server still busy starting up may answer later: its ranges then
serve the next fold.

The cursor, the arrows and `PageUp`/`PageDown` step over a folded block. When
the cursor lands inside one — a search, a jump, a go-to-line — the fold opens.
An edit inside a folded block opens it; an edit on its first line keeps it.
A selection that spans a fold copies the hidden lines too. Folds are not
saved: a file opens unfolded.

## Mouse Support

- **Single click**: Set cursor to click position
- **Double click**: Select word under cursor
- **Triple click**: Select entire line
- **Hold + move**: Text selection
- **Shift+click** / **Alt+click**: Extend the current selection from its anchor (or the cursor, if no selection yet) to the click position. Alt+click exists because GNOME Terminal / VTE swallows Shift+click for its own native text selection; on terminals like kitty / alacritty / WezTerm both gestures work.
- **Scroll wheel**: Scroll editor content
- **Ctrl+Click**: On a web or server address (`https://`, `smb://`, `sftp://`…), in a comment, a string or anywhere else, follow it inside termide, as a link opens from the [terminal](terminal.md); `Ctrl` held over an address lights it whole. Elsewhere go to definition (LSP); or show color preview if cursor is on a hex color (e.g. `#ff0000`, `#abc`)
- **Ctrl+Alt+Click on an address**: Open it outside — a web address in the browser
- **Click on a line number**: Set or remove a breakpoint on that line, see [Breakpoints and Debugging](#breakpoints-and-debugging)

**Color preview:** When you hold Ctrl and click on a hex color value, a small popup appears showing a color swatch and the hex code. The popup stays visible while the mouse button is held and disappears on release.

**Note:** Mouse selection works correctly in word wrap mode, accounting for wrapped lines.

## Word Wrap

When word wrap is enabled (configurable in settings), long lines are automatically wrapped to fit the panel width. The editor properly handles:

- **Cursor positioning**: Cursor navigation and display work correctly across wrapped lines
- **Mouse selection**: Clicks and drags accurately select text even when lines span multiple visual rows
- **Line numbers**: Displayed for logical lines, not visual rows; the gutter is only as wide as the last line number needs, so a short file gives the width back to the text
- **Editing operations**: All editing commands (cut, copy, paste, undo/redo) work seamlessly with wrapped content

Enable/disable word wrap in your configuration file (`~/.config/termide/config.toml` on Linux, `~/Library/Application Support/termide/config.toml` on macOS, `%APPDATA%\termide\config.toml` on Windows):
```toml
[editor]
word_wrap = true  # or false
```

Lines are wrapped at word boundaries. In a file larger than
`large_file_threshold_mb` (default `5`; **Editor → Large file threshold (MB)**
in the settings) they are cut at the panel width instead, which is cheaper.

## Auto-Indentation

When auto-indentation is enabled (default), pressing `Enter` creates a new line that inherits the indentation of the current line. Additionally, smart indent adds an extra level of indentation after lines ending with `{`, `(`, `[`, or `:`.

**Example:**
```
if condition {|        ← cursor here, press Enter
    |                  ← new line with extra indent
```

**Split-bracket indent:** When pressing `Enter` between a matching pair of brackets (`{|}`, `(|)`, `[|]`), the editor creates three lines — the opening bracket, a new indented line for the cursor, and the closing bracket on its own line:

```
fn main() {|}          ← cursor between braces, press Enter
fn main() {
    |                  ← cursor here, indented
}
```

Enable/disable auto-indentation in your configuration file:
```toml
[editor]
auto_indent = true  # or false (default: true)
```

## Auto-Close Brackets

When auto-close brackets is enabled (default), typing an opening bracket or quote automatically inserts the matching closing character and places the cursor between them.

**Supported pairs:** `()`, `[]`, `{}`, `""`, `''`

**Behavior:**
- Typing `(` inserts `()` with cursor between them
- Typing `)` when the character at cursor is already `)` skips over it instead of inserting a duplicate
- Pressing `Backspace` between an empty pair (e.g., `()`) deletes both characters
- Quotes are not auto-closed after alphanumeric characters (to support apostrophes in words like "it's", "don't")

Enable/disable auto-close brackets in your configuration file:
```toml
[editor]
auto_close_brackets = true  # or false (default: true)
```

## Status Bar Information

When working in the editor, the status bar displays:
- File name and modification indicator (*)
- Current cursor position (line:column)
- Tab size (`Tab: N`) — **clickable**: opens a small input modal that overrides `tab_size` for this editor panel only. The override wins over the global `[editor].tab_size` and survives the per-frame config resync, but doesn't touch `config.toml`. Accepts 1..=16; empty/invalid input is ignored.
- Line ending format (LF / CRLF) and encoding (UTF-8). A file with mixed line endings is saved with the one most of its lines use (LF on a tie), applied to every line
- Search information (number of matches)
- File type (plain text / read-only)

## Git Diff Visualization

When editing files in a git repository with `show_git_diff` enabled, the editor displays real-time diff information compared to HEAD:

### Line Number Colors

Line numbers use background highlighting to show the status compared to HEAD. The text color is automatically selected for optimal contrast:

- **Green background** - Line was added (not in HEAD)
- **Yellow background** - Line was modified (changed from HEAD)
- **Green or yellow digits, no background** - The line's change is staged: the index has it as it stands
- **Red marker (▶)** - Marks a deletion point (lines were deleted after this line)
- **Default color** - Line unchanged from HEAD

The number of the cursor line is bold and, where it has no color of these, in the theme's accent (`accented_fg`), while the editor has the focus.

### Deletion Markers

When lines are deleted, a virtual line is inserted to visualize the deletion:

- Displays a horizontal line (`━`) spanning the editor width
- Shows deletion marker character (`▶`) in the line number area with red color
- Displays centered text: "N lines deleted" (e.g., "3 lines deleted")
- Styled in gray/disabled color to distinguish from actual content
- Does not affect line numbering (shows `▶` instead of a number)

**Example:**
```
  42 | function calculateTotal() {
 ▶   | ━━━━━━━ 5 lines deleted ━━━━━━━
  43 |     return result;
```

### How It Works

- **Automatic updates**: Diff updates when you save the file
- **Real-time comparison**: Compares current buffer content with HEAD version
- **Undo/Redo support**: Markers appear/disappear as you undo/redo deletions
- **Works with editing**: All normal editing operations work seamlessly with diff visualization

### Staging and Reverting Changes

`F7` and `Shift+F7` go to the next and the previous change, round the end
of the file. On a changed line, or on selected lines, the panel's `[≡]`
menu (`Alt+K`) offers what fits the change there:

- **Stage change** puts it in the index as the editor holds it, saved or
  not; the file on disk is left alone. Its line number turns hollow.
- **Unstage change** takes a staged change back out of the index.
- **Revert change** puts the lines back as the index has them. It is an
  edit like any other: `Ctrl+Z` takes it back, so it does not ask. A
  file new to git has nothing in the index, so its lines go.

Selected lines take only the changes on them; a selection ending at the
start of a line leaves that line out. A change that only removed lines
belongs to the line its `▶` marker sits under. The actions are
`stage_change`, `unstage_change` and `revert_change` under
`[editor.keybindings]`, with no key by default; `next_change` and
`prev_change` are the two `F7` keys. A file with a merge conflict is
refused.

### Configuration

Enable or disable git diff visualization in your configuration file (`~/.config/termide/config.toml` on Linux, `~/Library/Application Support/termide/config.toml` on macOS, `%APPDATA%\termide\config.toml` on Windows):

```toml
[editor]
# Show git diff colors on line numbers (default: true)
show_git_diff = true
```

**Notes:**
- Only works when editing files within a git repository
- Requires the file to exist in HEAD (new untracked files show all lines as added)
- Virtual deletion marker lines are visual-only and don't affect the file content

## Git Blame

When editing files in a git repository, the editor displays an inline blame annotation at the end of the cursor line, showing the author, age, commit hash, and summary of the last change.

### Inline Annotation

The annotation appears at the end of the current line in a dimmed color:

```
  some_function();                          nvn, 2 weeks ago • abc1234 Fix bug
```

### Controls

**Note:** Blame is **enabled by default** when opening a file in a git repository. The annotation loads asynchronously in the background and appears once the `git blame` process completes. Toggle via the Settings modal (`Alt+P` → Editor → Show Blame).

### Configuration

```toml
[editor]
show_blame = true
```

---

## LSP (Language Server Protocol)

Termide includes built-in LSP support for intelligent code assistance. When a language server is configured and available, you get:

- **Code Completion** - Context-aware suggestions as you type
- **Diagnostics** - Real-time error and warning indicators
- **Loading Status** - Spinner in panel title shows server status (starting/indexing)

### Triggering Completion

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Ctrl+J` / `Ctrl+Space` | Manually trigger completion popup    |
| `Enter` / `Tab`   | Accept selected completion                 |
| `Escape`          | Close completion popup                     |
| `↑` / `↓`         | Navigate through suggestions               |
| Type characters   | Filter suggestions, fuzzily (`fo` finds `function_one`) |

**Auto-completion:** When enabled (default), completion popup appears automatically:
- After typing identifier characters (letters, numbers, `_`)
- Immediately after trigger characters (`.`, `:`, `(`, `<`)

### Completion Popup

The completion popup displays:
- **Icon** - Indicates item type (function ƒ, variable v, class C, etc.)
- **Label** - The completion text
- **Scroll indicators** - ▲/▼ when list is scrollable

### Configuration

Configure LSP in your configuration file (`~/.config/termide/config.toml` on Linux, `~/Library/Application Support/termide/config.toml` on macOS, `%APPDATA%\termide\config.toml` on Windows):

```toml
[lsp]
enabled = true              # Enable/disable LSP (default: true)
auto_completion = true      # Auto-trigger completion on typing (default: true)
completion_delay_ms = 150   # Delay before auto-completion (default: 150)
hover_delay_ms = 1000       # Mouse rest before hover documentation (default: 1000)

[lsp.servers.rust]
command = "rust-analyzer"
args = []
root_markers = ["Cargo.toml"]

[lsp.servers.python]
command = "pylsp"
args = []
root_markers = ["pyproject.toml", "setup.py", "requirements.txt"]

[lsp.servers.typescript]
command = "typescript-language-server"
args = ["--stdio"]
root_markers = ["tsconfig.json", "package.json"]
```

Entries under `[lsp.servers]` override or add to the built-in servers listed in
[Supported Languages](#supported-languages); the built-ins you do not mention stay
in use. An entry for a built-in language changes only the fields it sets, so
`command = "/opt/rust-analyzer"` alone keeps the built-in `root_markers`. An entry
for any other language adds a server for it. The key is the language id Termide
detects for the file, such as `typescriptreact` for `.tsx`. `<language> = false`
under `[lsp.servers]` removes a server, a built-in one included; it is what
deleting a server in **Settings → LSP** writes.

A server starts in the nearest directory above the file that holds one of its
`root_markers`, and one server runs per language and root. For Rust and Go that
directory is widened to the workspace the toolchain puts the package in: the
cargo workspace a crate is a member of (`cargo locate-project --workspace`), or
the `go.work` that lists the module in a `use` directive. All members of a
workspace then share one server. A standalone crate or module, one under a
workspace without belonging to it, or a missing `cargo`/`go` keeps the nearest
marker. The answer is remembered until Termide restarts.

Library code opens in the server of the project it came from, not in one of its
own: for Rust the toolchain's sources (`rustlib/src`) and the crates cargo
fetched (`~/.cargo/registry`, `~/.cargo/git`), for Go `GOROOT` and the module
cache (`pkg/mod`). That is where the debugger stops in the standard library and
where go-to-definition leads into a dependency; the project's server has those
files loaded already. Only when no server runs for the language does such a
file get one of its own.

rust-analyzer is started with `cargo.targetDir = true`: its `cargo check` and
its build of build scripts and proc macros go to `target/rust-analyzer`, so a
`cargo build` for the debugger or in a terminal never waits for the build
directory's lock while it checks. The price is building those artifacts twice;
the first start after an update builds them once.

rust-analyzer runs the code of the workspace it analyses: it builds its build
scripts and proc macros, and the cargo and rustup it calls follow the
workspace's `.cargo/config.toml`, `rust-toolchain.toml` and
`rust-analyzer.toml`, which can name programs of their own. No setting turns
all of that off, so it starts only in a workspace you trust. Opening a Rust
file of a workspace not trusted yet asks "Start the language server?", naming
the workspace, with No as the default; Yes keeps the trust with the project,
in termide's data directory, beside its approved commands, and the server
starts for the open editors. Declined, it is not asked again until termide
restarts or you pick "Restart language server" in an editor of that
workspace. An agent's edit of such a file asks the same way.


### Go to Definition

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `F12`             | Go to the definition of the symbol under cursor |

`Ctrl`+click on a symbol does the same.

### Find References

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Shift+F12`, `F24` | Find all references to symbol under cursor |

Opens a dedicated References panel listing all locations where the symbol is used. Click any reference to navigate to it.

### Rename Symbol

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `F4`              | Rename symbol under cursor                 |

Opens an input dialog to enter the new name. All occurrences across the project are updated via LSP WorkspaceEdit: a file open in an editor is changed in its buffer, left unsaved for you to review and save (its unsaved edits are kept), and a file not open is written on disk.

### Code Actions

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Alt+Enter`       | Show code actions / quick-fixes at cursor  |

Requests quick-fixes for the current line (for example "Import class" to add a `use` statement in PHP) and shows them in a popup. Use `↑`/`↓` to select, `Enter` to apply, `Esc` to dismiss. The chosen action's edit is applied across files as a rename is: in the buffer of a file open in an editor, left unsaved, and on disk for a file not open. (`Ctrl+.` is bound to toggle-comment, so the default is `Alt+Enter`.)

### Server Status Indicator

When opening a file with LSP support, the panel title shows a loading spinner:
- `⠋ main.rs (starting)` — Server is starting
- `⠋ main.rs (indexing)` — Server is indexing the project
- `main.rs` — Server is ready
- `⠋ main.rs (restarting)` — The server exited or sent a message it could not frame, and a new one is being started; every open file of that server is sent to it again, and the old server's diagnostics are cleared
- `main.rs (crashed)` — The server crashed again after 3 restarts within 3 minutes and is not restarted on its own any more; its requests fail

A crashed server is restarted on its own after a short pause (half a second, then 1 and 2 seconds), at most 3 times within 3 minutes. **Restart language server** in the command palette or the editor's `[≡]` menu restarts the server of the current file at once, whatever its state, and gives it 3 automatic restarts again. It also starts a server that could not be started when the file was opened, for instance one installed since: the open files of that server are sent to it once it runs. A server that could not be started is not retried on its own.

### Supported Languages

LSP works with any language server that implements the LSP protocol. Common examples:
- **Rust** - rust-analyzer
- **Python** - pylsp, pyright
- **TypeScript/JavaScript** - typescript-language-server
- **Go** - gopls
- **C/C++** - clangd (not built in: add it under `[lsp.servers]`)

Built-in server definitions, used automatically when the binary is on `PATH`:

| Language | Server | Files |
|---|---|---|
| Rust | `rust-analyzer` | `.rs` |
| Python | `pylsp` | `.py` |
| TypeScript/JavaScript | `typescript-language-server --stdio` | `.ts`, `.tsx`, `.js`, … |
| Go | `gopls` | `.go` |
| PHP | `phpantom_lsp` | `.php` |
| Terraform | `terraform-ls serve` | `.tf`, `.tfvars` |
| Docker | `docker-language-server start --stdio` | `Dockerfile` and `compose.yaml` by name |

Docker files have no distinctive extension, so they are recognized by file name, case-insensitively: `Dockerfile`, `Dockerfile.*`, `*.Dockerfile`, and `compose.yaml`/`docker-compose.yaml` with any infix, such as `compose.override.yaml` or `docker-compose.prod.yml`.

Termide tells `docker-language-server` to send no telemetry when it starts; the server collects it by default otherwise.

**Note:** You need to install the language server separately. Termide only provides the LSP client integration.

## Breakpoints and Debugging

| Shortcut   | Action                                                        |
|------------|---------------------------------------------------------------|
| `Ctrl+F8`  | Set or remove a breakpoint on the cursor line (`toggle_breakpoint`) |
| `F5`       | Start debugging (`start_debug`); continue while a session is stopped; while it builds, starts or runs, a status message says so |
| `F7` / `Shift+F7` | Next / previous git change (`next_change`, `prev_change`); see [Staging and Reverting Changes](#staging-and-reverting-changes) |

A breakpoint is drawn as a red `●` in the cell right of the line number, where a diagnostic's `▶` would be; it takes that cell over a diagnostic, whose message still shows on its own line below. A click on a line number sets or removes one too. Both work in view mode and in every Vim mode, as neither changes the text. While a debug adapter runs, a breakpoint it could not set — in code not loaded yet, or on a line with no code — is drawn as a dimmed `○` instead, until the adapter reports it set; the agent's `debug` tool lists such breakpoints, and those the adapter moved to another line.

A breakpoint stays with its text as you edit: lines added or removed above move it, a deleted line takes its breakpoint with it, and lines joined into one keep it on the joined line. Edits you throw away — reloading the file over them, or closing the editor without saving — take the breakpoints back to their lines as of the last load or save. Breakpoints are kept per file in `breakpoints.toml` in the data directory (`~/.local/share/termide/` on Linux, `~/Library/Application Support/termide/` on macOS), so they come back when the file is opened again, in any project and after a restart. **Remove all breakpoints** in the command palette or the editor's `[≡]` menu clears them everywhere.

`F5` starts debugging with the project's breakpoints set and runs the program to the first one: through a debug adapter (lldb-dap, gdb, debugpy, Delve) in the debug panel, or a command-line debugger (lldb, gdb, Delve, pdb) in a terminal panel. What it debugs comes from a command with a `debugger` in `commands.toml`, or, for a Python, Go or Rust file, from the file alone; with nothing to launch, a form to set the launch up opens; see [Debugging](actions.md#debugging). When a debug adapter stops the program, the line it stopped at gets `→` on a highlighted cell in the gutter and the cursor; stepping moves it. The editor's `[≡]` menu has **Start debugging** and **Set up debugging…** too.

## Vim Mode

Termide includes an optional Vim-style editing mode with full Cyrillic keyboard support.

### Enabling Vim Mode

Enable Vim mode in your configuration file (`~/.config/termide/config.toml` on Linux, `~/Library/Application Support/termide/config.toml` on macOS, `%APPDATA%\termide\config.toml` on Windows):

```toml
[general]
vim_mode = true
```

### Available Modes

| Mode | Description | Indicator |
|------|-------------|-----------|
| Normal | Navigation and commands | (none) |
| Insert | Text input | `-- INSERT --` |
| Visual | Character selection | `-- VISUAL --` |
| Visual Line | Line selection | `-- VISUAL LINE --` |

### Mode Switching

| Key | Action |
|-----|--------|
| `Escape` | Return to Normal mode |
| `i` | Insert before cursor |
| `I` | Insert at line beginning |
| `a` | Append after cursor |
| `A` | Append at line end |
| `o` | Open line below |
| `O` | Open line above |
| `v` | Enter Visual mode |
| `V` | Enter Visual Line mode |

A command typed in part — `g`, `z`, `Ctrl+W`, or an operator such as `d`
with or without a count — shows the keys that may complete it in a box at
the bottom right of the editor. The next key takes the box away; `Escape`
drops the half-typed command and leaves the panel open.

### Motion Keys (Normal/Visual)

| Key | Action |
|-----|--------|
| `h` / `←` | Move left |
| `j` / `↓` | Move down |
| `k` / `↑` | Move up |
| `l` / `→` | Move right |
| `w` | Next word start |
| `b` | Previous word start |
| `e` | Next word end |
| `0` | Line start |
| `$` | Line end |
| `^` | First non-blank character |
| `gg` | Go to first line |
| `G` | Go to last line |
| `{number}G` | Go to line number |

### Operators (Normal Mode)

| Key | Action |
|-----|--------|
| `d` | Delete (+ motion) |
| `dd` | Delete line |
| `D` | Delete to end of line |
| `c` | Change (+ motion) |
| `cc` | Change line |
| `C` | Change to end of line |
| `y` | Yank/copy (+ motion) |
| `yy` | Yank line |
| `p` | Paste after cursor |
| `P` | Paste before cursor |
| `x` | Delete character |
| `r` | Replace character |
| `u` | Undo |
| `Ctrl+R` | Redo |

An operator takes any of the motions above. With `j`, `k`, `G` and `gg` it
works on whole lines, from the cursor's to the one the motion reaches, up or
down: `dk` deletes this line and the one above, `dG` everything to the end of
the file, `y3gg` yanks down or up to line 3.

### Cyrillic Keyboard Support

Vim mode works seamlessly with Cyrillic keyboard layouts. When typing in Russian or other Cyrillic layouts, all Vim commands are automatically translated:

- `о` (Russian) → `j` (move down)
- `л` (Russian) → `k` (move up)
- `н` (Russian) → `y` (yank)
- `в` (Russian) → `d` (delete)

This allows you to use Vim commands without switching keyboard layouts.

### Visual Mode Operations

In Visual or Visual Line mode:
- Use motion keys to extend selection
- `d` or `x` - Delete selection
- `y` - Yank selection
- `c` - Change selection (delete and enter Insert mode)
- `>` - Indent selection
- `<` - Unindent selection

### Search in Vim Mode

| Key | Action |
|-----|--------|
| `/` | Search forward |
| `?` | Search backward |
| `n` | Next match |
| `N` | Previous match |

**Note:** Standard editor shortcuts (`Ctrl+S`, `Ctrl+Z`, etc.) continue to work in all Vim modes.
