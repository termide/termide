# Application Window Overview

**The application occupies all available space and has vertical division into elements:**
- Menu bar
- Panels area
- Status bar

The application also uses popup windows:
- Help
- Settings
- Application close confirmation

## Modal Windows

The application uses interactive modal windows for various operations:
- **Inline find / replace bars** (`Ctrl+F` / `Ctrl+H`) - Docked search and replace inside the editor, file manager, and terminal, with live preview, a match counter, `[Aa]` / `[.*]` toggles, and navigation buttons
- **Input Modals** - Various prompts for file operations (create, rename, etc.)
- **Confirmation Dialogs** - Delete confirmations, unsaved changes, etc.

**Modal Features:**
- Keyboard navigation with Tab/Shift+Tab (between modal fields / buttons)
- Mouse support for all buttons
- `Escape` closes a modal, and so does a click outside it. Two kinds stay open on such a click: a form you are filling in (a commit message, a bookmark, a command, "save as", a rename pattern, a filter), and a question an operation is waiting on (a file conflict, a push under way)
- The key that opened the command palette, the project switcher, the settings or the help closes it again
- A confirmation asks in its text and starts on **No** when "Yes" would lose something for good (a permanent delete, a git revert, dropping a stash, replacing a file or text across files, closing a panel or quitting with work running) or run a command the project brings; otherwise it starts on **Yes**
- Live preview for search/replace operations
- State preservation (last entered text saved)

### Help Window

`F1` or `Alt+H` (menu **Options → Help**) opens every key termide binds, as set in the config, in a window over the panels. It opens on the section of the panel in focus — the git status panel's keys from the git status panel — with the general keys above it.

- Typing filters the list: an entry stays when its keys or description hold the text, a whole section when its title does; `Backspace` and `Ctrl+U` take the text back.
- `Tab` / `Shift+Tab` go to the next or previous section; the arrows, `PgUp` / `PgDn`, `Home` / `End` and the mouse wheel scroll.
- `F1`, `Alt+H`, `Esc` or a click outside close it.

### Settings Modal

Opened with `Alt+P` or menu **Options → Settings**. The previous horizontal-tab layout has been replaced by a **sidebar layout**:

**Three zones:**
- **Left sidebar** (18 columns wide) — section list, navigated with Up/Down
- **Content area** — fields of the selected section, organised under `── Group ──` subheaders and separated by blank spacers
- **Bottom buttons** — `Stored: Global / Project`, `Reset`, `Close`

