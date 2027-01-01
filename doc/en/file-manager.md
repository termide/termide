# File Manager

The file manager panel provides an intuitive interface for navigating the file system and performing operations on files and directories.

Remote filesystems (SFTP / FTP / FTPS / SMB / NFS) appear in the same panel as
local paths — see [Remote Filesystems](vfs.md) for URL syntax and
authentication setup. ZIP and tar archives and ISO images open like
read-only directories — see [Archives](vfs.md#archives).

## Navigation

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `↑` / `↓`         | Move cursor up/down                        |
| `Enter`           | Enter directory or archive, preview media, or open file |
| `Backspace`       | Go to parent directory                     |
| `~`               | Go to home directory                       |
| `PageUp` / `PageDown` | Scroll list by one page                |
| `Home` / `End`    | Go to beginning/end of list                |
| `.`               | Toggle hidden files visibility             |
| `→` (`l` in vim mode) | Expand directory (tree view)            |
| `←` (`h` in vim mode) | Collapse directory (tree view)          |
| `Ctrl+\` / `Alt+F1` | Open directory switcher                    |
| `Ctrl+G`          | Go to path/URL, with [suggestions](ui.md#open-prompt); a file is selected in its directory |
| `Alt+B`           | Add bookmark                               |
| `Tab`             | Go to next panel                           |
| `Shift+Tab`       | Go to previous panel                       |

Besides the directories of open panels and bookmarks, the directory switcher
lists every drive on Windows and, on Linux and macOS, the mount points worth
visiting: the root, mounted disks and partitions, removable media and network
shares (system mounts such as `/proc`, `/boot` or `/System/Volumes/*` are
left out). At the root of a Windows drive or network share there is no parent
to go to, so `..` and `Backspace` open the switcher there instead.

## File Selection

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Insert`          | Toggle selection of current file           |
| `Shift + ↑ / ↓`, `Shift + PgUp / PgDn` | Select files as the cursor moves |
| `Ctrl + ↑ / ↓`, `Ctrl + PgUp / PgDn`   | Toggle the selection of files as the cursor moves, so going back over selected files unselects them |
| `Ctrl+A`          | Select all files and directories in panel  |
| `+` / `-`         | Select / unselect by mask                  |
| `*`               | Invert selection                           |
| `Escape`          | Clear all selections                       |

`+` and `-` ask for a mask, `*` by default: one or more glob patterns
separated by spaces, commas or semicolons, matched against names without
regard to case (`*.rs *.md`). A pattern matches files; end it with `/` to
match directories instead (`*/` for all of them, `target/` for one).

A Mac keyboard has no `Insert`: toggle files with `Ctrl + ↑ / ↓`, or bind
`toggle_selection` to another key (see [keybindings.md](keybindings.md)).
macOS takes `Ctrl + ↑ / ↓` for Mission Control and App Exposé by default, so
they reach termide only once those are turned off or moved in **System
Settings → Keyboard → Keyboard Shortcuts → Mission Control**.

In tree view, selecting a directory with `Insert` cascades the selection to all files within it. Collapsing a selected directory keeps the selection on its children.

## File Operations

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `F` / `Ctrl+N` / `Shift+F4` | Create new file                            |
| `D` / `F7`        | Create new directory                       |
| `Delete` / `F8`   | Move selected files/directories to the trash |
| `Shift+Delete` / `Shift+F8` | Delete selected files/directories permanently |
| `C` / `F5`        | Copy selected files/directories            |
| `M` / `F6`        | Move/rename files/directories              |
| `P` / `Alt+F5`    | Pack selected files/directories into an [archive](vfs.md#packing) |
| `Alt+F9`          | [Unpack](vfs.md#unpacking) the selected archives or the one under the cursor |
| `E` / `F4`        | Open file in editor                        |
| `R` / `F2`        | Rename file/directory                      |
| `V` / `F3`        | View file (preview without executing)      |
| `Ctrl+R`          | Refresh current directory contents         |
| `Space` / `F12`  | Show file/directory information            |

Copy and move work between panels the way they do in two-pane file managers:
open a second file manager beside the first, select files in one and press
`C` / `F5` or `M` / `F6`. The destination is pre-filled with the directory of
the nearest other file manager (another panel's directory when there is none);
the source directory is offered only when no panel sits anywhere else. The
path stays editable, and `Tab` opens a [directory tree](#destination-path)
under it that starts with the other panels' directories.

`Delete` moves the selection to the system trash — the Trash on macOS, the
freedesktop.org trash on Linux, the Recycle Bin on Windows — after a prompt
that starts on **Yes**; take items back with the system's own tools.
`Shift+Delete` deletes them for good, and its prompt starts on **No**. Remote
locations (SFTP, FTP, SMB, NFS) have no trash: there `Delete` deletes for good too,
and the prompt says so. A file system the system cannot trash on, such as
some network mounts, reports an error; `Shift+Delete` deletes there. The keys
are `delete` and `delete_permanently` under `[file_manager.keybindings]`.

Copying or pasting an item into the directory it already lives in makes a
copy next to it named `name (1).ext` (the next free number) instead of
asking to overwrite the original; moving an item onto itself does nothing.
Changing only the letter case of a name (`readme.md` to `README.md`) renames
the item, also on the disks of macOS and Windows that take both for one name.
A directory cannot be copied or moved into itself or any of its
subdirectories — the operation is refused before anything is written.
The same holds between two places on one server; there the paths are compared
by name, so a link on the server leading back to the item is not noticed.

A local copy is written next to its destination under a hidden temporary
name and replaces the destination only once it is complete. Overwriting
a file therefore never loses it: a cancelled or failed copy leaves the
original as it was. A symbolic link at the destination is replaced by
the copy, never written through. Copies and moves between filesystems
keep the permission bits and the modification and access times of files,
directories and links.

A symbolic link is copied as the link itself, a dangling one too, and
anything already at the destination — a dangling link included — is asked
about before it is replaced. Pipes, sockets and devices are not copied: the
copy stops with an error naming the entry. Sent to a server, a selected
pipe, socket or device is refused the same way, and those inside a folder
are left out, as links are. A file whose name is not valid
UTF-8 is not sent to a server, since the name could not be kept there; it
is reported instead, and inside a folder it is left out as links are. A
move to a server leaves what it did not send in place and says how many
entries stayed. Fetched from an SMB or NFS server, a folder's links and
special files are not downloaded either: the rest comes down, the
operation reports them, and a move leaves the folder on the server. Creating a file under a name that is taken fails with
"already exists" and leaves the existing entry alone.

When a copy of several items is cancelled, **Delete copied** removes only
what this copy created — under the name it was written as, a rename
included — never an entry that was already there (an overwritten file or a
directory it was merged into). A cancelled move offers nothing to delete:
the items it moved no longer have their originals.

### Destination path

Copy, move, [pack](vfs.md#packing), [unpack](vfs.md#unpacking) and Save As
ask for a path in a field that opens a directory tree under it: press `Tab`
or click the `▼` at its right end. While the field still holds the suggested
path, the tree lists the panels' directories, then the directories this
project's prompts were recently confirmed with (kept until termide quits,
never written to disk), then the drives or mount points: the root, disks,
removable media and network shares. A recent directory is marked *recent*
at the right end of its row and a mount point *drive*. Once the path is
edited, the tree lists the directory the path names up to its last `/`,
narrowed fuzzily by what follows; a name starting with `.` brings in hidden
directories. The tree takes up to 12 rows, fewer on a short screen.

| Key                                  | In the tree                                             |
|--------------------------------------|---------------------------------------------------------|
| `↓` (in the field)                   | Move into the tree                                      |
| `↑` `↓` `PgUp` `PgDn` `Home` `End`   | Move; the directory under the cursor goes into the field |
| `→` / `←`                            | Expand / collapse, or step to the parent row            |
| `.`                                  | Show or hide hidden directories                         |
| `F7`                                 | Create a directory beside the one under the cursor      |
| `F2`                                 | Rename the directory under the cursor                   |
| `F8` / `Delete`                      | Delete the directory under the cursor if it is empty    |
| `Enter`                              | Close the tree, keeping the path                        |
| `Esc`                                | Close the tree, restoring the path it opened with       |
| any other key                        | Typed into the field                                    |

When the path names a file — copying a single item, packing, Save As —
picking a directory keeps the file name. The directory keys are the file
manager's own (`toggle_hidden`, `create_dir`, `rename`, `delete`); bindings
that are plain letters, such as `D` and `R`, are typed into the field
instead. The directories at the top of the tree are not renamed or deleted;
those that do not exist yet, or are remote, carry no `▶` and do not expand.

## Search

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Ctrl+F` / `Alt+F7` | Search files by name (glob patterns)       |
| `Ctrl+Shift+F`    | Search in file contents                    |
| `Ctrl+Shift+H`    | Search & replace in file contents          |

These searches use an **inline bar docked at the bottom of the panel** (not a
floating modal), with a titled top border (`─ Find ─`) dividing it from the
results above. The bar and the
results are two **zones**: `Tab` switches between them (like the git-status
panel). In the bar zone, arrow keys move between the fields and toggles. In the
results zone the cursor lands on the **entry rows** (files/folders, or file
groups), like the diff panel: `↑` / `↓` move between them, `PageUp` / `PageDown`
page, `←` / `→` collapse / expand the entry at the cursor, and `Enter` opens it
(a folder/file header toggles or opens). A mouse click selects a row, a
double-click opens it (or toggles a group), and the wheel scrolls. `Esc` exits
the search (it does not close the panel).

### File Search (Ctrl+F)

An inline bar with a single `Find:` field that filters files by glob in real
time; results (relative paths with git-status colors) appear below the
separator as a tree. `Tab` into the results; `↑` / `↓` move across files **and
folders**, `←` / `→` collapse / expand a folder, `Enter` opens the file
(placing the cursor on it in the tree).

Matching is a **case-insensitive substring** by default; the `[Aa] Case` and
`[.*] Regex` toggles change it: `[Aa]` makes matching case-sensitive, and
`[.*]` treats the query as a regular expression over the file name (click a
toggle, or focus it and press `Enter` / `Space`).

`Ctrl+R` re-runs the search against the current directory contents.

### Content Search (Ctrl+Shift+F)

An inline bar with `Find:` (glob mask, defaults to `*`) and `Text:` (the content
query) fields:
- Matching is **literal by default**; toggle `[.*] Regex` for regular
  expressions and `[Aa] Case` for case sensitivity (click, or focus the toggle
  and press `Enter` / `Space`).
- Searches only in text files (binary files are skipped); large files are
  skipped (configurable limit in settings).
- Results are **grouped by file** below the separator, like the diff panel: the
  cursor moves between **file headers** (`[▼]`/`[▶]` collapse marker + path +
  match count), with up to 5 match lines shown under each (line number + matched
  line, hit highlighted) and a `+ N more` row when a file has more. `←` / `→`
  collapse / expand a file, `Enter` opens it at its first match.

### Content Replace (Ctrl+Shift+H)

`Ctrl+Shift+H` opens the same content bar with an extra `Repl:` field. Once a
replacement is typed, every shown match renders as a `-old/+new` preview.

Each file header gets a **selection checkbox** (`[ ]` right of the collapse
triangle), and replacement applies **only to checked files** — nothing is
checked by default. Toggle the file at the cursor with `Space` or a click; the **`[ ] Select all`**
checkbox button (or `a`) selects/clears every file at once. The bar's
right-hand status shows the live `selected / total files · matches` count.

Press `Enter` in the `Repl:` field (or activate the **Replace** button) to
replace every match in the **selected** files — after a confirmation showing how
many occurrences in how many files (nothing selected shows a hint instead). With
`[.*] Regex` on, the replacement supports `$1` / `${name}` capture groups;
otherwise it is inserted verbatim. Replacements are written to disk in the
background — the status bar shows `✻ Replacing…` meanwhile — and a window
reports how many files changed and which failed. A second replace started
before the first ends is refused with a note.

## Clipboard

| Shortcut           | Action                                     |
|-------------------|--------------------------------------------|
| `Ctrl+C`          | Copy selected items as files             |
| `Ctrl+X`          | Cut selected items                       |
| `Ctrl+V`          | Paste — move if the clipboard holds a cut |
| `Cmd+V` (macOS)   | Paste files copied from termide        |

On macOS the terminal emulator answers `Cmd+V` itself and types the
clipboard's *text* into the pane, so termide never sees that key as a paste.
The file manager takes such typed text as a file paste when it names files
that exist — termide's own copy carries the paths alongside the files, so
`Cmd+V` pastes them. What a copy from another app does depends on whether
that app also puts text on the clipboard; `Ctrl+V` always reads the file
list directly and is the reliable key. Prose pastes fall through untouched.

### What lands on the clipboard

`Ctrl+C` publishes a **native file list** (`NSPasteboardTypeFileURL` on
macOS, `CF_HDROP` on Windows, `text/uri-list` on Linux), so pasting into
Finder, Explorer or a mail composer inserts the files themselves rather
than a path string.

Three consequences are worth knowing:

- **`Ctrl+X` publishes the same list as `Ctrl+C`.** No system clipboard
  format carries a "cut" flag for files, so termide cannot tell Finder or
  Explorer that the items are meant to move. They paste a *copy* and leave
  the original — the safe way to be wrong, since a stray copy is one `rm`
  away from fixed and a deleted original is not. The move itself happens
  inside termide, where the panel remembers what it cut.
- **Remote and in-archive items stay text.** A `file://` URL cannot name an
  SFTP or archive entry, so those panels keep copying path strings. Pasted
  in a file manager of the same termide, they are taken from the server they
  were copied on while a panel is connected to it. Pasting in a remote panel
  puts the files on its server; an archive refuses a paste.
- **Symlinks stay text.** The file flavor asks the OS for the real path, so
  publishing a link would deliver its *target*, under the target's name. A
  selection holding a symlink therefore copies paths as text, and the link
  itself is preserved. Use the "Create symlink" option in the copy dialog
  (`C` / `F5`) to make a link at the destination.

The copy carries a plain-text flavor alongside the files wherever the
platform allows it, so a browser address bar, another terminal or the
terminal emulator's own `Cmd+V` receives the paths rather than nothing. On
Linux, where the file flavor owns the clipboard outright, text consumers get
nothing from a file copy; inside termide every text surface reads the file
list back as newline-joined paths, so pasting into the editor, terminal,
agent prompt or an input dialog still yields a usable path.

The paste confirmation lists the names it is about to write — up to three,
then a folded `… N` — over the destination, so it says which files land and
not only how many.

Over SSH or on a headless host there is no display server, so the file
flavor is unavailable and copying falls back to path text. That text goes to
your terminal's clipboard through OSC 52, which termide cannot read back, so
termide also keeps it: `Ctrl+V` inside termide pastes what it last copied.

### Cut and paste

A cut moves: `Ctrl+V` after `Ctrl+X` puts the files at the destination and
removes them from where they were. The confirmation says so — "Move N files
to", not "Copy" — because Yes is what deletes the sources.

The cut is remembered only while the clipboard still holds it. Copying
anything afterwards, in termide or in another application, turns the next
paste back into a copy; on macOS the pasteboard's change counter settles it,
elsewhere the paths themselves are compared. Cancelling the confirmation
keeps the cut alive, so you can change your mind about the destination and
paste again.

`Ctrl+X` refuses in a remote panel and inside an archive, and says why:
nothing there can be moved, so handing back a cut that pastes as a copy would
be the one thing a cut must never do — delete silently, or pretend.

### Target directory rule

Create-new-file, create-new-directory and paste-from-clipboard all
land **at the cursor's tree level**, not always in the panel's root:

- Cursor on a top-level entry → the action targets the panel's
  current directory.
- Cursor inside an expanded subdirectory → the action targets that
  subdirectory.
- Cursor on an expanded directory itself → the action targets that
  directory, where its visible children are.

This matches the visual position of the cursor — what you see is where
the file is created or pasted.

## Git Integration

The file manager displays file status in Git repositories:

- **File status colors** — new, modified, deleted, and untracked files are color-coded
- **Nested git status** — directories show aggregated status of their children (e.g., a directory containing modified files is highlighted)
- **Tree view integration** — git status propagates through the directory tree, making it easy to locate changes in deep hierarchies

## Media Preview

The file manager can preview images and videos using console image viewers.

**File opening logic:**

| File type | Action |
|-----------|--------|
| Raster images (PNG, JPG, JPEG, GIF, WebP, BMP, ICO, TIFF) | ImagePanel (native graphics) or xdg-open fallback |
| Vector images (SVG) | xdg-open (system viewer) |
| Videos (MP4, MKV, AVI, MOV, WebM, FLV, WMV, M4V) | xdg-open (system player) |
| SQLite databases (`.db`, `.sqlite`, …) | [Database viewer](database.md) |
| Binary files | Hex viewer |
| Text files | Editor panel |
| Text that is not valid UTF-8 | Editor panel, read-only, invalid bytes shown as `�`; `F4` opens a local one in the hex editor |
| Executable files | Run in terminal |

**Shortcuts:**
- `Enter` → smart open (see table above)
- `F3` → view: Markdown, Mermaid, CSV / TSV and HTML files open rendered, a SQLite database in its viewer, binary files in the hex viewer, other text read-only
- `O` / `Alt+Enter` → force open with xdg-open (system default application)
- `F4` → edit: text in the editor, binary files and text that is not UTF-8 in the hex editor

**Native Graphics:**
termide automatically detects if the parent terminal supports graphics protocols (Kitty, Sixel, iTerm2). When supported, raster images are rendered directly in the ImagePanel without external tools.

The image opens fitted to the panel: as large as the width or height allows, aspect ratio preserved, centred. `+` / `-` (or the mouse wheel over the panel) zoom in and out around the centre of the visible part, the arrow keys pan a zoomed image, and `0` returns to the fitted view. The status bar shows the image size and the current zoom as a percentage of the source pixels, with clickable `[−]`, `[+]` and `Fit` buttons.

**Supported terminals:**
- Kitty, WezTerm, iTerm2, Ghostty, foot - full graphics support
- Other terminals - fallback to xdg-open

## Mouse Support

- **Single click**: Select a file or directory
- **Double click**: Enter directory or open file
- **Ctrl+click** or **Alt+click**: Toggle the selection of a row (on macOS,
  where terminals turn `Ctrl+click` into a right click, use `Alt+click`)
- **Shift+click**: Select the rows from the cursor to the clicked one
- **Scroll wheel**: Scroll through file list

## Display

### Font Modifiers

- **Italic** — symlinks (files and directories)
- **Bold** — executable files

### Sorting Order

Files are displayed in groups, each sorted alphabetically:
1. Directories
2. Executable files
3. Regular files

### Symlinks

- Copy modal includes a "Create symlink" checkbox — creates a symbolic link instead of copying
- When "Create symlink" is enabled, a "Use relative target" checkbox appears and makes the new link point to a relative path instead of an absolute one
- Navigating into a symlink directory follows the link to the target
- Pressing `Space` on a symlink opens the properties modal with a **Target** row that shows the raw link contents (as stored in the link, not resolved through `canonicalize`) with `~` shortening for the home directory
- The status bar shows `→ target` after the file name for the currently selected symlink; this also works for symlinks nested inside expanded subdirectories of the tree view

### Notes

- `..` (parent directory) cannot be selected — it is only for navigation
- Input modals support `~/` expansion to home directory
- The status bar shows a **Size:** field (to the right of **Owner:**) for the entry under the cursor: a plain byte size for files, and `<size> (N items)` for directories — the recursive size plus the immediate (non-recursive) child count. The count appears immediately while the recursive size fills in. The properties modal (`Space`) shows the same on its **Size** line (e.g. `1.2 MB (42 items)`).

## Configuration

The file manager reads its settings from `[file_manager]` in
`config.toml`. The most user-visible options:

| Key                                | Default | Description                                                                                                  |
|------------------------------------|---------|--------------------------------------------------------------------------------------------------------------|
| `extended_view_width`              | `50`    | Minimum panel width (columns) before the extended view shows the size / modified-time columns.               |
| `content_search_max_file_size_mb`  | `1`     | Maximum file size considered by `Ctrl+Shift+F` content search. Larger files are skipped.                     |
| `dir_size_in_wide_view`            | `true`  | Compute and show directory sizes in the Size column of the extended view. Local filesystems only.            |
| `dir_size_budget_ms`               | `100`   | Per-directory time budget (ms) for that walk. Trees that don't finish render a `-` marker. `0` disables it.  |

The walks share a process-wide cache, so two panels viewing the same
directory don't double-walk. Pressing `Space` on a directory also
publishes its exact (unbounded) size into that cache, so the
wide-view column picks the result up on the next redraw.