**Saving.** Every change applies and saves at once: a switch or a dropdown when it is set, a text or number field on `Enter`. There is no Apply button and nothing to cancel. A number field left empty or holding something else than a number keeps its value. A few agent settings reach only the agent panels opened after the change (see [Configuring a model](agent.md#configuring-a-model)).

**Where settings are stored.** The first button switches storage:
- **Global** — `~/.config/termide/config.toml` on Linux, `~/Library/Application Support/termide/config.toml` on macOS, `%APPDATA%\termide\config.toml` on Windows, shared by every project.
- **Project** — `<project>/.termide/config.toml`, holding only what differs from the global settings. Switching to it creates the file; the settings themselves do not change. A connection, debugger or LSP server the global settings (or, for LSP, the built-ins) define and the project deletes is written as `<name> = false` under its table, which removes it for that project.
- Switching back to global deletes the project file and asks what to do with its settings: **Discard** them (the global ones apply) or **Move to Global** (they become the global settings for every project).

A save edits the file in place: only the settings that changed are rewritten, while comments, order and keys termide does not know stay as they are. A setting put back to its default loses its line, not the comments above it.

**Reset** asks first and acts where the settings are stored: a project goes back to the global settings, the global settings to the defaults.

Theme, language and shell chosen from the menus are stored globally; a
project's own theme or language gives way to the choice. To keep one per
project, set it here with `Stored: Project`.

**What only the global settings set.** A project's file comes with the
repository, so it may not name a program termide starts, a file it writes or
where a key is sent, nor loosen the agent: the terminal's default shell, the
log file, the web tools' browser, an LSP server's or a debugger's command and
arguments, a connection's base URL and API key variable, the agent's
permission mode, which model reviews its calls in `auto` mode
(`ai.auto_reviewer` and a connection's `reviewer`) and where the agents run
(`ai.agents`); nor lift a limit the user set: the cap on an agent's messages
to other agents (`ai.max_agent_messages`) and the vault's auto-lock
(`vault.lock_after_mins`). A plugin's mode is the user's too: a project only
switches the plugin within it. Stored in the project, these fields show their
value with "set in the global settings" and cannot be changed; found in a
project file, they are ignored, with a line in the log. A project's permission
rules may make the agent ask or refuse but never let a call through: every
`allow` among them is dropped the same way.

**Sidebar sections:**
- General, Editor, File Manager, Terminal, LSP, Debug, Logging, VFS, AI, Plugins — plain leaves
- **Keybindings** — expandable group (▶/▼), last in the list, with 9 sub-sections (Global, Editor, FileManager, GitStatus, GitDiff, GitLog, Terminal, Database, Viewer)

**Layout and icons** (General section, `[general]` in `config.toml`):
- **Icon mode** (`icon_mode`) — icons in panel titles: `auto` (default) shows emoji when the terminal draws them, `emoji` always, `unicode` none
- **Auto stack threshold** (`auto_stack_threshold`, default `80`) — a new panel goes under the active one instead of into a new column when a column would be narrower than this many characters
- **Min panel width** (`min_panel_width`, default `20`) — resizing a panel stops at this width; no panel gets narrower than 20 columns, so a smaller value works as `20`

**Navigation:**

| Shortcut | Action |
|----------|--------|
| `Up` / `Down` | Move within the current zone (sections / fields / buttons) |
| `Tab` / `Shift+Tab` | Cycle focus zones (Sidebar ↔ Content ↔ Buttons) |
| `Left` / `Right` | Do **not** change the zone: used for editing values (cycle enum, toggle bool), for moving between the keys of a keybinding row, and for collapsing the Keybindings group in the sidebar |
| `Enter` / `Space` | Activate: in sidebar — enter the section; in content — toggle bool/enum or start editing number/text; on a group header — toggle expand |
| `Escape` / `Ctrl+S` | Close the modal (everything is already saved). `Escape` first leaves what is open inside: a field being edited, a dropdown, a page opened from a list, a question in the buttons row |
| Mouse wheel | Scroll sidebar / content |

**Fields and indicators:**
- **Bool** — `[✓]` (on) or `[ ]` (off), toggled with `Enter`/`Space` or `Left`/`Right`
- **Enum** — `< value >`, cycled with `Left`/`Right`
- **Number** / **OptionalText** — `Enter` enters inline edit mode
- **LSP → Servers** — server list items are prefixed with a bullet `•`; there is also a `+ Add Server` row

**Keybindings — editing a binding:**  
Navigate bindings with `Up/Down`. Each row lists every key the action accepts — `Alt+W, Alt+X, F10` — and a cursor sits on one of them:

| Shortcut | Action |
|----------|--------|
| `Left` / `Right` | Move the cursor between the keys of the row; past the last key it lands on the `[+]` button |
| `Enter` | Capture a keypress for the slot under the cursor — replaces that key, or adds a new alternative on `[+]` |
| `Delete` | Remove the key under the cursor |
| `Shift+Delete` / `Backspace` | Clear every key of the action |
| `Escape` | Close the settings, or abandon a capture in progress |

The focused row ends with a `[+]` button; clicking it, or pressing `Enter` on it, captures a keypress and appends it. Clicking a key selects it, so the next `Enter` or `Delete` acts on what was clicked; a double click on a key captures it. A chord the action already accepts is refused and the reason is shown; a chord another action holds is stored with a warning naming where. While a keypress is being captured the row keeps showing its keys, the one to be overwritten marked in the warning colour.

The active section highlight in the sidebar is cleared when focus leaves it — the current section name is shown in the content-area header, so a dual highlight would just be misleading.

## Menu Bar

The menu bar is located at the top of the window and includes: menu items on the left, buttons of the open projects after them, system resource indicators (network speed, CPU, RAM and — when a battery is present — its charge), and a clock in HH:MM format on the right.
Menu activation/deactivation and each item can be accessed by mouse click or [keyboard shortcuts](#keyboard-navigation-and-panel-management).
A dropdown opens with no item chosen — a menu item's, a project button's, a panel's `[≡]` (`Alt+K`), an operation's and the stash button's: `←`/`→` walk on along the menu bar, `↓` chooses the first item and `↑` the last, and `Enter` acts only once an item is chosen. A submenu opened from an item with `▶` starts on its first item.

**Menu items:**
- `Bookmarks` — saved locations (directories, files, SSH, SFTP, web links). Opening one routes by type: directories and remote paths in the file manager, HTML/Markdown/Mermaid/CSV/image files and `http(s)` links in the built-in viewer (see [HTML preview](html.md); `O` there hands a page on to the browser), other text files in the editor, SSH in a terminal, databases in the DB viewer. Clicking a group header toggles its submenu, as in Commands.
- `Commands` — user-defined commands, project ones (bold) first, with group submenus; `Add command...` at the top creates one. Clicking a group header expands the submenu; clicking the same header again collapses it (toggle). See [Custom Commands](actions.md).
- `Windows` — panel creation submenu:
  - Open… — open a file, directory or URL through a prompt with suggestions (`Ctrl+G`)
  - Terminal — terminal panel (has submenu for choosing a shell: lists all available shells on the system, the default shell is marked with ●)
  - Files — file manager panel
  - Editor — text editor panel
  - Git Status — git status panel
  - Git Log — commit history panel
  - Journal — application log panel; the `TRACE`…`ERROR` pills in its header, or the keys `1`…`5`, show and hide each level
  - Diagnostics — LSP diagnostics panel
  - [Operations](operations.md) — background operations panel
  - Outline — structural code navigation panel
  - [Agent](agent.md) — coding agent panel
- `AI` — the coding agent's agents, sessions, skills and prompts, and a switch for the agents' browser window; see [The AI menu](agent.md#the-ai-menu)
- `Options` — settings submenu:
  - Themes — theme selection with live preview
  - Language — UI language with live preview
  - Settings — open the settings modal
  - Help — open the help window
  - Detach instance — leave this instance running in the background (shown only when it can detach; see [Detached Instances](detached-instances.md))
  - Quit — exit application
- `Projects` — project management submenu:
  - New project — start a project in another directory

    It picks the directory in a tree, as `F6` on a project whose directory is gone (see below) does: `→`/`←` expand and collapse a branch, `Enter` enters a directory, `Backspace` goes to the parent, `.` shows or hides hidden directories, `Ctrl+Enter` confirms from anywhere

    The file manager's keys work on directories there too: `create_dir` (`F7`/`D`, or the `New folder` button) opens a name row beside the entry under the cursor — at its level, not inside it, even when it is expanded; `rename` (`F2`/`R`) edits a name in place; `delete` (`F8`/`Delete`) removes an empty directory only. `Enter` applies the name, `Esc` drops it; a name that cannot be used keeps the row open and says why above the tree
  - Reopen projects of the last run (N) — shown after a run in which more than one project was open, until you use it or open another project yourself. It opens those projects in the background and leaves you where you are; each loads its layout the first time you switch to it — one whose agent left work unfinished (a run cut off or paused, a `/goal` or `/loop`, a request waiting to be tried again) loads at once, so its card rings and marks the project 🔔 — with new shells in its terminals. The list is saved whenever the set of open projects changes, so it survives a crash; a run that never opens a second project leaves it as it was. With several instances running, the one that changed its set last wins. A project another instance has open is left to it and not reopened. Every launch does the same on its own (`restore_projects`, on by default; **Reopen the last run's projects** in Settings → General): the directory you start in becomes the current project — added to the set when it was not in it — and the last run's projects open in the background around it; an agent's unfinished work in them waits until you enter its project. `--no-restore` skips it for one launch. `termide --restore` (`-r`) restores even with the setting off, as the menu item does, and starts in the project that run was in; started from a directory of that set, it stays there, so starting it elsewhere does not add that directory to the set. Without a saved set either starts as usual; a launch given a path (`termide <file>`, as `$EDITOR`, or `termide <dir>`) never restores
  - Below a separator, every project you have worked on. The ones open in this instance come first, in the order you keep them — a new one goes last, and the keys that move a panel between groups move the selected one: `Alt+PgUp`/`Alt+PgDn` one place up or down, `Alt+Home`/`Alt+End` to the start or the end; the mouse drags one over the others, and `Esc` during the drag puts it back; the order numbers them for `goto_project_N` and is restored with them — then — below another separator — the others, the most recently used first; a long list scrolls. Each row reads as in the project switcher: the mark, the time a project not open was last worked on (dimmed), the path — losing its start when too long — and 🔔. ● marks the current project, ○ one open in the background, ✗ one whose directory no longer exists (moved or deleted outside Termide), and 🔔 one whose panel waits for you (an agent's question or finished work, a terminal bell); while any does and its button is not on the menu bar, 🔔 precedes the `Projects` title. Switching to a project with 🔔 moves the focus to its waiting panel. With emoji icons off, `!` stands for 🔔 here and in panel headers. `Enter` or a click switches. `Delete`/`F8` closes a project open in the background, which stops the programs running in it, or deletes one that is not open: everything Termide keeps of it — the saved layout, unsaved buffers, logs and the permissions granted to it — dropping it from the list (its files are not touched); when it has agent sessions, the question offers to delete them too or keep them. Sessions belong to the directory, not the project, so one open in a panel — of another project working in that directory, or in another instance — stays, and the status line says how many stayed. Both ask first; a project open in another instance is not deleted. On the current project it switches to the project you left last and closes the current one, asking first only when programs run in it or files have unsaved changes; with no other project open the current one stays
  - Switching to another project leaves the one you were in open in the background: programs in its terminals keep running, agents keep working, and unsaved edits stay as they were. A project stays open until you close it or Termide quits. New project on a directory that is already open switches to it. Quitting names the background projects that still run something. `Alt+1`…`Alt+9` switch to the open project with that number, in the order the `Projects` menu lists them; `prev_project` and `next_project` step through them and ship unbound, see [Unbound actions](keybindings.md#unbound-actions)
  - A project is open in one Termide at a time, so that two never save its layout over each other or run its language servers and agents twice. Switching to, creating or moving a project onto a directory another instance has open is refused, and the status line names that instance: its pid, or the detached instance to attach to. Starting `termide` in such a directory ends before the UI with the same message — or, when a [detached instance](detached-instances.md) has the project and the launch has a terminal, attaches to that instance. A project reopened from the last run is taken only when it first loads, so another instance may open it first; it is then drawn crossed out in the menu bar and the project lists, entering it is refused the same way, and it stays in the list. A project is let go when it is closed or its Termide ends, however it ends. `$EDITOR` launches (`termide <file>`), `--prompt` and `--recall` take no project and are never refused
  - `Alt+\` opens the project switcher, a modal listing the projects as this menu does, one row each — the mark, when a project not open was last worked on (dimmed), its path and 🔔 — with the row under the cursor inverted. Typing filters the list by path. The cursor starts on the project you left last: `Alt+\` then `Enter` goes back to it. `Delete`/`F8` works as in the menu, and so do the keys that move an open project while nothing is typed in the filter
  - `F6` on a project's row moves the project and `F5` copies it — its directory with its files, and with it what Termide keeps of it elsewhere: the saved layout with unsaved buffers, the agent sessions with their checkpoints, the breakpoints and, for a move, the permissions you granted it and Claude Code's own sessions and memory of the directory (in `~/.claude/projects`, or `CLAUDE_CONFIG_DIR`), so a Claude Code panel resumes its session at the new path. The prompt is the file manager's copy and move prompt, with the project's path to edit; the target must not exist yet. Its folder tree starts with the directory the project is in and those of the other open projects. The files go through a background [operation](operations.md), with its progress and cancel button. A project open here closes for the move, asking first when programs run in it or files have unsaved changes, and opens again at the new path in its place in the list — the current one stays current, showing only the operations panel while it moves; a repository's links to its git worktrees are mended afterwards. A copy is a project of its own: it opens in the background after the original, its agent sessions under new ids, and nothing granted to the original is granted to it. A move is refused while another open project lies inside the directory, or another instance has the target open. When the operation fails or is cancelled, the project opens again where it was and what reached the target stays there
  - On a project marked ✗, whose directory was moved outside Termide, `F6` and `Enter` — here and in the project switcher — ask instead where it is now, picking the directory in a tree. What Termide keeps of it follows there as after a move: the saved layout with its paths, unsaved buffers, agent sessions with their checkpoints and Claude Code's own sessions, breakpoints and permissions, and a repository's links to its git worktrees are mended; no file moves. A directory that has a project of its own is refused: delete that one first or pick another

**Choosing and ordering the menus:** `Bookmarks`, `Commands`, `Windows` and `AI` can be hidden, and they and `Options` put in another order. `Options` is always shown, since the settings that bring a hidden menu back are in it; `Projects` cannot be hidden and stays last, before the project buttons, whose strip changes width as projects open and close. **Settings → General → Menu bar** shows or hides each of them, and a menu shown again takes its usual place. Dragging a title along the bar moves it among the others: its menu opens on the press, as with a click; the new order is saved when you let go, and `Esc` during the drag puts it back. In `config.toml` both are one list:

```toml
[menu]
items = ["options", "windows", "commands", "bookmarks"]   # AI hidden
```

A menu left out is hidden — `options` left out goes last instead — the order of the list is the order of the bar, and an unknown name is ignored; without `items` every menu is shown in the usual order. `Alt+M`/`F9` (`toggle_menu`) start on the first menu shown, and `←`/`→` walk the shown ones only.

**Project buttons:** each open project has a button `name`, the only one included, between the menu items and the indicators: the project's directory name, with its parent when two open projects share a name, after 🔔 for one that waits. The current project's button has the menu items' colour; the others are dimmed. They follow the order of the `Projects` menu, kept apart by a dim `" | "` — none before the first and after the last — and start two columns after `Projects`, the last menu item, so the strip reads as a block of its own. When they do not fit, the names lose their start — a short name keeps its width and the long ones share the rest equally; no name is cut below six columns: buttons drop out instead — the selected or dragged one last, before it the current project and the waiting ones — and the current project's name is the last to be cut. Once a button drops out, the `Projects` title shows how many projects are open, `Projects 3▾`, with 🔔 in front when one without a button waits; its menu lists them all. Where not even one project fits, the title stands alone. A button opens its project's menu as a menu item opens its dropdown: **Switch to project** for another project, **Move project…** (`F6`), **Copy project…** (`F5`) and **Close** (`F8`, `Delete`), on the current project only while another is open; a close closes the menu with the project. A click switches to another project; a click on the current project's button opens its menu, and a second click closes it; dragging a button along the bar moves its project, and `Esc` during the drag puts it back. In the open menu `←`/`→` walk the buttons after the menu items and before the indicators, each opening its menu, and the status bar shows the project's full path, which its button may have cut. `Alt+PgUp`/`Alt+PgDn` move the selected button one place left or right, `Alt+Home`/`Alt+End` to the start or the end, as in the `Projects` menu.

**System Resource Indicators** (clickable indicators open a details modal):

| Indicator | Description | Click opens |
|-----------|-------------|-------------|
| `↓…/↑…` | Network speed (↓ download, ↑ upload) | Top-10 processes by network activity |
| `CPU XX%` | CPU usage | Top-10 processes by CPU |
| `RAM X/YGB` | Memory usage | Top-10 processes by RAM |
| `⚡NN%` / `🔋NN%` | Battery charge (⚡ = AC connected / charging / full, 🔋 = on battery). Hidden on systems without a battery. | — (informational) |
| `DEVICE used/totalGB` (in status bar) | Disk usage | Top-10 processes by disk + filesystem partitions |

On a bar too narrow for all of them, they are left out whole from the left: the further right one stands, the longer it stays. By default the network speed goes first, then the battery, RAM and CPU, and the clock stays the longest. RAM shows its percentage (`RAM 45%`) where the amounts don't fit or would push CPU or the clock off. `Left` / `Right` skip an indicator that is not shown.

**Choosing and ordering the indicators:** each of them, the clock included, can be hidden under **Settings → General → Menu bar indicators**; one shown again takes its usual place, and the project buttons get the room of a hidden one. Dragging an indicator along the bar moves it among the others, and with that says which ones a narrow bar keeps: its window opens on the press, as with a click; the new order is saved when you let go, and `Esc` during the drag puts it back. In `config.toml` both are one list:

```toml
[menu]
indicators = ["cpu", "ram", "clock"]   # the network speed and the battery hidden
```

The names are `net`, `battery`, `ram`, `cpu` and `clock`; one left out is hidden, an unknown name is ignored, and without the key every indicator is shown in the usual order. The disk usage in the status bar is not among them.

Clicking the same indicator again closes the window it opened (toggle); the same behaviour applies to the disk indicator in the status bar.

Color coding (CPU / RAM): green < 50%, yellow 50–75%, red > 75%. Battery uses the same scale inverted (green when charging or above 50%, red below 25%). The battery reading is cached for 5 seconds so the per-frame render path never touches `/sys`.

The indicators, and a details window while it is open, are sampled every `resource_monitor_interval` milliseconds under `[general]` (default `2000`, at least `100`; **General → Resource monitor interval (ms)** in the settings). The clock turns over on the minute whatever the interval.

**Network activity modal** shows:
- **Application** — process name
- **Ports** — listening TCP ports (e.g. `80, 443`)
- **Conn** — number of active (ESTABLISHED) connections

Processes are sorted by connection count, highest first.

## Panels Area

The area fills the vertical space between the menu bar and status bar from left to right edge of the window.
The layout adapts to the terminal width, showing more panel groups on wider screens. Panels (terminal, editor, git) can be opened and will be placed alongside.

**Possible openable panel types:**
- [file manager](file-manager.md) — `Alt+F`
- [terminal](terminal.md) — `Alt+T`
- [text editor](editor.md) — `Alt+E`
- git status — `Alt+G`; outside a git repository, a version control plugin's status panel if one offers it (Perforce's opened files)
- outline — `Alt+O`
- diagnostics — `Alt+I`
- git log — `Alt+C`
- git diff
- [coding agent](agent.md) — `Alt+A`
- [operations](operations.md)
- image viewer
- journal — `Alt+L`

The **git status** panel has two selectors on top: the repository and the
branch. The branch list holds local branches and remote ones without a local
twin; `●` marks the branch checked out in the repository's main copy, `⧉` one
checked out in a linked worktree (worktree directories are not listed as
repositories of their own). The repository list is the tree the project holds:
drawn with the lines of the file tree, directories appear as dim rows that name
where the repositories under them live, and a folder named like the repository
inside it (`github.com/owner/owner`) writes no row of its own. A directory folds
like a folder of the file tree: `▼`/`▶` before its name, `Enter` or a click turns
it over, `←`/`→` close and open it; a directory cannot be chosen, and the folds
last as long as the panel. Opening the list opens the folders above the current
repository. The list scrolls only when the cursor leaves the visible rows. A project that is
a folder of checkouts therefore reads as `<host>/<group>/<repo>` instead of a run
of folder names that repeat themselves; the closed selector shows the same path.
The filter scores that path, so a host or a group finds the repositories inside it.
A panel restored from the layout opens on the repository it was saved with, and its
list still holds the rest of the project: one path was stored, but the plane around
it is rediscovered.
Choosing a branch never checks it out — it only changes what the panel shows:

- a branch checked out in the main copy or a worktree shows that working copy's
  changes, and staging, committing, diff, push and pull act in it;
- a branch checked out nowhere shows how far it is ahead of and behind the
  main copy's branch, with a `[Checkout]` button that checks it out into the
  main copy. When git refuses (uncommitted changes in the way, say), its message
  is shown as an error.

`[Log]` opens the git log on the same repository and branch. The log's own
branch selector marks branches the same way and only picks whose history to
show; after a checkout a log that follows HEAD moves to the new branch.

On a changed file, `S` stages it (a directory too) and `U` unstages it, `F3`
or `V` opens it to view and `F4` or `E` in the editor, `Space` or `F12` shows
its properties, and `Delete` or `F8` discards its changes after asking.
`Ctrl+R` reloads the status and fetches from the remote. `Ctrl+O` folds every
folder of both lists, at every depth, when any is open, and opens them all
when none is; folders a later refresh brings follow suit. These are `stage`,
`unstage`, `view`, `edit`, `info`, `revert`, `refresh` and `toggle_folds`
under `[git_status.keybindings]`. The global copy key (`Ctrl+C`) copies the
path of the file or folder under the cursor, relative to the repository.

The **git log** panel draws the commit graph with box-drawing pseudographics
(`● │ ├ ╮ ╯`) laid out from each commit's parents, with each lane coloured so a
branch can be followed by colour. To fall back to git's native ASCII `--graph`
instead, untick *Box-drawing graph in the git log* on the settings window's
General page, or set it in `config.toml`; an open log is read again in the
style chosen:

```toml
[git_log]
unicode_graph = false
```

The log reads history as you scroll: the first commits show at once, and more
are read while fewer than two screens remain below the view, with a *Loading
commits…* row under the last one meanwhile. `End` reads to the end of the
history, however long, and keeps the selection on the last commit as it goes.
The scrollbar spans the whole history from the start. When the log reloads —
after a commit, a checkout, a rebase — the selected commit stays selected, in
the same place on screen.

On a commit, `Enter` or `F3` opens its diff and `Space` or `F12` its details;
`Ctrl+R` reloads the log. All three but `Enter` are `info`, `view_diff` and
`refresh` under `[git_log.keybindings]`. Checking a branch out is done from the
git status panel.

`Ctrl+F` (`search` under `[git_log.keybindings]`) opens a find bar at the
bottom of the log that filters it: as you type, the list keeps only the
commits whose message — subject or body — author name, e-mail or hash
holds the text. `[Aa]` makes the match case-sensitive and `[.*]` takes the
text as a regular expression; with `[files]` on, a commit also matches when
the path of a file it changes holds the text. The search reads the history
as the log does, as far as the view needs, so the first matches show at
once even in a long history; the bar counts the commits found and, while
the search goes on, how many of the history's commits it has looked at.
The graph is left out while the list is filtered. `Enter` or `Tab` moves
from the bar to the found commits, where the keys act as on the whole log,
and `Tab` or `Ctrl+F` moves back. `Esc` closes the bar and shows the whole
history again, on the commit that was selected among the found ones.

The **git diff** panel (`[Diff]` in git status) shows the working tree's
changes, unstaged first, then staged ones marked `[staged]`, and stages or
discards them a hunk or a line at a time. The cursor walks the rows as drawn:
on a file's header it stands for the whole file, on a hunk's `@@` header for
the hunk, on a line for that line. `[` and `]` jump between hunks; `V` starts
a selection of lines and `Shift+↑↓` extends one, kept within a hunk, `Esc`
drops it.

- `Space` stages what the cursor stands for; on the staged side it unstages
  it. `S` only stages and `U` only unstages, as in git status. A selected line
  of context changes nothing, and says so.
- `D`, `Delete` or `F8` discards it from the working tree, after asking; on the
  staged side it unstages instead. `Ctrl+Z` brings back what the last discard
  took, while the panel stays open: the file is kept in git's object store
  first.
- Untracked, renamed and binary files go whole. Discarding an untracked file
  deletes it, so it always asks.

The panel cuts each patch from a diff git writes at that moment, so carriage
returns and a missing final newline survive; when the file changed since it was
drawn, the action is refused and the panel reloads. `Enter` folds a file,
`E`/`F4` opens it. `Ctrl+O` folds every file when any is open and unfolds them
all when none is; files a later refresh brings follow suit, and a file folded by
hand stays folded across refreshes. A commit's or a stash's diff only shows
changes, and `Space` folds there as `Enter` does. The keys are under
`[git_diff.keybindings]`: `toggle_stage`, `stage`, `unstage`, `discard`,
`undo_discard`, `select_lines`, `prev_hunk`, `next_hunk`, `toggle_collapse`,
`toggle_folds`, `edit`, `refresh`, `scroll_half_up` and `scroll_half_down`. `F5`
or `Ctrl+R` reloads the diff, and `Ctrl+U` / `Ctrl+D` scroll half a screen up or
down.

The same panel reviews an agent's changes: `/changes` in the agent panel, or
**Review changes** in its menu, opens it on what the agent changed since you
last accepted, and nothing else — your own edits made between requests stay
out of it. Each request snapshots the working tree into git (trees under
`refs/termide/review/`, which no log shows), so what shell commands and
external agents change is covered too. The agent keeps working meanwhile;
the review is after the fact.

- `Space` keeps what the cursor stands for: it leaves the review and stays
  in the file. Staging or committing a change keeps it as well.
- `D`, `Delete` or `F8` rejects it: it is undone in the working tree, and the
  agent hears of it in its next request, in a short note appended to your
  message. `Ctrl+Z` takes the last rejection back, and the agent is not told of
  it.
- `A` keeps everything; `X` rejects everything, after asking.
- A file you edited between requests as well is marked `edited by you too`:
  rejecting in it asks first, since your changes may be in the hunk, and `X`
  leaves such files as they are.

What you change while a request runs counts as the agent's. The keys are
`keep_all` and `reject_all` under `[git_diff.keybindings]`, with
`toggle_stage`, `discard`, `undo_discard` and `select_lines` reused.

Opening a **binary file** (with `Enter` or `F3` in the file manager) shows a
read-only **hex viewer** — `offset │ hex │ ASCII`, with the row width adapting to
the panel in 16-byte sections — instead of handing it to the system viewer. A
byte cursor is shown in both the hex and ASCII zones (`Tab` switches the active
one); arrows/`hjkl` move it, `Shift`+move selects, and `Ctrl+C` copies the
selection (as hex from the hex zone, as text from the ASCII zone). `Ctrl+F`
opens a find bar that searches an ASCII substring or — with the `[hex]` toggle —
a hex byte sequence like `ff fe`; matches are highlighted in both zones.

Opening a binary file with `F4` (edit) instead makes it **editable**: typing
overwrites the byte under the cursor — two hex nibbles in the hex zone, a
character in the ASCII zone — without changing the file length. Unsaved edits
show `*` in the title; `Ctrl+S` saves after a confirmation, first backing the
original up to `<file>.bak` — or to the first free `<file>.bak.N` when that
exists, so an earlier backup is never overwritten. `Ctrl+E` (or the `Edit:`
chip) switches between editing and viewing; over unsaved edits it first asks
whether to save them (with the backup), discard them, or keep editing.

`Ctrl+L` (or the `[Hex]`/`[Text]` chip in the status bar) toggles between hex
and text. For a real text file this swaps the panel in place for a read-only
editor (and the editor's own `Ctrl+L` swaps back to hex); a binary file — which
the editor can't open as text — toggles a lossy in-panel text view instead. The
toggle key is configurable:

```toml
[viewer.keybindings]
toggle_hex = "Ctrl+L"
```

**Features of closeable panels:**
- Have `[≡]` action button in panel title (click to open context menu with Close / Split / Merge / Move)
- Can be closed with Alt+W, Alt+X, or F10, and with Escape when the panel has nothing of its own to leave (a search bar, a selection, vim insert mode); a running terminal passes Escape to its program and the agent panel never closes on it; closing the last panel opens a file manager at the project root in its place
- Column width adjustable with `Alt+=` / `Alt+-`
- Per-panel height adjustable inside a stacked column with `Alt+Shift+=` / `Alt+Shift+-` (1-row step), by dragging the panel's bottom border with the mouse, or by dragging the panel header up/down within the column
- `Alt+F11` toggles the "fullscreen current panel" preset (one panel fills the column, others collapse to one row); pressing it again restores the previous heights
- In a column too short to give each of its panels seven rows, as many as fit stay open, those you focused last first, and the others collapse to their title; they open again when they get the focus or the column grows. Moving between open panels leaves every panel where it is. Heights you set by hand hold until termide is restarted
- Some panels size themselves to their content instead of taking a share of the column — the Operations panel is one — and keep that height through the fullscreen preset (focusing such a panel leaves the enlarged panel as it is); resizing such a panel by hand gives it an ordinary fixed height until it is closed
- Can be dragged by the top border to another position (see Mouse Interaction below)

**Panel action context menu:**

Clicking the `[≡]` button on the panel header (or pressing `Alt+K` / `Shift+F10` on the active panel) opens a dropdown with:
- **Move up / Move down** — reorder inside the current group (when the group has more than one panel)
- **Move left / Move right** — move the panel to an adjacent group (when there is more than one group)
- **Split / Merge** — split the panel out of its group into a new one (when stacked), or merge a solo panel into its neighbour
- **Close** — close the panel (with confirmation when needed)

Items are filtered by context: e.g. *Split/Merge* is hidden when there is only one panel in one group, *Move up/down* is hidden for solo panels.

**Mouse Interaction:**
- Click on the title area activates the panel; double-click on a file-manager title opens the directory picker.
- **Drag a scrollbar thumb** (the `▌` block on a panel's right border, or
  the `━` block on the bottom border where a horizontal bar is drawn) to
  scroll the panel to that position. Only the thumb is grabbed this way:
  the bar's track and any border without a bar keep resizing the layout as
  described below. Dragging the thumb of an unfocused panel scrolls it in
  place without moving the focus, the same as the mouse wheel.
- **Drag a panel's bottom border** within a stacked column to resize its
  height (live `━` ghost line previews the new divider position, the
  resize is applied on release).
- **Drag a panel by its top border (title area)** to either resize or
  reorder the panel:
  - Release inside the source panel's body or the upper neighbour's
    body → vertical resize: the divider above the dragged panel snaps
    to the cursor (top panel of a group has no divider above and falls
    through to the move logic).
  - Release on another panel's header row in the same group → reorder:
    insert before / after the target depending on the source position.
  - Release over another panel's body in a different column → move the
    panel into that group, splitting the target panel at the drop row.
  - Release in the 2-cell gutter between two groups → create a new
    group at that position.
  - Release past the rightmost group → append as a new last group.
  - During the drag, a thick `━` line marks horizontal drop zones
    (resize / split inside a column) and a thick `┃` line marks
    vertical drop zones (new column between groups).
  - Press `Escape` during a drag to cancel.

## Status Bar

The status bar is designed to display additional information about work in the active panel.
Depending on the type of active panel, corresponding data is displayed.

In the panels that list things it tells about the row under the cursor what
the list has no room for:

| Panel | Shown |
|-------|-------|
| Diagnostics | the code, the whole message and its source |
| Git status | the file's full path, what happened to it and its lines, `+12 −3`; for a folder, its files and their lines together |
| Git log | the hash, the author, the branches and tags, the whole subject |
| Outline | the symbol's kind, its name with its parents, its line |
| Debug | the variable's name, type and full value, or the frame's function and place |
| Journal | how many entries the level filter shows of all, and whether the view follows new ones |

With the cursor on no row, a summary stands there: in git status, how many
files are unstaged and staged and the lines they change.

The progress of background file operations and the disk space indicator sit
flush right; on a narrow terminal the panel's own text is cut, ending in `…`,
so these stay visible.

The outcome of an action — a file saved, items deleted, a bookmark added —
shows in place of the panel's own text for five seconds, or until you press a
key or click it. An error stays until then. Both are written to the journal.

Work you started that takes a moment — a commit, a branch switch, staging or
discarding a change, keeping or rejecting an agent's change, working out a
debug launch, a content replace in the file manager — runs in the background
while the interface stays live, and the status bar names it before those
indicators: `| ✻ Switching branch… 3s`. It appears once the work has run for
150 ms (quicker work would only flicker), shows a clock after a second, and
counts any other work running beside it as `+N`. Pressing the same action
again while it runs does nothing. Opening the password vault and stopping
plugins at quit hold the interface for a moment; the status bar names them
too.

The resource windows (network, CPU/RAM, disks) gather their figures in the
background: a window opened before the first reading shows a loading line
and fills in when it lands.

### Disk Space Indicator

The disk is the one the panel's directory, file or repository is on; the diagnostics, debug and journal panels show the project's.

The status bar shows disk space information on the right side in the format: `DEVICE used/totalGB (usage%)` with color coding based on usage level:

**Color Coding:**
- **Green** when disk usage < 50%
- **Yellow** when disk usage 50-75%
- **Red** when disk usage > 75%

**Format:** `DEVICE used/total (usage%)`

Example: `NVME0N1P2 386/467Gb (83%)`

The device name is automatically detected from the filesystem:
- On Linux: shows partition names like `NVME0N1P2`, `SDA1`, etc.
- On macOS: shows the disk container identifier (e.g. `DISK3`)
- The displayed device corresponds to the storage pool where the current directory is located

The disk window lists one row per storage pool, with the filesystem type as a second column. On macOS all APFS volumes of one container (`/`, `/System/Volumes/Data`, `Recovery`, …) share the same free space, so they are reported as a single row instead of repeating identical numbers.

## Keyboard Navigation and Panel Management

| Shortcut          | Action                                     |
|-------------------|--------------------------------------------|
| `Alt+M` / `F9`    | Activate / deactivate menu                 |
| `Alt+F`           | Open file manager panel                    |
| `Alt+T`           | Open terminal panel                        |
| `Alt+E`           | Open new file editor panel                 |
| `Alt+G`           | Open git status panel (outside git: a plugin's, such as Perforce's opened files) |
| `Alt+O`           | Open outline panel                         |
| `Alt+A`           | Open coding agent panel                    |
| `Alt+I`           | Open diagnostics panel                     |
| `Alt+C`           | Open git log panel                         |
| `Alt+L`           | Open journal panel                             |
| `Alt+P`           | Open Settings (preferences)                    |
| `Alt+H` / `F1`    | Open help window                           |
| `Alt+Q`           | Close application                          |
| `Alt+D`           | Detach the instance (when it can detach)   |
| `Escape`          | Close panel (not a running terminal or the agent) / Close modal |
| `Alt+W` / `Alt+X` / `F10` | Close panel                        |
| `Alt+Left`        | Go to previous panel group (horizontal)    |
| `Alt+Right`       | Go to next panel group (horizontal)        |
| `Alt+Up`          | Go to previous panel in group (vertical)   |
| `Alt+Down`        | Go to next panel in group (vertical)       |
| `Alt+PgUp`        | Move panel to previous group               |
| `Alt+PgDn`        | Move panel to next group                   |
| `Alt+Home`        | Move panel to first group                  |
| `Alt+End`         | Move panel to last group                   |
| `Alt+Plus (=)`    | Increase active group width                |
| `Alt+Minus (-)`   | Decrease active group width                |
| `Alt+Shift+=`     | Grow focused panel height (1 row)          |
| `Alt+Shift+-`     | Shrink focused panel height (1 row)        |
| `Alt+F11`         | Toggle fullscreen for the focused panel    |
| `Alt+Backspace` / `F11` | Toggle panel stacking (merge/unstack) |
| `Alt+K`           | Open panel action menu (`[≡]` dropdown)    |
| `Shift+F10`       | Open panel action menu (alternative)       |
| `Alt+\`           | Open the project switcher                  |
| `Alt+N`           | Start a new project                        |
| `Alt+B`           | Add bookmark, then back to the panel       |
| `Ctrl+P`          | Open command palette                       |
| `Ctrl+G`          | Open a file, directory or URL              |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste in the focused panel |
| `Alt+1-9`         | Switch to open project by number           |

### Command palette

`Ctrl+P` lists every command. Typing filters it with a fuzzy match against the
command name, its category and its keybinding, best match first, with the
matched letters highlighted: `gitlog` finds *Open Git Log*. The filter takes
fzf's syntax — space-separated words must all match, `'word` matches
literally, `^word` at the start, `word$` at the end, and `!word` excludes.
Lower-case letters match either case; an upper-case letter matches only
itself.

### Open prompt

`Ctrl+G` (or **Windows ▸ Open…**) asks for a file path, a directory, a
database URL or an `http(s)://` address and opens it in the matching panel.
It works from every panel except two: the file manager keeps `Ctrl+G` for its
own *Go to path* (which offers the same suggestions), and a terminal passes it
on to the program running there. A relative path is taken from the focused
panel's directory.

A list under the input follows what you type:

- a name (`hpprov`) is matched fuzzily against the project's files — what git
  ignores and `.git` itself left out — best match first, with the same syntax
  as the [command palette](#command-palette);
- a path (`/`, `~/`, `./`, `../`) completes from its directory, directories
  first;
- a URL gets no list.

`↑` / `↓` pick a suggestion, `Tab` puts it in the input (a directory then
lists its contents), and `Enter` opens it — or the typed text when the list is
empty. A click opens a suggestion.

### Caps Lock

Termide opts into the [Kitty keyboard protocol](https://sw.kovidgoyal.net/kitty/keyboard-protocol/) via `KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES | REPORT_ALTERNATE_KEYS | REPORT_EVENT_TYPES`. `REPORT_EVENT_TYPES` exposes `KeyEventState::CAPS_LOCK`, which the hotkey matcher uses to ignore the spurious `Shift` modifier that X11/Linux terminals attach to every letter event while Caps Lock is on.

The practical effect:

- Bindings like `Alt+T` keep working with Caps Lock pressed (without this, the event would arrive as `{Char('T'), Alt|Shift}` and miss the `{Char('t'), Alt}` binding).
- Intentional `Shift+letter` bindings (e.g. `Ctrl+Shift+F` for content search) stay distinct from their unshifted counterparts — Shift is only ignored when Caps Lock is actually reported.
- Terminals without Kitty protocol support (Caps Lock bit not delivered) fall back to strict modifier comparison, so behaviour there is unchanged — use those terminals without Caps Lock for best results.

On macOS termide also requests `REPORT_ALL_KEYS_AS_ESCAPE_CODES`, so that `Option+<letter>` arrives as `Alt+<letter>`; it costs dead-key and IME composition and is turned off with `general.report_all_keys = false` — see [keybindings.md](keybindings.md#macos-option-is-not-alt).

Modified arrow keys and Home/End are encoded for the embedded terminal emulator — see [terminal.md](terminal.md#interaction).
