# Changelog

All notable changes to Termide will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.55.0] - 2027-01-01

[0.55.0]: https://github.com/termide/termide/releases/tag/0.55.0

### Added

- **A theme colors the code.** Each of the 44 built-in themes now highlights code in its own palette — Dracula, Nord, Gruvbox and the other well-known ones in their published colors — where all dark themes shared one palette and all light ones another. A `[syntax]` section in a theme file sets the color, bold, italic and underline of keywords, strings, comments and the other scopes, under names close to Helix's; it applies in the editor, the Markdown and HTML viewers and the agent's transcript. A custom theme without the section keeps the common colors.
- **A background command shows its output.** A click on its card in the Operations panel, or `Enter` there, opens the output in a terminal panel, live and in color; closing the panel leaves the command running, and the next click shows it again. A command that fails keeps its card, with `✗` and the exit code, until you dismiss it, where it used to vanish like one that succeeded. Background commands now run in a terminal of their own and stop when termide quits, which asks first and names them.
- **The menu bar's indicators can be hidden and reordered.** Settings → General → Menu bar indicators shows or hides the network speed, the battery, RAM, CPU and the clock, and dragging one along the bar moves it among the others; the project buttons get the room of a hidden one. The order also says which ones a narrow bar keeps: the leftmost goes first. For that, the usual order is now network speed, battery, RAM, CPU, clock. In `config.toml` it is `[menu] indicators`.
- **Addresses in files and links to file servers can be followed.** `Ctrl+Click` in the editor opens a web or server address found anywhere in a file; elsewhere it still goes to the definition or shows a color. An `smb://`, `sftp://`, `ftps://` or `nfs://` address now opens from the editor, the terminal, the agent panel and the viewers alike, in a file manager on that server, with a file selected in its directory. `Alt` in the click hands the address to the system instead.
- **Termide installs with WinGet on Windows.** `winget install Termide.Termide` installs it, `winget upgrade` updates it and `winget uninstall` removes it, with no script to run ([#76](https://github.com/termide/termide/issues/76)). A new release reaches WinGet some time after it is published, once Microsoft accepts it.

### Changed

- **A connection picked during a task always takes over at the next step.** Leaving Claude Code, Codex or Gemini CLI in the middle of a task used to wait for the whole task to end. Now the step under way finishes, the agent's turn is stopped there, and the task carries on on the new connection by itself, with the messages still queued. Moving onto a CLI agent no longer asks whether to wait for the task's end; switching to or from an external agent still does.
- **MartLLM and AI API take the reasoning level.** An OpenAI-compatible connection to `https://api.martllm.com/v1` or `https://api.aiapi.network/v1` sends the level as `reasoning_effort`, so its **Reasoning** chip offers the levels of the model rather than only `off` and `high`. At MartLLM termide also names itself, and MartLLM ranks such apps publicly with their request and token counts; **Identify as Termide** on the connection's page turns that off.
- **The menu bar tells how many projects are open when not all fit.** The title of the `Projects` menu then reads `Projects 3▾`, with 🔔 in front when a project without a button waits. Names are no longer cut to a letter or two: buttons drop out instead, the current project's name staying whole the longest.
- **Moving or copying a project offers the folders your projects are in.** The prompt's folder tree starts with the folder the project is in and those of the other open projects, and no longer lists the project itself, where it cannot go.
- **The cursor line's number is highlighted.** In the focused editor it is bold and in the theme's accent color; a line git marks as added or modified keeps that color.

### Fixed

#### Copying and moving

- **Moving a remote item onto itself no longer deletes it.** When the server refused the rename, the item was uploaded over itself and then deleted as the move's source. A move onto itself now leaves the item where it is, a copy onto itself takes the next free name, and a copy or move into the item itself is refused, as for local files.
- **A cancelled or broken upload over SMB, NFS or FTP leaves the file it was to replace as it was.** The server's file was emptied first, so a cancel or a lost connection cost its old content. The new content now goes to a hidden file beside the target and takes its place only once whole, as over SFTP; a server that takes no file beside the target still gets it written in place. Permission bits are kept over NFS, and over FTP where the server allows setting them.
- **With two servers open, a copy or move uses the right one.** It took the file from the first remote panel rather than the one it was started in, and wrote to the source's server when the destination was on the other one; a transfer that waited its turn could reach the wrong server too. In an expanded tree the folder of the item was dropped, so a remote copy, rename or delete could hit another file of that name. Files now also go from one server to another.
- **Moving a folder to or from a server removes it where it was.** A local folder moved to a server stayed on the disk though the move was reported as done, and an SMB or NFS server refused to delete a moved folder that still held its files. The source is now deleted once everything in it has arrived; what was left out, or added or changed meanwhile, stays, and the move says so.
- **Copies and uploads of several files go through to the last one.** Opening any dialog meanwhile silently dropped the files not reached yet, and a second upload of several files stopped the first. An upload's card went away after its first file; it now counts the files and stays until the last, so the upload can be watched, paused and cancelled.
- **Cancel and pause act on the operation they are asked for.** A waiting transfer that was cancelled left its card on the Operations panel for good, and `Space` could mark a background command, or a copy of several files under way, as paused though it ran on. The menu of an operation is now translated.
- **A rename that changes only the letter case of a name takes effect on macOS and Windows.** Renaming `readme.md` to `README.md` reported success and left the old name; a folder was refused as copied into itself.

#### Files, editor and panels

- **Restored changes no longer overwrite a newer file.** When termide ended with unsaved changes and another program wrote the file before the next start, the changes came back without a word and a save replaced the newer text. The editor now shows `[changed on disk]` and refuses to save until you reload or save elsewhere.
- **A row edit stays in the table it was made in.** Opening another table while the changes of a database row were still being saved sent the rest of them to the row with the same key there. They now go to the row they were made in, and to no other database when another one is opened: the panel then says the edit was not saved.
- **A folder on a mount that does not answer no longer freezes the program.** The status bar read the permissions, owner and number of items of the folder under the cursor while the screen was being drawn. They are now read in the background, with `…` in their place until they come.
- **A folder that was removed and made again refreshes the panels on Linux.** After switching to a branch without a folder and back, changes to the files in it no longer reached the file panels and the git status.
- **The folder tree of a path prompt takes every click and shows what it opens.** A click on its top row went to the text field above it, and a folder expanded on the last visible row only turned its arrow, as if it were empty.
- **The cursor line reads well in every theme and reaches the right edge.** Code as dark or as light as the line under it, as in `windows-98`, takes a color of the theme that reads there; scrolled sideways with word wrap off, the highlight no longer stops short of the edge.
- **Colors follow the theme and the terminal.** The Markdown and HTML viewers kept the old colors when switching between two dark themes, or two light ones, and a detached instance kept those of the terminal it was first attached to.
- **Resizing the window no longer blanks the screen.** The screen was cleared first and drawn only once everything was laid out at the new size, which showed as a flicker with long agent conversations open.
- **`termide --detached` starts in every terminal.** In a terminal that answers queries quickly the new instance was killed as soon as the client attached to it, and the shell only said “Instance … ended with code 1”.

#### Agent

- **Reasoning goes back to DeepSeek and to the gateways.** A conversation with tools on DeepSeek's API could stop at your second message with "`reasoning_content` must be passed back". Termide now answers that demand with the reasoning of the whole conversation, on any server that makes it. Gateways such as OpenRouter and TrustedRouter get the current turn's reasoning between tool calls, signed and encrypted parts included, so a model there keeps its train of thought.
- **A switch at the next step is no longer stalled, lost or made against your pause.** It held the very task the agent was waiting on, was dropped when a task still ran in the background, lost the messages queued before it, and overrode `/pause`. The delegated tasks now finish first, the switch is then made and the work carries on by itself, or waits for your `/continue` if you paused it.
- **A task carried on keeps its connection, model and limits.** Carried on with `continue`, or after a restart or a usage limit, it went back to the session's own connection and model, and could use the tools you had switched off; the `auto` mode reviewer did not see what you had told the agent not to do, `/undo` did not cover its changes, and it could not ask you a question. It is now held to all of it, as when it was first handed over, and its card keeps showing the task in its own words.
- **A delegated task's answer is no longer lost as the task moves to the background.** When the task finished at the very moment its call let go of it, the agent was told that it went on in the background, and the answer never came.
- **A relative link with a non-Latin name in an agent's answer no longer crashes the program** when the pointer is over it.
- **`adapter` in an `AGENT.md` is no longer reported as an unknown key.** The setting was read and worked all along.

#### Windows

- **Folders on SFTP and FTP servers open, and files in them can be copied, renamed and deleted.** Paths below the first folder went to the server with backslashes, which it takes for part of a name. On Linux and macOS, a file whose name holds a backslash is now found over FTP and NFS too.
- **Save As into a folder picked from the tree saves the file there.** The whole old path was put after the picked folder, and the save failed.
- **Language servers installed with npm start.** npm installs `typescript-language-server`, `pyright` and the like as `.cmd` launchers, and only an `.exe` was looked for. A plugin whose command is such a launcher now starts too.
- **WSL distributions in the shell list start.** Their names were read in the wrong encoding.
- **Plugins built on the Python library handle non-ASCII text.** It arrived garbled, and an edit after it landed in the wrong column. A plugin of your own carries a copy of the library: replace its `termide_plugin.py` with the one from `examples/plugins/sdk`.

### Security

- **A project cannot pick the model that reviews the agent.** A repository's `.termide/config.toml` could name the model that checks the agent's calls in `auto` mode, and so let through what yours would stop. `[ai.auto_reviewer]` and a connection's `reviewer` now count only in the global settings; found in a project, they are ignored with a line in the log.

## [0.54.0] - 2026-12-26

[0.54.0]: https://github.com/termide/termide/releases/tag/0.54.0

### Added

- **`Ctrl+F` searches the conversation in the agent panel.** The bar of the
  editor and the terminal takes the prompt's place and looks through messages,
  answers, reasoning, commands and their output. A match in a folded block
  unfolds it, and the block folds back when you move on; what you had typed in
  the prompt comes back when the search ends.

### Changed

- **A click beside a window closes it, as `Esc` does.** The command palette, the project and directory switchers, the directory picker, the choice and file info windows now follow the rule lists and confirmations already did. A form being filled in stays open, and so does a question an operation is waiting on.
- **The key that opened a window closes it.** `Ctrl+P`, `Alt+\` and `Alt+P` close the command palette, the project switcher and the settings again, as `F1` does the help.
- **Confirmations that lose something start on "No".** Reverting in git, dropping a stash, replacing a file or text across files, deleting a bookmark, command, project or agent session, closing a panel or quitting with work running, and running a command the project brings no longer go ahead on a stray `Enter`; press `Y`. The question is now always in the window's text.
- **A short column collapses panels instead of squeezing them.** When a column cannot give each panel seven rows, as many as fit stay open, those focused last first, and the others show only their title until they get the focus or the column grows. Heights set by hand hold until a restart.
- **The status bar tells about the row under the cursor.** Git status, the git log, diagnostics, the outline, the debug panel and the journal repeated their title there; now they show what their lists cut off: a file's full path with its changed lines (`+12 −3`), a commit's author and whole subject, the full text of an error, a symbol with its parents, a variable's full value, how many journal entries the filter leaves. The disk indicator stands at the right in these panels too.
- **A key means the same from panel to panel.** `Backspace` no longer reverts a file in git status or cancels an operation; `Delete` and `F8` do, and also discard in the git diff panel beside `D`. In git diff `S` stages and `U` unstages, as in git status, and `Ctrl+Z` brings back a discard (`U` before). In the git log `F3` opens the diff beside `Enter`, in place of `D`, and `F12` shows the details beside `Space`. Git status views with `V` and edits with `E`, like the file manager. In diagnostics `F` switches the severity filter, in place of `Ctrl+F`. The references list takes `j`/`k` in vim mode only. Keys set in your own config stay as they are.
- **A long command copied from the agent's conversation is one line again.**
  Text selected with the mouse in messages, reasoning, commands and their
  output joins the lines the panel wrapped, as answers already did.
- **Renaming a session starts from the title it shows.** `F2` on a session with
  no name of its own opens the field filled with its first prompt instead of
  empty, in the agent panel and in the banner's list; `Enter` keeps it as the
  name, and an emptied field goes back to following the first prompt.
- **A command runs again in its own terminal.** A `terminal` command from `commands.toml` returns to the panel it opened before instead of adding another on every run. If that terminal is busy, holds an unsent line or was moved to another directory, a new one opens; other parameter values start a new shell in the same panel, or in a new one while the old shell has background or suspended jobs. `reuse = "idle"` lets a command take any idle terminal of its directory, `reuse = "never"` brings back a new panel each time.
- **A click on the agent's figures opens the session info.** The session's token totals and the context gauge at the right of the status bar lead to the same window as `F3`, which breaks them down.
- **A window that asks for a line of text is titled by what it asks for.**
  Renaming a session says **Session name** on its border instead of **Input**
  with the question below, and so do the model id, the path to open, renaming a
  symbol and evaluating an expression in the debugger.
- **The subagents' and the reviewer's model are picked from a list.** **Subagent model** and **Reviewer model** on a connection's settings page took only a typed id; they now open the models of the connection they run on, and an id can still be typed.
- **TrustedRouter takes the reasoning level.** An OpenAI-compatible connection to `https://api.trustedrouter.com/v1` sends the level as `reasoning_effort`, as one to OpenRouter does, so its **Reasoning** chip offers `low`, `medium` and `high`; it was taken for a server with a chat template and got only `off` and `high`. Termide also names itself there, with its name and address, as it does at OpenRouter. TrustedRouter lists such apps publicly, with their request and token counts; **Identify as Termide** on the connection's page turns that off.
- **A subagent is told of its step limit.** It used to be cut off without
  warning, often before it wrote its result down. Its task now names the limit,
  and near the end it is told how many steps are left, to save what it has and
  answer; Claude Code reads this in the results of its tools.
- **A finished subagent can be asked for more.** `start_session` with `continue`
  carries on a task that finished, not only one stopped at its step limit, and
  the answer names the id it takes. A `send_message` to such a task is no longer
  left in a log nobody opens: the agent is told to use `continue`.
- **A delegate left unfinished shows over the layout.** A click on its row shows the task as it stopped, as a running delegate's row does, instead of opening a panel; `F5` or **Continue** carries it on and the same view follows it, `F9` moves it into a panel.
- **Delegates left unfinished go on all at once or as you pick them, before their agent does.** A session reopened with several delegated tasks unfinished offers **Continue all** or a list to check the ones to continue. It asks before the agent goes on, and now also when the session had stopped on a failed request, where trying again used to leave the delegates behind in their rows and the agent handed the same tasks over a second time.

### Fixed

- **`Shift+Home` and `Shift+End` move the terminal at once.** The jump to the top of the history or back to the prompt could stay unseen until the program wrote something; so could the return to the prompt on typing into a scrolled terminal.
- **The current search match stands out in every theme.** In Windows XP, Gruvbox, Norton Commander, Far Manager and DOS Navigator it had the color of all the other matches in the editor and the terminal; it is now drawn on the theme's text color there.
- **The command palette shows every keybinding.** A long command name pushed its category out of the column and its keybinding off the window. The window is now as wide as its columns need, and on a narrow terminal the name is cut instead.
- **`Alt+B` goes back to the panel.** Adding a bookmark by its key or from the command palette, or cancelling it, left the Bookmarks menu open, and the menu then swallowed the next hotkeys. The status bar now confirms the bookmark; from the menu, adding one still returns to the menu.
- **The outcome of an action shows in the status bar of every panel.** "File saved", the number of items deleted or how a git operation ended went only to the journal while the editor, the file manager, a terminal or the agent had the focus. They now take the place of the panel's own text for five seconds, or until a key or a click. `Alt+\` with no other project to switch to says so instead of doing nothing.
- **A narrow menu bar keeps the clock, CPU and RAM.** On an 80-column terminal
  the indicators ran off the right edge, and the memory, the battery and the
  clock were cut off or missing. The bar now leaves out whole indicators, the
  network speed first and the clock last, and shows RAM as a percentage where
  the amounts don't fit.
- **Counts agree with their words.** The file info, the diagnostics panel,
  folded blocks of the agent's transcript and copy notes said `1 items` or
  `1 more lines`, and in Russian "3 элементов"; the word now takes the form its
  number asks for.
- **Modal buttons are clicked where they are drawn, in every language.** In
  Russian and other non-Latin languages the buttons of the input, command
  parameters and command settings modals answered clicks some columns beside
  themselves, as did the command's mode selector in any language. The disk
  indicator and the column headers of wide scripts had the same fault.
- **Cancelling with the mouse leads where `Esc` does.** Clicking Cancel or beside a window returns to the menu or the conflict question it came from, instead of dropping it.
- **`Esc` closes the settings from their fields.** It took two presses there, the first only going back to the list of sections; `Shift+Tab` still does that.
- **A command still running no longer spills into the next agent session.** The output of a slow `$` command or a `/name` command script came to whichever session was open when it ended, and a script's output was even sent to the agent there as a request. Leaving the session now stops the `$` command and drops the script's output.
- **Switching to an external agent and back shows that agent's own tools.** The toolset list and its count kept the tools, skills and MCP servers of the agent left, and an external agent was told of that agent's skills instead of its own.
- **An agent runs on its own model across external agents.** The model named in its definition or its route was dropped on a switch from or to an external agent, and an external agent went back to its default one once it was restarted or its session was opened later.
- **A file the agent read shows its line numbers apart from the text.** Tabs in
  the output of the agent's tools are drawn as spaces instead of vanishing,
  which glued each number to its line and lost the indent of tab-indented code,
  and the first line keeps its indent.
- **Auto mode no longer takes a new call for a repeat.** The reviewer was shown
  the call it judged twice, as pending and as already made, and could block it
  as a duplicate: an agent handing work to another was told that one was
  already running. The call now shows only as pending, and those made in the
  same reply after it are marked as such.
- **`/undo` no longer loses the original of a file it cannot put back**: when a file could not be written (a full disk, no permission), its copy was deleted with the checkpoint and the panel reported success. It now names the file and the folder where the original is kept; rewinding to a message does the same.
- **"Save and close" of a file on a server no longer loses text typed during the upload**: the editor closed as soon as the upload ended, with whatever had been typed meanwhile. It now stays open with those changes unsaved, and the status bar says why.
- **A crash no longer loses unsaved changes**: an internal error ended termide on the spot with everything not saved. It now keeps the changes as an end by a signal does, and while termide runs they are backed up a few seconds after you stop typing, so `kill -9` or a power cut costs seconds. The next start opens the files with the changes on top; "Quit anyway" still discards them.
- **A file opened from a server is still saved to the server after a restart**: its editor came back as one of the local temporary copy, so saving said it was saved while the server never got the changes. The editor now keeps the file's address and unsaved changes, and the first save connects again.
- **Undo takes back a run of typing in any script**: text in Cyrillic, Chinese or any other non-ASCII letters was undone one character at a time, where Latin text went as one step. Erasing with Backspace is one step in every script, too.
- **The database viewer shows values of every type**: numeric, dates, UUID, JSON, arrays, enums and unsigned integers looked like `NULL` on PostgreSQL and MySQL, in copied rows too, and a row with such a key could not be edited. They are now shown and edited as the server's text of them, and a long number is saved with all its digits.
- **Changing a setting or a bookmark keeps the comments in `config.toml` and `bookmarks.toml`**: every save wrote the file anew, dropping comments, their order and any key termide did not know. Only what changed is rewritten now, in the global files and in a project's.
- **The agent sees rustc's errors after its edit even on a busy machine**: the edit's result waits for the `cargo check` rust-analyzer runs on save to begin, where a clean first report used to pass for the answer. An error the file already had is no longer called new when rustc reports it after rust-analyzer did, or when the edit came before the server was through with the file.
- **Auto mode asks a reviewer that gave no verdict once more.** A local model
  that reasons even when asked not to could spend the whole reply on reasoning,
  and the call stopped at a card with no one there to answer it. The reviewer is
  now asked again with four times the room before the question goes to you, and
  the log says how the reply ended.
- **An agent with `shell` can close its terminals.** `shell` told an agent whose
  `tools` list left `terminals` out to use it, so a terminal it opened could only
  be killed. `terminals` now comes with `shell`, as `jobs` does with
  `start_session`.
- **A long command of the agent reaches a terminal session whole**: sent to a session just opened, or right after another command, one longer than about 1 KB on macOS was cut and never ran, and the agent waited out its timeout. It is now typed once the shell takes it, and its timeout counts from there.
- **The `auto` reviewer reads your limits as you meant them.** "Change only
  `docs/TESTS.md`" no longer stops a build or a test run, whose products are not
  edits, and "don't write the code yourself", said to the agent that delegates,
  no longer stops the subagent it hands the code to. What you forbade outright
  holds in both.
- **The errors of a long `cargo check` reach the agent**: when the language server was still checking the file 5 seconds after an edit, the agent was told nothing. The edit's result now says the check goes on, and the errors it finds are added to the result of the agent's next tool call after that.
- **An external agent's turn may last longer than a day**: termide gave up on a turn after 24 hours and showed "Model unavailable" while the agent was still at work. A turn now lasts until the agent ends it or you stop it. The card's countdown also no longer stands at zero while a command the agent left running goes on: the request is tried again on time, and a `/goal` survives the wait.
- **Nix installs termide again, and without compiling it.** `nix run` and
  `nix profile install` stopped with `attribute '"1.100.1"' missing`, as the
  flake's Rust overlay was older than the compiler it asked for. The new
  package `github:termide/termide#termide-bin` takes the release binary, and
  the install script uses it for the latest version. Building from source no
  longer compiles and runs the tests.
- **A delegate runs on the connection and model you agreed to.** When an agent asked to hand a task over on another model than the role's own, answering **Run** started it on the role's model all the same; only **Remember for role** took effect.

### Security

- **The SSH key passphrase does not linger in memory.** The passphrase kept for the session, so that git does not ask for it again, is wiped when git refuses it or termide quits; it stayed behind in freed memory before.
- **Opening a folder of someone else's repository no longer runs a program from it.** A clone can carry a directory laid out as a bare git repository, whose `config` names a program for git to start; walking into it in the file manager was enough to run it. termide now has git refuse such a directory, so the Git panels stay empty in a bare repository, your own included, though not in its worktrees. `core.fsmonitor` is no longer used for termide's own calls either.
- **In auto mode a call too long for the reviewer to see whole asks you**: the reviewer was shown the first 8000 characters and its verdict covered the rest, so a command could be allowed for a harmless beginning.
- **The agent no longer gets a command past the permission question by its spelling**: a quote in a `#` comment hid the line after it, `find . -{depth,exec} …` hid `-exec` in braces, `$'\''` hid what followed, and `git config key value --get`, which sets the key, counted as a read. Each now asks, as does `git` in a directory of the project laid out as a bare repository. A comment by itself no longer asks: `ls # all of them` runs like `ls`.
- **The unlocked password vault's private key stays out of swap**, and on Linux out of core dumps. It was in ordinary memory, which the system may write to disk. Where the system refuses to lock the memory, the vault unlocks as before. Passwords already handed out are not covered ([#70](https://github.com/termide/termide/issues/70)).

### Performance

- **Long changed lines no longer freeze the editor.** With word wrap off, a rewritten line of tens of thousands of characters (minified JSON or JavaScript) was compared with git's version character by character on every frame, which could take seconds each time. The comparison is now bounded in time and made once per change of the line; a long line that differs too much for it keeps its mark in the gutter and is drawn without the inline changes.
- **An open search no longer slows a terminal with a long history.** Every frame went through all the matches in the history and redrew the panel even when nothing had changed; now only the matches in view are looked at, and an unchanged frame is reused.
- **Git in the background no longer stalls the interface on macOS.** Each git command termide ran for its panels copied the whole process first, which in a long session held up everything else, drawing included, for tens of milliseconds at a time and made the interface stutter while a build or an agent kept changing files. Git is now started without the copy.
- **A build's ignored files cost the interface less.** For every file a build wrote, `target/` and other ignored directories included, termide asked the disk whether it was a directory, on the thread that draws the interface. It now asks only when the ignore rules depend on the answer.
- **Reading the battery no longer holds up drawing.** The battery indicator asked the system for the charge every five seconds on the thread that draws the interface, which waited for the answer on a busy machine. It is now read in the background and appears a moment after the start.

## [0.53.0] - 2026-12-20

[0.53.0]: https://github.com/termide/termide/releases/tag/0.53.0

### Added

- **Delegated tasks run where their role is routed.** An agent's `AGENT.md` takes `connection:`, `model:` and `reasoning:`, and `[ai.agents.<name>]` in the configuration sets or overrides them (the only way for an agent a project defines), so an orchestrator on a strong model hands searches to a cheap or local one and reviews to another. Each part comes from the first of `[ai.agents.<name>]`, `AGENT.md`, the connection's **Subagents**, `[ai.subagents]` and the session's connection; a route to a connection that is missing, or to Codex or Gemini CLI, is an error that says so. An agent picked in a panel moves it to its route's connection. `start_session` lists each agent's route and the connections on offer, and may name another `connection`, `model` or `reasoning` for one task: a card asks first — **Start**, **Choose…**, **Remember for role** (saved to `[ai.agents.<name>]`) or **Don't start** — and with no one there (headless, `/loop`, `/goal`) it is refused.
- **The menu bar's menus can be hidden and reordered.** Bookmarks, Commands, Windows and AI are shown or hidden in **Settings → General → Menu bar**, and dragging a title along the bar moves it among the others, Options included (`Esc` during the drag puts it back); the order is saved when you let go. Both are `[menu] items = ["options", "windows", ...]` in `config.toml`: a menu left out is hidden, and without the key nothing changes. Options is never hidden, and Projects stays last, before the project buttons. `Alt+M`/`F9` start on the first menu shown.

### Changed

- **A switch onto a CLI agent during a task can come at the next step.** Picking a CLI agent's connection, or an external agent, while termide's own loop works on a task asked whether to switch after the task or to stop it and switch now. The card now offers **From the next step**, which lets the step under way finish, pauses the run at its end, restarts the session on the new agent and carries the task on there unasked, and **After the current task** as before; stopping the task is left to the stop button. A switch off a CLI agent during its task, which runs its own loop and has no step to stop at, waits for the task's end without asking.

### Fixed

- **A Claude Code session goes on after a restart without safeguard refusals.** A new session was recorded in the log as soon as it opened, but Claude Code keeps a session only once it is sent a request: one opened and left untouched until termide quit could not be resumed, so the next start opened another and retold it the conversation, reasoning included, which Claude models 5 and later refused as an attempt to extract their reasoning (`reasoning_extraction`). A new session is now recorded with its first request, and the retold conversation leaves the reasoning out.
- **A reopened project shows where an agent left work unfinished.** A plain launch reopens the projects of the last run without loading them, so that no agent sends requests in the background, and only a loaded project marked itself for attention: a project whose agent the restart cut off showed no bell until you entered it. It is now marked as soon as it is reopened, until you enter or close it.
- **A size just under a unit shows in that unit.** In the operations panel, the resource indicators and the git status, a size that rounds up to the next unit read as `1024.0KB`; it now reads `1.0MB`, as the file manager already showed it.

## [0.52.2] - 2026-12-17

[0.52.2]: https://github.com/termide/termide/releases/tag/0.52.2

### Added

- **An evaluated value opens like a variable.** An expression evaluated with `e` in the debug panel whose value has members — a struct, a list, an object — is listed under the scopes, named by the expression, and opens to its members as a variable does, until the program resumes. The agent's `debug` answers list such values too.
- **A picture in the agent's chat shows the part in sight.** A picture cut by the panel's edge showed only its placeholder until all of it was scrolled into view; now the rows in sight are drawn, in every graphics mode — Kitty, Sixel, iTerm2 and half blocks.

### Changed

- **A subagent stopped at its step limit is carried on, not lost.** The limit is a check-in now, and a higher one: a hundred model calls instead of fifty (`max_turns` in `AGENT.md` still sets it). The delegating agent reads what the subagent last said and its task's id, and `start_session` with `continue` set to that id carries the task on in the subagent's own session, with all it did, the `prompt` saying what remains; it works again after a later stop and after termide restarted.
- **Agents may pass a hundred messages to one another without you, not ten.** The default of `max_agent_messages` under `[ai]` is now 100, so a session of agents working together asks you less often whether to go on; a value you set stays as it is, and `0` still sets no limit.
- **Building from source needs Rust 1.94.** The manifest said 1.91, but since sqlx 0.9 (0.52.0) cargo refused anything older than 1.94; it now says so, and CI builds with that version on every change so it stays true.

### Fixed

- **A click toggles a checkbox of the agent's question.** Where the agent's question lets you pick several choices, a single click on a choice now checks or unchecks it, as `Space` does; before, a click only selected the row and a double click was needed. **Submit**, typing your own answer and declining still take a double click, so a stray click cannot answer.
- **An agent picked on a CLI connection stays on its CLI agent.** On a connection that drives Claude Code, Codex or Gemini CLI, picking another agent in the panel's Agent chip switched the panel to termide's own runtime, so the picked agent lost the connection's CLI agent. It now runs on it, as an agent the panel opens with does; an agent whose definition names a CLI agent of its own still uses it on other connections.
- **A panel that passed the turn to another agent no longer calls for you.** When another agent's message started a run and the run ended by handing the turn on — a `send_message`, or a `start_session` whose answer comes later — the panel no longer shows the 🔔 attention mark in place of its icon, rings the bell or counts as waiting: the exchange goes on between the agents. A run of theirs that hands nothing on, and every card, failure and question, still calls for you as before.
- **A click in the agent's prompt clears the text selected in the chat.** Text selected with the mouse in the agent panel's chat stayed highlighted after a click in the prompt or after typing, and `Ctrl+C` went on copying it instead of what was selected in the prompt. Now any click in the panel, or typing in the prompt, clears it, as in the editor and the terminal; switching to another panel and back still keeps it.
- **Pictures in the agent's chat show whole and sharp.** A picture drawn in the terminal showed its top row alone, and zooming left the top rows of earlier sizes on screen; every row now reaches the screen. A picture shown larger than its pixels, such as pixel art, is no longer blurred.
- **Codex and Gemini CLI end in the mode you picked last.** Switching the agent panel's mode quickly with `Shift+Tab` could leave Codex with the approval preset of one mode and the collaboration mode of another, such as full access while the panel showed plan mode, since each switch was told on its own. Switches are now told one at a time, each the latest.
- **Parallel tool calls from Gemini stay apart.** Gemini's OpenAI-compatible API sends tool calls without an `index`; when the model asked for several at once, they were glued into one call with a broken name and arguments, and none of them ran. Each call now keeps its own id, name and arguments.
- **An external agent's request with a string id is answered.** JSON-RPC lets an id be a string; an ACP agent that numbered its own requests that way — to read or write a file, or to ask permission — got no answer, as termide took them for notifications, and the agent waited for good. They are now answered under the id they came with.
- **An external agent that fails to start always says why.** When an ACP agent exited during its start, the error could read just "the agent exited" instead of the reason it printed (`Permission denied`, a missing login), depending on which of termide's threads got there first on a busy machine. The reason the agent gave is now the one shown.
- **Messages queued for an external agent that dies go back to the prompt.** When an ACP agent's process ended during its turn, every message typed meanwhile was dropped. Everything still queued, a message the agent was offered and never answered included, now goes back into the prompt box ahead of anything typed there, with a notice, to send again or edit; it stays there when the agent is restarted, which before cleared the prompt box too. Nothing is sent again by itself.
- **Hooks see what really ran, where it ran, and cannot fill memory.** An `after_tool_call` hook now gets the arguments a `before_tool_call` hook rewrote, not the model's original ones, in the agent panel and for the tools termide serves to an external agent alike. A hook's input `cwd` is now the panel's directory, the one its process starts in, before a call as after it. And each of a hook's outputs is kept up to 1 MiB, the rest read and dropped, so a hook that writes without end no longer grows the app's memory until it times out.
- **An agent's exited terminal sessions no longer count against its limit.** A terminal session whose shell had exited went on counting toward `max_terminal_sessions`, so an agent whose shells had ended was refused a new one until it closed them by hand. At the limit, sessions whose shell exited are now closed to make room.
- **A read-only editor takes no edits from the language server.** In an editor opened for viewing, or on a file you may not write, completion, code actions and rename still changed the text, and a rename made elsewhere edited the buffer too. They are now unavailable there, and a rename that would edit a file open read-only is refused before anything changes; hover, go to definition and references still work.
- **Edits from the language server or a plugin keep line breaks and the caret.** A completion, a code action or a plugin's edit whose text broke lines with `\r\n` or a lone `\r` saved a file with Windows line breaks with `\r\r\n` on those lines; their line breaks are now taken as the editor's own, as a paste already was. Such an edit also moved the caret only by the lines it added or removed above it, leaving it off when text changed earlier on its own line; it now follows the text it was at.
- **Every save reaches the language server and the plugins.** A plain `Ctrl+S` never told the server the file was written, only Save As did, so what a server does on save — rust-analyzer's `cargo check`, with the errors it alone finds — waited for another way to save. And Save on the "unsaved changes" prompt wrote the file after the editor was gone, so plugins watching `file/saved` never heard of it. Every save, a plugin's included, is now announced, before the editor closes.
- **A multi-line diagnostic no longer crashes the editor.** A language server's message that holds a line break or a tab, as rust-analyzer's warnings do, made termide panic as soon as it was drawn under its line; such characters now show as blanks.
- **The diagnostics panel agrees with the editor and the pointer.** A diagnostic's `file:line:col`, on screen and copied, counted the language server's UTF-16 units, so after an emoji or a combining accent it named a column past the one the editor's status bar shows; it now counts as the editor does, and `Enter` still jumps to the right place. A click selected the diagnostic one row below the pointer, and clicks on the filter line or the bottom border selected one too; it now selects the row under it, and the list uses the panel's last row, which stayed empty.
- **Reverting a file named like a pattern reverts that file alone.** Git read `*`, `?` and `[` in a file's name as a pattern, so reverting `f*.txt` in the git panel also threw away the changes to `f1.txt`, and staging, unstaging or staging part of it reached the files the pattern matched. Each now names the one file.
- **A local branch named with a slash is switched to.** Checking out `feature/x` in the git panel took it for a remote branch and made a new local branch `x` tracking it, or failed where `x` existed. A local branch is now switched to as it is; a remote one (`origin/x`) is still checked out as a new branch tracking it.
- **The box-drawing git graph follows the real parents.** With `git_log.unicode_graph` on, a commit dated after one of its children came above it, and the graph ran that child's line off and drew the parent as a new root; the log is now read children first, as git's own `--graph` reads it. A commit whose subject held a tab showed only the part before it and threw the graph off from there; the subject now shows whole.
- **The git log's find bar counts each commit it finds once.** A search that took a while to read the history sent its first matches ahead, and the bar counted them twice: `22 found` for 11 commits. Now the count is the number of commits shown.
- **The commit window counts one file as one file.** Its title read "Commit 1 files to …" (in Russian "Коммит 1 файлов"); it now takes the form the count asks for — "1 file", "2 files", and "1 файл", "2 файла", "5 файлов" — in every language that has plural forms.
- **A move to or from a server keeps what it did not transfer.** Downloading a folder from an SMB or NFS server leaves out its symbolic links and special files, yet a move then deleted the whole folder on the server; it now reports what it left out, and the folder stays. Sending a folder to a server mangled file names that are not valid UTF-8, so two could land as one and a move deleted both originals; they are now left out and left in place, and the move says how many stayed.
- **A remote connection waits as long as the timeout setting says.** `connection_timeout_secs` under `[vfs]` only bounded how long the panel showed a connection as opening: FTP, SMB and NFS gave up on their own after 30 seconds and SFTP after 60, so a longer setting never took effect against a slow server. Every remote connection now gets the configured timeout.
- **A terminal's status bar shows the shell's directory.** With a terminal panel focused, the status bar named the directory termide was started in, whatever the terminal was opened in or `cd`'d to, and the disk indicator showed the free space of that directory's disk. Both now follow the shell, as the panel's title does.
- **Scrollback is kept to a million lines.** `scrollback_lines` under `[terminal]` took any number, so a few digits too many let a busy terminal grow until termide ran out of memory. It now stops at 1,000,000, in `config.toml` and in the settings window alike.
- **A paste while a menu is open stays out of the panel beneath.** With a menu bar menu or a submenu open, keys went to the menu but a paste went to the panel under it: into a terminal it was typed at the prompt unseen, into an editor it changed the file. The paste is now dropped while a menu is open, as a key that has nothing to do there is.
- **Resizing a panel no longer crashes with a wide minimum.** With `min_panel_width` set above 300, `Alt+=` and `Alt+-` crashed termide. A group is now resized between that width, kept within the screen, and the screen's width, no longer held to 300 columns on a wide screen.
- **The menu bar clock keeps time whatever the resource interval.** The clock moved on only when the CPU, RAM and network indicators were sampled, so with `resource_monitor_interval` set to a minute it could show the previous minute for almost a minute more. It is now checked every second on its own. And `resource_monitor_interval = 0` in `config.toml`, which sampled the system on every pass of the event loop, is now taken as `100`, the least the settings window accepts.
- **The journal keeps showing new entries.** Once a session had logged a thousand entries, the journal panel stopped taking new ones until a level was toggled. It now follows every new entry.
- **Search in a Markdown or HTML preview finds a phrase the wrap cuts.** `Ctrl+F` looked in each screen row on its own, so a phrase wrapped onto the next row was not found and the match count changed with the panel's width. A paragraph is now searched as one text, and a match that spans two rows is highlighted on both.
- **`Ctrl+C` in the table viewer says what it copied.** Copying the cell under the cursor with `Ctrl+C` or the Copy action put it on the clipboard without a word, while `y` showed that the cell was copied. Both now copy the same way and show the same message.
- **A theme colour written in hex is that colour.** In a theme file, `"#0078d7"` or `"#e33"` was not read as a colour and silently turned white. Hex colours, `#rrggbb` and the short `#rgb`, now work alongside the names and `{ rgb = [...] }`, and a name that is no colour still falls back to white but is logged with the key it was under.
- **A debug adapter asking for a child session says why it stalls.** An adapter that debugs each target in a child session of its own (the DAP `startDebugging` request, as vscode-js-debug does) is refused with a reason that names it, and the debug panel's output says so, instead of the session waiting silently. Such adapters are not supported; the debugging documentation says so.

### Performance

- **A search in a long page no longer slows the viewer.** The Markdown and web page viewer went through every match of the search for each line it drew, on every frame, so a common word searched in a long document made scrolling lag. It now finds each line's matches directly.
- **Logging keeps the log file open.** Every line of the log opened the file, wrote to it and closed it again while every other thread that logged waited, which a busy language server or agent run made felt. The file now stays open; a log file deleted or moved away is still made again within a second, and a full one is still set aside as `<name>.1`.

## [0.52.1] - 2026-12-10

[0.52.1]: https://github.com/termide/termide/releases/tag/0.52.1

### Changed

- **Models show their names.** The agent's model pickers and the connection settings list a model by the name its endpoint or agent gives it alone — Anthropic's `Claude Opus 5` (from the `display_name` the API now gives), OpenRouter's `Anthropic: Claude Sonnet 5`, an ACP agent's `Opus` — rather than beside its id; a model without a name shows its id, and models that share a name add their ids, `Opus · opus[1m]`. The status bar's Model chip shows the name too once the model list has been fetched. Only the id is saved and sent.
- **The default agent works in fewer steps.** The system prompt now tells it not to look up the same fact twice, to script work that repeats across many files instead of doing it one by one, to verify a change once with the one check that covers it, and to stop when the requirement is met rather than polishing what already passed. It also writes in one language with even style, keeping another language only for a quoted term, command, code, or name. On Terminal-Bench this lifts the default-prompt pass rate across local models — Flash-Next 52.8% to 60.7%, Qwen4 59.6% to 65.2%, Qwen3.6 39.3% to 42.7% — mostly by finishing inside the time budget instead of timing out.
- **A connection's page names the model of its reviewer and subagents, and says what the default is.** **Subagent model** and **Reviewer model** join **Subagents** and **Auto mode reviewer** on a connection's settings page, so the model no longer has to be written in the file. Left empty, both fields show the AI tab's default they fall back to, model included — `(default cloud · haiku)` — instead of a bare connection name, and on the AI tab they read **Default subagents** and **Default auto mode reviewer**. What a connection names takes the place of the default whole; a model typed while the page shows the default goes with the default's connection, and the **(default …)** entry of the dropdown clears both. A connection can now pick itself to run its subagents.

### Fixed

- **A bash `PROMPT_COMMAND` ending in `;` no longer breaks the terminal's prompt.** termide joined its prompt hooks to the user's with `;`, so a `PROMPT_COMMAND` that already ended in one — as pyenv-virtualenv leaves it — printed a bash syntax error before every prompt. The hooks are now joined with newlines.
- **Deleting a folder over FTP removes its contents.** FTP has no recursive delete, so a non-empty folder on an FTP or FTPS server failed to delete; termide now walks it and removes its files and subfolders first. A link to a folder is removed as a link, its target kept.
- **FTPS trusts the system's certificates.** An FTPS connection now verifies the server against the system trust store as well as the bundled Mozilla roots, as termide's HTTP clients already did, so a server with a corporate or self-signed certificate the machine trusts connects instead of failing the TLS upgrade.
- **Previews pick up files changed by a git pull or a missed watch event.** The Markdown, HTML, Mermaid and CSV viewers now re-read their file when the app refreshes its panels — after a git pull, push or fetch, and when the file watcher may have missed changes — keeping the cursor and the scroll position; until now only `Ctrl+R` showed the new content. An unchanged file is left as it is, selection included.

### Security

- Updated `p521` to 0.14.1 and `ecdsa` to 0.17.1, clearing RUSTSEC-2026-0662: their deterministic signing of a prehash of 66 bytes or more could reuse a nonce and leak a P-521 key. termide signs with a P-521 SSH key only through SSH's SHA-512 digest, 64 bytes, which never took that path; the update clears the audit.

## [0.52.0] - 2026-12-09

[0.52.0]: https://github.com/termide/termide/releases/tag/0.52.0

### Added

- **The card after a limit offers another connection.** A run stopped by a rate or usage limit, an outage or a rejected key shows **Another connection…** on its card when there is one to go to: the list opens over the card, and the connection picked takes the request at once. `Esc` on the list leaves the card as it was.
- **A switch that loses the prompt cache asks first.** Once a conversation has begun, picking another model, connection or agent — the agent's own model too — shows a card first: the prompt cache is lost, and over its **Switch** and **Cancel** buttons it says how many tokens the next request sends again. **Cancel** or `Esc` keeps what you have. A reasoning level, or anything picked before the first request, still switches at once.
- **A Claude Code, Codex or Gemini CLI connection can set its reasoning level.** **Reasoning level**, under **Model** on the connection's settings page, lists the levels the chosen model offers; each new session starts at the one picked instead of the agent's default. **Default — the agent's choice** leaves the agent's own, a model changed to one without the level resets it, and a resumed session keeps the level picked in it.

### Changed

- **A switch during a run takes over from the next step.** Picking a model, a reasoning level, a connection or an agent while the agent works no longer waits for the task or is refused with "agent is busy": the call in progress finishes where it started, and the next step runs on what you picked — a connection on its model, with the conversation as it stands (the way past a subscription limit), an agent on its prompt and tools, with its model and mode when it names them. Until then the chip shows the new value after an arrow (`→ cloud`), and the notice says `— from the next step`. A paused run, or one whose delegated tasks still run in the background, no longer holds the switch back. A switch onto or off a CLI agent, which restarts the session, asks when instead: **After the current task** marks the chip and switches once the run is over, **Stop the task and switch now** stops it first.
- **A switched-off tool can come back in the same session.** A tool, skill or MCP tool that already left the context can be ticked again in the tools list: it is marked *back at the next compaction or switch* and returns at the next compaction or the next switch of model, agent or connection, where the prompt cache is lost anyway. Before, it came back only in a new session. An external agent still keeps it out until a new session.
- **The status bar names work in progress.** A commit, a stash action, staging, a branch switch or working out a debug launch now shows `✻ Committing… 3s` flush right in the status bar while it runs — after 150 ms, with a clock after a second and `+N` for more work beside it — instead of nothing at all. A branch checkout and staging from the git status panel's keys and buttons, and working out a debug launch (`cargo metadata`, looking for `lldb-dap`), no longer freeze the interface while they run; a second press meanwhile is dropped. Quitting while plugins run and unlocking or creating the password vault show `✻ Stopping plugins…` or `✻ Opening the vault…` the same way.
- **The database viewer edits and filters where you are.** `Enter` on a cell opens its editor with the value selected, so typing replaces it as in a spreadsheet; an arrow, `Home` or `End` keeps it to edit. `Ctrl+F` opens the filter dialog in the value of the current column, so a filter is typed at once, and a filtered column carries a `▽` in its header beside the sort arrow. The row dialog (`Space`) starts on the current column's field, or on the first one that can be edited when that is part of the primary key.

### Fixed

#### Agent

- **A question stays on screen while other calls finish.** When the agent ran several calls at once — tasks handed to delegates, or Claude Code's calls on termide's tools — and one of them asked you something, any other call finishing took the question's card down, and the asking call was told you had dismissed it. The card now stays until you answer it, and comes down only when the call that asked is stopped. A command, goal or loop offered while another card is up now waits its turn instead of being turned down.
- **A pause outlives a switch onto or off a CLI agent.** Picking a Claude Code, Codex or Gemini CLI connection (or an agent run by one) while a run was paused restarts the session, and the restart gave the paused run up: the pause line stopped, `/continue` had nothing to resume, and a goal or loop it belonged to ended. The pause now stands where it was, still counting, with its goal or loop, and `/continue` carries the run on with the new agent. A pause's line also goes on counting past a notice written during it, such as a switch of model.
- **A panel runs on the model and connection its session's log recorded.** A panel reopened after its connection's model changed, a fork an agent opened in a panel, and a panel following a delegated `start_session` task — while it runs or once it ended — were built on today's model of the connection (a local endpoint's newest, while the conversation was another model's) or on the connection new panels start on, so the status bar named a connection and a model the run was not on, and a followed task's session was taken over on that connection once it ended. They now take the connection, the model and the window the log recorded; the connection's own model is what a session that recorded none gets.
- **What you switch off leaves the context at a compaction in the middle of a run.** An unchecked tool or skill was meant to leave the model's context where the prompt cache is lost anyway — a compaction, a switch to another model — but during a run it waited for the run to end, by when the cache was warm again. The agent now takes the trimmed prompt and tools at that very step.
- **A switch that cannot be made says so before the list, in your language.** The Agent and Connection chips of an external agent with tasks still running in the background now say why at once instead of opening a list whose every pick would be refused. The reasons the agent gives for refusing — busy, stopped, not available for an external agent — are no longer left in English.
- **The sign-in card says what to sign in to.** It always told you to run Claude Code's `claude /login`. Now the built-in agent's card points to the connection's API key, in the settings or its variable; a Codex or Gemini CLI connection's names that agent's own sign-in command; another external agent's asks you to sign in to its account.
- **The agent's edit results carry rustc's errors in Rust projects.** After an `edit` or `write`, the check of the file answered as soon as the language server's reports paused, which with rust-analyzer was its own quick pass, often empty, before the `cargo check` it runs on save had reported rustc's errors. It now waits while the server has work in progress, within the same 5 seconds.

#### Files and editor

- **A file that is not valid UTF-8 opens instead of failing.** A build log with raw compressed bytes in it, or a file in another encoding, used to fail with a bare "Failed to read file", locally and over SFTP alike. The editor now opens it read-only with each invalid byte sequence shown as `�`, and keeps it read-only, since a save would destroy those bytes; `F4` on such a local file opens the hex editor. A file that still cannot be opened says why.
- **Moving a selection to the trash plays one sound.** `Delete` hands the whole selection to the system trash in one call, so on macOS the Finder plays its trash sound once rather than once per file. A selection naming a file that is gone fails before any is moved.

#### Database

- **The database viewer's status line stays, and says when an edit is saved.** The rows shown, the total, the sort and the filters no longer give way to the bare panel title after a filter or a table switch, and `✓ Saved` now shows after an edit until the next key; it used to be overwritten before it was drawn.

### Security

- **The database panel is on sqlx 0.9, past the RSA advisory.** The MySQL driver pulled in rsa 0.9, whose RSA decryption leaks the private key through timing (CVE-2023-49092, GHSA-c38w-74pg-36hr). Termide never reached that path — it only ever *encrypted* with the library, sealing a password with the server's public key at a MySQL login — but the version sat in the build and in every release's dependency list. sqlx 0.9 builds on rsa 0.10, with MySQL's RSA login moved behind an explicit feature, and the SFTP client's SSH library moves from a pre-release of rsa 0.10 to its stable 0.10.0, so no flagged version is left in the tree.
- **A database of another page size no longer leaks memory into the view.** The bundled SQLite before 3.54 could return stale page-cache pages when it opened a database alongside a `-wal` file written with a different page size, so a crafted pair from a less trusted source could show bytes of termide's own memory in query results (RUSTSEC-2026-0459). The database panel opens any file you pick, so the path was reachable; nothing was ever written back. sqlx 0.9 now allows a current `libsqlite3-sys`, and the bundle is on SQLite 3.54.1.

### Performance

- **A slow or dead server no longer freezes termide.** Opening a remote file used to hang the screen until the server told its modification time, before the download even began; the download now starts at once and the time is read alongside it. Saving a remote file used to hang the screen while termide asked the server whether someone else had changed the file; the editor now shows its upload spinner at once and asks in the background, and a second `Ctrl+S` meanwhile joins the save already under way. Copying or moving to a server used to hang the screen while termide looked up whether the destination was a folder and whether the name was taken; the lookup now runs in the background, and the remote panel's title shows a spinner with "Resolving destination..." until the server answers. A cancelled upload's partial file is also deleted in the background. Closing, reconnecting or leaving an FTP panel used to hang the whole screen while a transfer was still running or the server had stopped answering; the connection now closes in the background. FTP connections also give up after the connection timeout instead of waiting on a mute server for good, for the connection itself and every read and write on it.
- **The editor no longer waits for git.** Opening a file used to read its committed and staged versions from git and diff them before the editor appeared, and every pause in typing diffed the whole text again before the next key was taken: in a large file or a slow repository both froze the window. Both now run in the background — the change markers in the gutter appear a moment after the file does, and typing never waits for them. A diff that would run very long settles for a coarser result instead of keeping a core busy.
- **Git actions no longer freeze the screen.** Staging, unstaging or discarding a hunk, a line or a file in the diff panel, staging, unstaging or reverting the change under the cursor in the editor, bringing a discard back, and keeping or rejecting an agent's change in its review each ran two to four git commands before the next key was taken; in a large or slow repository the window hung meanwhile. They now run in the background and the status bar names them while they last (`✻ Discarding…`); another such key pressed meanwhile is ignored, and the diff reloads when the action lands. The git log's commit info reads the commit (three git commands) in the background too and opens once it is read, unless you moved to another commit meanwhile; opening a commit in the browser works out its address the same way. The git status panel's file properties no longer read the whole file into memory to count its lines: the file is read in the background a block at a time, and past 32 MB only its size is shown. The file manager's file info (`F12`) opens at once: its git lines read `…` until git status answers in the background — on a large repository's root that took seconds — and the git buttons join them for a file with changes. On Windows its OK button is now Close, as elsewhere.
- **Images open without freezing the window.** A large photo was decoded before its panel appeared, and every redraw of the whole-image view resampled it at full size. The image now decodes in the background while the panel shows a spinner, and a large one also gets a copy scaled down to 4096 pixels that the fitted view is drawn from; zooming in still shows the full resolution.
- **Searching a long line keeps up with typing.** The find bar searches again on every key, and each match on a line counted the characters from the start of that line, so a long line with many matches — minified code, a log, a data file — took longer the more it matched, up to seconds a key. Each line is now walked once for all its matches.
- **Replace all is one change.** Replacing every match used to delete and insert each match on its own — each time looking its line up again, compiling a regular expression again, and telling the language server and the syntax highlighter — so thousands of matches froze the editor. The text from the first match to the last is now rebuilt and put in place at once: one change for the language server, one undo step as before. A match overlapping the one before it (`aa` in `aaa`) is no longer replaced inside the replacement of the first.
- **Replacing in file contents no longer freezes the screen.** Replace in the file manager's content search (`Ctrl+Shift+H`) used to rewrite every selected file before the interface answered again. It now runs in the background with `✻ Replacing…` in the status bar, a window reports the outcome, and a second replace started meanwhile is refused with a note.
- **Path prompts keep up with typing.** The suggestions of the Open… and go-to-path prompts, and the folder tree under copy, move and Save As destinations, read the folder again on every key and looked up each entry on its own; on a large or network folder every keystroke stalled. The suggestions now read a folder once per prompt, in the background, and the folder tree filters its last reading of the folder; neither looks entries up one by one.
- **The resource windows no longer freeze the screen.** Opening the network, CPU/RAM or disks window — or refreshing it while open — used to walk every process, socket or mount on the spot, which takes a noticeable moment on a busy machine. The figures are now gathered in the background: a window opened before the first reading shows a loading line and fills in when it lands, and later refreshes keep the last figures on screen until new ones are ready.
- **A fresh agent panel no longer waits for its list of sessions.** The banner's list of this directory's sessions, and the F6 session switcher, used to read every session log before the panel could draw, which took seconds in a directory with many long sessions. The list is now read in the background: the banner appears at once, with a `Loading sessions…` line when reading takes a moment.
- **On Windows, closing a terminal and opening the shell menu no longer wait.** Closing a terminal panel ran `taskkill` and waited for the shell on the interface thread; it now does so in the background, as on Linux and macOS. The list of shells (Git Bash, PowerShell, WSL distributions…) is found once at startup in the background instead of each time the shell menu opens.


## [0.51.0] - 2026-11-30

[0.51.0]: https://github.com/termide/termide/releases/tag/0.51.0

### Added

- **The agent keeps a checklist above the input.** The steps of the work at hand head the state strip, titled `Checklist 2/5` on its rule, a row per step: `✓` done, `▸` in progress, `○` still to do, a long list folded around the step at hand, a dashed rule closing it off from the goal, subagents and terminals below. termide's own agent and Claude Code on termide's tools keep it with the new `checklist` tool, which writes the whole list at each call and needs no permission; while a step is left, the agent is reminded of the list at each request. Codex and other ACP agents show the plan they report, which termide used to drop. A finished checklist stays, every step checked, until your next request; a reopened session shows it as it stood.
- **An agent hands work to a fork out of sight, or to a fresh agent in a panel.** `start_session` (see Changed) with `context` `fork` runs a copy of the agent's session out of sight, as a delegate does, on the session's own model, compacted on its `focus` first when given: the agent waits for its answer, or with `reply` `later` goes on and reads it as a message once it comes. With `show` `panel`, a fresh agent or a fork runs in an agent panel of its own beside the others, without taking the focus, and stays there for you to go on with; a fresh agent's answer still comes back to the agent that started it unless `reply` is `none`. A background fork is followed, paused, stopped and carried on as any delegate, from its row above the input and with `jobs`; a session on an external agent or a CLI connection still forks into a panel only. See [Starting sessions](doc/en/agent.md#starting-sessions).
- **`termide --prompt` runs Claude Code, Codex and Gemini CLI.** On a CLI-agent connection, or with an agent whose `AGENT.md` names a `command`, a headless run now drives that agent over ACP as a panel does, served termide's prompt and tools, and reports it the same way, `--output stream-json` included. It used to refuse such an agent.
- **A picture in the agent chat opens in the image panel.** A second click on a picture in the picked block opens it in the image panel, and `Alt`+click opens it at once in the system's image viewer, as in the file manager. With the block picked, `o` opens its first picture in the image panel instead of the call's text, and `O` opens it outside; `O` also opens a page the agent wrote outside. A picture `read` returned from a file opens as that file; a pasted one, or one sent by an MCP tool or an external agent, is written first to a file of its own in your private temp folder (`termide-<uid>/pictures/`), named by the image format its bytes are in — never by the type the agent claimed, so what is not a picture never opens as a page or a script.
- **`Ctrl+F` filters the git log.** A find bar at the bottom of the git log keeps only the commits whose message (subject or body), author or hash holds the text typed, with toggles for case, regular expressions and the paths of the files a commit changes. The search reads the history as the log does, as far as the view needs, so the first matches show at once even in a history of tens of thousands of commits, and the bar counts what it found and how far it got. `Esc` shows the whole history again on the commit selected among the found ones. It is `search` under `[git_log.keybindings]`.
- **`Ctrl+O` folds everything in the git diff and git status panels.** As in the agent panel, the key folds every file of the git diff panel, or every folder of git status at every depth, when any is open, and unfolds them all when none is; files and folders a later refresh brings follow suit. It is `toggle_folds` under `[git_diff.keybindings]` and `[git_status.keybindings]`. A file folded by hand in the git diff panel now stays folded across refreshes instead of passing its fold to whichever file took its place in the list.
- **Commands set environment variables.** A command in `commands.toml` takes `env = { RUST_LOG = "debug" }`, its values holding placeholders, for its build, its debugger and the program — the way to give a program under a debug adapter its environment, since no shell reads that command line. A project command's `env` is part of what its approval covers. Launches through a debug adapter now also get the directory's `direnv` environment, as background and report commands do.
- **Breakpoints the debugger could not set are shown.** While a debug session runs, a breakpoint the adapter could not set — in code not loaded yet, or on a line without code — is drawn as a dimmed `○`, and turns into `●` when the adapter reports it set. The agent's `debug` tool lists such breakpoints with the adapter's reason, and those moved to another line.
- **SFTP follows `PreferredAuthentications` and `IdentityAgent`, and asks for a key's passphrase.** The SSH configuration now chooses how SFTP logs in: `PreferredAuthentications` leaves out keys or the password (a host without `password` reports a refused login instead of asking for one), and `IdentityAgent` picks the agent's socket or turns the agent off. An encrypted key the agent does not hold asks for its passphrase, from the password vault or the user, and the vault keeps it under the key's path for every server it opens.
- **Plugins learn the interface's language, and the Perforce plugin speaks it.** `initialize` carries `locale`, the language of termide's interface, and a change of language starts the plugins afresh. The built-in Perforce plugin's commands, questions, panel and status bar texts follow it in all 15 languages.
- **One-line installer for Windows.** `irm https://raw.githubusercontent.com/termide/termide/main/install.ps1 | iex` downloads the latest release, installs to `%LOCALAPPDATA%\Programs\termide` and adds it to PATH — no admin rights needed. On ARM64 Windows 11 the x64 build runs under emulation. It verifies the download against the release's `.sha256` file and installs nothing when that file is missing or does not match. The Windows build now carries the Visual C++ runtime inside `termide.exe`, so it starts on a fresh Windows, where it used to exit at once without a word for want of `VCRUNTIME140.dll`.

### Changed

- **One tool starts every session an agent hands work to.** `task` and `fork` are replaced by `start_session`, which says on three axes what the new session is: what it knows (`context`: `none`, the prompt alone, or `fork`, a copy of this conversation), whether its answer comes back (`reply`: `wait`, `later` or `none`) and where you see it (`show`: `background` or `panel`). `agents` is renamed `sessions`. Combinations that do not hold together — a call waiting on a panel, a fork in a panel that reports back, `focus` on a fresh session — are refused with what to change. A message to a session and a delegate's answer go through one path, to the panel the session is open in or else its log. **The old names are unknown tools now:** rename `task` and `fork` to `start_session`, and `agents` to `sessions`, in an agent's `tools` list and in permission rules (`[ai.permissions.task]` rules become `[ai.permissions.start_session]` ones, a fork's rule reading `"fork: *"`). Their texts in `ai/tools/` are deleted on the next start unless you edited them, as is `bash.md`, left from before `bash` became `shell`; termide removes only the shipped files it knows it dropped. Session logs that used the old tools still show and carry on as before. See [Starting sessions](doc/en/agent.md#starting-sessions).
- **A lasting permission picks how far its rule reaches.** "Allow for this session" and "Allow always" on a file or a single command no longer record only that exact path or command: a second step lists the file, up to three of its folders and the whole project (`./**`), or the command, its subcommand (`cargo build *`) or its program (`ls *`), with the folder or the broader command preselected. `edit` rules now cover `write` as well, so a folder allowed for edits takes new files too; an old `[ai.permissions.write]` table still counts.
- **"Allow always" for a command line of routine parts.** A line such as `cargo fmt && cargo clippy -p x` is now offered "Allow always", recording a rule for each part as "for this session" does. It is still withheld when any part destroys what it touches or runs some other program.
- **Asking what is installed no longer asks.** `printf` (without `-v`), `command -v`, `type`, `rustup show` and its `list` subcommands, `go version` and a bare `--version` of common tools (`node`, `python3`, `npm`, `uv`, `git`, …) are look-only commands that run without a card. `cargo --version` and `rustc --version` still ask: rustup runs the toolchain a project names. `cargo add` and `cargo remove`, which only edit the manifest, are no longer treated as destructive, so their card offers "Allow always".
- **The repository's other worktrees count as the project.** Working in a git worktree, the agent reads and changes files in the main checkout and in sibling worktrees without being asked as if it stepped outside the project; each worktree is taken only when it and the repository point at each other.
- **A fork of an external agent's session branches off the agent's own session.** When the agent can branch its sessions (ACP `session/fork`; Claude Code can), the copy made by `F5`, `/fork` or the agent's fork into a panel takes up a branch of the source's agent session instead of a new session told the whole conversation, so the copy starts on what the agent already has cached rather than paying for the conversation again. A focus goes to the agent's own `/compact <focus>` once it has started. A copy that cannot branch keeps the old way, now without the "not available for an external agent" notice it used to show for a focus.
- **Hooks understand Claude Code's hook fields.** Besides its own keys, a hook's input now carries `hook_event_name`, `tool_name`, `tool_input`, `tool_use_id` and, after a call, `tool_response`, and its answer may use `hookSpecificOutput` with `permissionDecision` (`allow`, `deny`, `ask`, `defer`), `permissionDecisionReason`, `updatedInput` or `updatedToolOutput`, the legacy `"approve"`, and after a call `decision: "block"` with a `reason`. Existing hooks work as before.
- **Linked project commands run in their repository.** When a project's `.termide/commands.toml` (or its whole `.termide`) is a link to another folder's, as in a project over several repositories that takes one repository's commands, a project command with `cwd = "project"` — a debug command included — runs in the folder that holds the real file's `.termide` rather than in the project root, so its relative paths resolve as written.
- **The Commands menu lists groups first, alphabetically by label.** In each part of the menu, project and global, groups now come before single commands, as folders before files; commands are sorted by the label the menu shows rather than by their identifier, and both ignore case. With emoji icons on, a group shows 📂, as bookmark groups do.
- **Options sits just before Projects.** The menu bar now reads Bookmarks, Commands, Windows, AI, Options, Projects: the menu of settings, themes, help and quit is on the right of the titles, next to the projects, where the eye looks for it.

### Fixed

#### Agent

- **A connection switch the agent panel refuses no longer leaves it half switched.** With a task still running in the background, switching the connection was refused with a notice, yet the status bar already showed the new connection and its model while the old agent kept answering. The switch, and an agent switch onto or off a CLI agent, now changes nothing when it is refused; a settings edit to the connection waits for the background tasks as it waits for a run.
- **Permission checks read commands as the shell does.** `find` with a dotfile pattern (`find . -name '.env*'`) no longer asks as a read outside the project, since only its starting points and the files its `-newer`-like tests name are judged as paths; a rule for `make *` now covers `(make)` and `(cd src && make)` in a subshell.
- **An external agent's calls say who decided them.** A call Claude Code, Codex or Gemini CLI asked permission for, and a Claude Code call of termide's own tools, now keep in the session log whether the rules, the reviewer or you let it run, as the built-in agent's calls do; an unfolded call shows the line (`✓ you allowed it for this session`).
- **Claude Code's calls of termide's tools show as those tools again.** Since claude-agent-acp 0.109.1 titles such a call `termide: recall` rather than `mcp__termide__recall`, the block showed that English title in place of the tool's own headline; termide now reads the tool's name from the call's metadata.
- **A message Claude Code or Codex already holds shows as sent.** A message typed while Claude Code or Codex works is offered to its running turn at once, yet its row in the state strip still read `› Queued` with a `✕` that did nothing. The row now reads `› Sent`, without a `✕`, until the message shows in the conversation; messages still waiting keep their `✕`.
- **Claude Code sessions follow a moved project.** Moving a project, or pointing one whose directory was moved outside Termide at its new place, left Claude Code's sessions behind under the old path, so a Claude Code panel could not resume its session. Claude Code's sessions and memory of the directory and of those inside it (in `~/.claude/projects`, or `CLAUDE_CONFIG_DIR`) now move along, and the panel resumes its session at the new path. An agent panel whose session was never used is no longer saved with a log that goes when it closes.
- **Deleting a project keeps the agent sessions open in a panel.** Deleting a project with its sessions deleted every session log of its directory, also those open in an agent panel of another project or another instance, whose conversation was then lost once it closed. Those sessions now stay, as when deleting a directory's sessions from **AI → Sessions**, and the status line says how many stayed.
- **Sessions replay and resume as they ran.** A reopened compacted session no longer compacts again at once on the usage measured before the compaction; a retried failure stays out of a reopened session's context, where it was sent again and could leave a compaction starting at a tool result without its call; a message sent to steer the run in the step a `/pause` stopped after stays queued for `/continue` instead of being lost; and the `/goal` judge and the handoff brief work after a pause or a stop between tool calls, which left calls without results the provider rejected.
- **A blank or empty reply no longer breaks the next request.** A reply of whitespace only went back to Anthropic as a text block, and an empty one to OpenAI-compatible servers as an assistant message with no content and no calls; both are rejected. Such text and such messages are now left out of the request.
- **A clean context keeps only the results of the calls it keeps.** Carrying a plan out from a clean context matched tool results to calls by id across the whole conversation, and a server that sends no ids numbers its calls anew in every reply: a command's result could survive under a question's id. Each result now goes with the nearest call before it.
- **Reasoning sent under both names shows once.** vllm-mlx sends each piece of reasoning as both `reasoning_content` and `reasoning`, and the thinking showed twice in the transcript and went back to the server twice. The first non-empty of the two is now taken.
- **A connection's provider is recognised however it is spelled.** `provider = "Claude_Code"` or a name with stray spaces was matched as written in some places and lowercased in others, so such a connection ran as a placeholder model API with no CLI agent behind it. The name is now read trimmed and lowercased once.
- **An absurd Retry-After no longer breaks the wait for a limit.** A provider's `Retry-After`, or a reset span in its error text, large enough to run past the clock overflowed the reset time. The wait taken from a server is now held to eight days, past any weekly limit.
- **The agent's edits keep indentation and line endings.** When an edit matched only ignoring indentation, a new line indented less than the first one was put at the first line's indentation, moving, say, a Python `return` into the block above it; it now keeps its depth relative to the first. In a file mixing CRLF and LF, `edit` no longer rewrites every line with CRLF: lines it does not touch keep their own ending, and the lines it writes take the ending of the lines they replace or follow.
- **Long output on one line keeps both ends.** Command and terminal output was cut only at line breaks, so output with none near the cut, such as minified JSON or a progress bar, came back empty with "0 lines omitted". A line too long to cut around is now cut inside, and the note says how many bytes went.
- **`fetch` reads real-world pages.** A page in windows-1251, Shift_JIS or latin-1 is decoded in its own charset (the `Content-Type` header, then `<meta charset>`, then a byte-order mark) instead of as replacement characters. A page whose `<head>` has no end tag is no longer dropped whole, `<script>` and `<style>` are read as text and skipped, and table cells close as browsers close them, keeping their links. A page of one line longer than the output budget, such as minified HTML or JSON, shows its start instead of nothing, and a link around a block element followed by non-ASCII text no longer crashes the conversion (also in the HTML preview's Save As Markdown).
- **`recall` opens a session it found in the panel's directory.** When the agent panel's directory is outside the project, `recall` searched that directory's sessions too but could not open one of them; it now opens the session where it was found.
- **fish 4's own prompt marks no longer confuse the agent's shell sessions.** Under load, fish 4's mark could arrive after the agent had typed, and a line left open, or a program the agent started, then read as the shell back at its prompt. Only the session's own marks count now.
- **Reference links resolve while an answer streams.** A `[text][ref]` link and its `[ref]: url` definition in different blocks of a streaming answer were rendered apart and the link showed as plain brackets; an answer with a reference definition now renders as a whole.

#### MCP, hooks and the processes termide starts

- **An MCP server cannot hold the agent.** A stdio server that stopped reading its input could block a request, and every later one, past any timeout; a remote server streaming its answer could keep a cancelled tool call waiting; a server whose tool list paged in a circle was read forever. Requests now always end at a cancel or their timeout, and the server is then sent `notifications/cancelled`; the tool list stops at a cursor it has seen and after 100 pages.
- **A stopped MCP server shows as stopped.** A local MCP server that exited still showed as connected in `/mcp`, and each call to its tools waited out the whole timeout. It now shows as failed with a hint, its calls fail at once, and `/mcp reload` starts it again. A tool list change announced while the server was still connecting is no longer lost.
- **An HTTP MCP server that drops its session is reconnected.** When a Streamable HTTP server forgot the session, after a restart or an expiry, every later call failed with 404 until `/mcp reload`. The agent now opens a new session and repeats the call once. An endless answer is cut at the size cap instead of being read in full first.
- **Termide's MCP server agrees only to a protocol version it speaks.** It echoed back whatever version a client asked for in `initialize`; it now answers with the requested version when it supports it, and with its newest one otherwise.
- **Closing something ends what it started.** A hook that started a background job holding its output open no longer holds the tool call until that job ends: hooks run in a process group of their own, killed a moment after the hook exits or at its timeout. Closing an ACP agent's panel, or a stdio MCP server started through a launcher such as `npx`, closes its input, gives it a second to exit, then ends its whole process group, without holding up the panel. A language server whose `initialize` failed is killed, and ending a debug session ends the adapter and the program it launched.

#### Editor

- **Editing acts on whole characters.** Backspace and Delete removed one code point of a flag, an emoji with a skin tone or a letter with a combining accent, leaving half of it behind; they now remove the whole character, and undo, Copy, Cut, double- and triple-click selection, the bracket-pair Backspace, smart indent and the completion prefix are no longer off after such characters. Single-line fields (rename, find, path…) and multi-line ones (the agent prompt, the commit message, plugin dialogs) draw, wrap, move, select and delete by whole letter too, so a name spelled with a combining accent, as macOS file names are, no longer shows a blank cell or takes two Backspaces. Pasting text that ends in a line break leaves the cursor at the start of the next line.
- **Language server edits and jumps land where the server means.** Rename and code-action edits to files that are not open counted columns in code points instead of UTF-16 units; paths with spaces or non-ASCII names in a server's URIs were not decoded; an edit that failed halfway left earlier files written and later ones not; and an edit sent as a list of document changes was ignored. Files are now all read and edited before any is written, each atomically; document changes are applied, and an edit that asks to create, rename or delete files is refused whole. Go to definition, references, the diagnostics panel and the outline also land on the right column after an emoji, accent or CJK text.
- **Only real line breaks split lines.** A form feed, vertical tab, NEL or Unicode line/paragraph separator started a new line in the editor but not for git or language servers, so line numbers and diagnostics after one were off by a line. Lines now break only at LF, CRLF and a lone CR.
- **Regex search and replace keep line breaks.** Replace all of `\s+$` with nothing joined the whole file into one line, and `foo$` matched only on the last line. Lines are now matched without their line break; Replace after a replacement that adds or removes lines goes to the next real match, and a regex match is highlighted over its own length.
- **Undo takes back one command at a time and drops the selection.** Indent, outdent, toggle comment, Replace all and a language server's edit to an open file were undone line by line or edit by edit; each is now one undo step. Undo and redo also kept the old selection, so the next key typed deleted whatever text had moved under it.
- **A git fetch, pull or push keeps unsaved edits.** When one finished, every open editor reread its file from disk and lost its unsaved changes and its undo history; opening the git status panel was enough, since it fetches on its own. An editor now treats it as any change on disk: a buffer without unsaved work follows the file, and one with unsaved work keeps it and shows the conflict.
- **Saving checks the file on disk first.** A save relied on the file watcher alone, so a save right after a formatter, `git checkout` or another program wrote the file overwrote that write unseen. A save now looks at the file itself, and any other modification time or size refuses it as a change on disk. When the watcher reports an error, or dropped changes, the panels look at their files again.
- **Save As asks before replacing a file.** Saving the editor under the name of another existing file, or exporting a viewer's content (a diagram's source, a web page, a chat) onto one, overwrote it silently. It now asks first, and an export is written atomically.
- **Saving a file opened from a server asks before overwriting a newer one, and a failed upload stays unsaved.** When the file changed on the server since it was opened or last saved, the editor asks whether to overwrite it. When the upload fails or is cancelled, the buffer is marked unsaved again rather than looking saved and closing without a question.
- **Unsaved buffers keep backups of their own.** Two new buffers saved with the layout in the same millisecond got the same backup file, and when a newer backup could not be written the older one was deleted. Each backup now has a name of its own, and an older one stays until a newer one is written.
- **Reloading keeps the 50 MB limit.** A file that grew past the editor's size limit while open was loaded whole when reloaded; the buffer now keeps its text and the reload says the file is too large.
- **Replace in files says which files it could not change.** A file that could not be read or written was skipped without a word, and one cut off mid-write was left truncated. Each file is now replaced whole or not at all, and the summary names what it left unchanged and why.
- **Code intelligence keeps up with the text.** A language server's incomplete completion list is asked again as you type; a server shutting down no longer goes back to indexing on a progress report; an outline expanded again shows the edits made while it was collapsed; and with a keyword highlighter from `config.toml`, a comment right after punctuation (`x=1;// note`) is highlighted as one.

#### Debugger

- **The debugger stays stopped when it should.** When the adapter refuses a continue, step or pause, or says another thread ran again (`allThreadsContinued: false`), the session stays stopped with its stack and variables instead of showing a program running that never moved. Discarded edits leave breakpoints on their saved lines, and `F5` during a running session says why it waits.
- **A debug command runs where its `cwd` says, and its launch is quoted for your shell.** Commands with a `debugger` always ran in the project root, and `cwd = "panel"` did nothing; they now run where a shell command with the same `cwd` runs. The line that starts a command-line debugger in a terminal is quoted for the shell termide runs — cmd, PowerShell and fish included — rather than always for sh, and one the terminal cannot take is reported. Mistakes in `commands.toml` — an unknown `mode`, parameter `type` or `console`, a misspelt key — are written to the log.
- **A debugger that fails to start no longer holds the screen.** Reading the last lines an adapter printed before it quit now stops after a fifth of a second.

#### Terminal

- **Keys and screen modes follow xterm.** `Ctrl+/`, `Ctrl+]`, `Ctrl+\`, `Ctrl+Space`, `Ctrl+?` and `Ctrl+2`…`Ctrl+8` sent unrelated control codes (`Ctrl+/` arrived as `Ctrl+O`); Insert now reaches the program, and Delete, Page Up/Down and F1–F12 carry Shift, Alt and Ctrl. DEC line drawing (`ESC ( 0`, as `tmux`, `mc` and ncurses programs use) no longer shows as letters, a program enabling several modes in one sequence gets them all, so its mouse works, a full-screen program's saved cursor no longer moves the shell's prompt when it quits, and `CSI 3 J` clears the scrollback without blanking the screen.
- **Closing a terminal ends its background jobs.** A job started with `&` outlived the panel and kept its terminal alive. Closing the panel now hangs up the shell as closing a terminal window does.

#### File manager and transfers

- **A file being replaced stays intact until its new content is whole.** Creating a file under a name already taken truncated it, locally and on servers; it now fails with "already exists". Extracting from an archive, downloading and uploading each write a hidden sibling that takes the old file's place only once complete, keeping its permission bits — on SFTP the sibling of an upload is created with them, so a private file is never readable by others while it travels, and on servers that offer `posix-rename@openssh.com` it takes the name in one step.
- **A move loses nothing it did not carry.** A move to a remote host skipped the links and special files inside a folder and then deleted the whole folder; now only what was uploaded is deleted, and what stays is reported. A move from a remote whose source the server refused to delete says so. A move onto an existing non-empty folder with Overwrite merges into it. A follow-up — deleting a move's source, uploading a batch's next file, closing an editor after "save and close" — waits for its own operation rather than any that finished first.
- **"Delete copied" removes only what the cancelled copy created.** It targeted each source's name in the destination, so it missed items copied under a new name and could delete files that were there before. It now removes exactly the entries the copy created, and a cancelled move no longer offers it. After a batch copy, "Delete copied" and "Keep copied" also no longer do each other's job.
- **File conflicts are answered as asked.** Cancel or `Esc` on a conflict ends the operation and refreshes the panels; Rename All renames every remaining conflict; Rename on a conflict found while a copy runs asks for the name, as before a copy; and a relative destination for a single file is taken from the folder rather than from inside the file.
- **Copies ask about a dangling link and refuse pipes and devices.** A broken link at the destination is asked about, one among the sources is copied as a link, and a pipe, socket or device stops the copy with an error instead of hanging. A file name that is not UTF-8 is refused on upload instead of overwriting others as "?".
- **FTP transfers show their progress and can be paused and cancelled.** They streamed nothing until the whole file was read into memory; now they report progress and stop between pieces.
- **Remote panels keep to the server.** A change on the local disk at the same path no longer replaces a server or archive panel's listing; closing a file manager cloned from a server panel keeps the other connected; a server path with `#`, `?` or `%`, and a user name with `@`, now work; and file search and replace refuse remote panels and archives rather than acting on the local disk.
- **The list stays under the keys through a reload.** A refresh no longer empties the list and moves the cursor to the top until the folder is read again, and marks and the cursor follow their files, in expanded folders too, rather than whichever names stand at their old rows. Going to a file by path or by file name search puts the cursor on it.
- **A copy of empty files shows its progress.** Copying a tree of empty files, links or folders stayed at "Scanning" until the end; the card now counts the files done.
- **Sizes just under the next unit show in it.** 1,048,575 bytes read "1024 KB"; it now reads "1 MB".

#### Git

- **Git works under any system language.** Network commands run with `LC_ALL=C`, so the vault offers the password a remote asks for under a translated git, and commit and stash details count files, insertions and deletions from git's numeric output instead of its English summary.
- **Renames and reverts in git take the whole change.** Unstaging a renamed file takes its source out of the index too, and reverting it undoes the rename. Reverting a change, or staging lines, when the index's version cannot be read (not UTF-8, or a conflict) now says so instead of emptying the buffer or the index.
- **Git panels list the repositories cloned inside a repository.** A clone the project's repository ignores or does not track was missing from the repository list; such clones are now listed at any depth, found with one `git ls-files` that costs nothing for a large `node_modules/`, and the agent's `recall` searches their history.
- **The file manager marks conflicted and type-changed files, and follows symlinked paths.** A merge conflict or a type change shows as modified, a staged file gone from disk as deleted, and a file reached through a symlinked path (`/tmp` on macOS) shows its repository's changes.
- **A branch named like a folder shows its log.** The log of a branch such as `docs` stayed empty when the repository also had a `docs/` folder; when git cannot read a history at all, the panel shows git's message.
- **The git status panel's keys and buttons do what they show.** `Ctrl+C` copies the path under the cursor, and the chosen button stays on its button, or the nearest one left, when a stash or a commit changes the row.

#### Interface, settings and projects

- **More of the interface follows the interface language.** Filter labels, the file manager's searching notice, several panel and dialog titles, `Untitled`, `[changed on disk]` and the viewers' "Cannot open" were English in every language. Bengali, Russian, Japanese, Korean, Thai and Hindi texts with misspellings, untranslated `/loop` usage or broken script are corrected.
- **A click on a dialog's button lands where the button is drawn.** Click areas followed the bytes of the labels, not the columns they take, so in most languages but English a click could miss a button or hit its neighbour, Delete's confirmation included.
- **The settings window fits and keeps up.** It opens on a terminal narrower than 60 columns or shorter than 16 rows instead of crashing, cuts a Chinese, Japanese or Korean label by screen columns before its value, marks the default theme (now `windows-xp` by name; `theme = "default"` reads as it), and says that Always detachable takes effect after a restart. A settings change always reaches the panels, where one could be missed.
- **Key conflicts are reported in full, and a command's hotkey says which panel key it takes.** Every clash is logged at startup and Settings → Keybindings names the one that matters most. `open_external` follows its binding instead of always adding `O`, and the help window lists replace in files and the hex view toggle. Adding a command on a key a panel uses says whose key it was.
- **A `number` parameter takes only a number.** The command form refuses `Run` until the field holds a number or nothing.
- **A deleted LSP server, connection or debugger stays deleted.** Such a deletion is now written as `<name> = false` under its table, so a built-in entry no longer comes back on the next start and a project can remove a global one.
- **A bookmarks or commands file that does not load is kept.** One with a syntax error was replaced, losing every entry, at the next change; it is now copied to `.bak` first, both files are written atomically, and a bookmark or command change that cannot be saved says so.
- **A background question waits behind an open one, and a prompt reaches the panel that asked.** A question raised in the background replaced the dialog open, losing one of the two; it now waits, and an archive password or a dropped connection's answer goes to the file manager that asked. A prompt from a panel shown as an overlay reaches it rather than the panel underneath.
- **A restored layout keeps its focus and panel heights.** Panels not saved with the layout shifted the others, so after a restart the wrong panel could have the focus and custom heights were dropped. Group widths from a hand-edited `project.toml` are held to the terminal's width.
- **Detached instances stay reachable.** Always detachable starts for a project with a long name, whose socket path exceeded what a unix socket allows; `--list-instances` no longer deletes the socket of an instance that is starting; asking who has a project open no longer rewrites its owner note; and zsh and fish completion describe an instance by its whole project path.
- **Closing a project from its button's menu closes the menu**, instead of opening it again on the next project's button.
- **A broken `trust.toml` survives the store migration**, kept as `trust.toml.broken-<time>`.
- **A path beside the home folder is not shown under `~`.** With the home folder `/home/al`, `/home/alice/x` showed as `~ice/x`. The agent banner cuts a long directory by the columns it takes.
- **Rename patterns expand only what you typed.** A name holding `$` was expanded again after `$0` inserted it, so `report$I.txt` became `report1.txt`.
- **Copy and paste inside termide work over SSH.** With no display server a copy went only to the terminal through OSC 52, so `Ctrl+V` pasted nothing; termide now keeps what it copied.
- **Pictures show whole again after the terminal's font size changes.** The image panel and the agent's pictures take the cell size the terminal reports at each draw. BMP and ICO pictures now decode in the image viewer.
- **The mouse wheel scrolls the database and operations panels**, and the operations panel keeps its selection when the operations above it change.
- **A hidden journal no longer redraws the screen on every tick**, and **the log file is yours alone** and is set aside at 10 MB.

#### Viewers and data

- **The database panel handles PostgreSQL's own types, and closes at once.** Filters and edits on `timestamp`, `date`, `uuid`, `inet`, `json` or enum columns no longer fail with a type error, unsorted rows page by primary key so an edited row stays on its page, and closing the panel no longer waits for the query in progress and every one queued behind it.
- **A refreshed CSV table keeps its sort right**, instead of sorting before the new pass found the delimiter and the header.
- **Mermaid diagrams with CJK or emoji labels line up, and more headers are recognised.** Double-width characters take two cells; front matter and a multi-line `%%{init}%%` no longer hide a diagram; `classDiagram-v2` and `flowchart-elk` render, and C4, `sankey`, `xychart` and the other newer types show their source with the "not yet rendered" note.
- **HTML and Markdown read as browsers and GitHub do.** A new `<li>` ends the open one and `<ol start="4">` numbers from 4; a `#heading` link finds the anchor GitHub would, repeated, custom (`{#id}`) and percent-encoded ones included.
- **The hex view of a file past 4 GiB keeps its columns.**

#### Plugins

- **A plugin cannot freeze or crowd termide.** Events go to a plugin through a queue of their own, so one that stops reading no longer freezes termide; its status bar items are named `<plugin>: <text>`, cleaned of control characters, cut to length and at most 8; a failed plugin command shows in the status bar; a plugin that cannot start says why; and a narrow plugin list panel no longer crashes.
- **Plugins' requests behave as documented.** `editor/open` lands on the position named, counted in UTF-16 units; `window/form` takes a number or boolean default; `panel/close` reaches a parked project; `window/choose` refuses items that are not strings; and the example Python library handles events in order. The Perforce plugin escapes file names holding `@`, `#`, `%` or `*`.

#### Installation

- **The installer fits the build to your system and checks every download.** `install.sh` takes the static musl build on a system older than glibc 2.34 (RHEL 8, Debian 11, Ubuntu 20.04), where the gnu build would not start, and the `.rpm` requires glibc 2.34. Every release archive and package comes with a `.sha256` file the installer checks; the `.deb` goes in through apt; `sudo` is used only where the directory needs it; and `TERMIDE_VERSION` and `TERMIDE_INSTALL_DIR` are taken as `install.ps1` takes them.

### Security

- **A wildcard shell rule no longer reaches beyond the project.** A rule such as `cat *` or `rm *` let any later `cat ~/.ssh/id_rsa` or `rm -rf ../sibling` through unasked. A read outside the project, a redirection writing there or to a path that cannot be seen beforehand, and any other command whose paths lead out of the project or that runs in a directory outside it now ask unless the rule names that place itself. The system's temporary directories count as inside, and the words a program takes as data — an `awk` or `sed` program, a commit message, `ssh`'s remote command — are not taken for paths. A `cd` that may not have run (into a missing directory, after `||`, in a pipeline or a subshell) no longer moves where later commands are judged.
- **A wrapper or a `case` clause no longer hides a destructive command.** A quoted or escaped name (`\rm`), a wrapper (`command`, `exec`, `env`, `xargs`, `timeout`, `sudo`), git's own options (`git -C . push --force`), `find -exec`/`-delete` and a `case` clause's command are judged as the command they run: no longer offered a lasting rule, and in `auto` mode removing the root, the home or the project asks you however it is wrapped. A git command with global options is no longer offered `git *`, nor `find` `find *`.
- **A command line left unfinished is asked about.** A line ending in an open quote, an open `$(`, a trailing `\`, `&&`, `||` or `|`, or a here-document without its end passed as its first part, while the shell would run whatever came next. It is now asked about, and plan mode refuses it.
- **A terminal session's commands are judged where its shell stands, and typed only where they were judged.** A command run in a `shell` session after an earlier `cd /etc` was judged as if in the project; it now starts from the shell's real directory. `terminals send` is refused when the shell has moved to or from its prompt since the check, so a line approved as a program's input cannot run as a command.
- **A hook's `allow` no longer overrides your rules.** It now only spares the call the mode's question, as in Claude Code: a `deny` rule still refuses it, and an `ask` rule or an edit under `.git` still asks.
- **An ACP agent's requests pass the permission checks.** Codex and Gemini CLI read and write files through termide (`fs/read_text_file`, `fs/write_text_file`) unchecked: a read of `~/.ssh/id_rsa` or a write in plan mode went through. These now pass the checks of termide's `read` and `write`; a search, deletion or move is judged by what it touches, a command is judged in its own directory, and a call counts as termide's own tool only when the adapter marks it so.
- **Plan mode holds headless runs and running subagents.** `termide --prompt` in plan mode ran in `auto`; it now stays in plan mode. A subagent follows the panel's mode as it switches, and the panel's plan mode overrides any mode its `AGENT.md` names.
- **The agent's debug launch of a project command waits for your approval.** `debug start` launched a project's command without the question the menu asks, and its parameters are now part of what is judged, so "Allow always" for one launch no longer covers any values.
- **An agent's fetch of this machine or a private network asks first.** In `plan` and `edit`, a page the agent read could send it to `127.0.0.1`, a router or `169.254.169.254`. Such addresses, in any spelling, `localhost`, local-only domains and dotless names now ask, and a redirect into one is refused unless the fetch started there. Fetches without Chrome and URLs opened in a viewer now follow redirects at all.
- **An Anthropic API key is not sent after a redirect.** Model connections now follow no redirect and say where the server pointed.
- **A language server, git, cargo, go or p4 is not looked for in the project.** A relative `PATH` entry such as `.` let a repository plant one; only absolute `PATH` directories are searched now.
- **rust-analyzer starts only in a workspace you trust.** It runs the workspace's build scripts and proc macros, so opening a Rust file of a cloned repository ran its code. It now asks first, No by default, and the trust is kept with the project.
- **A project cannot lift your limits, nor take termide's keys.** `ai.max_agent_messages` and `vault.lock_after_mins` are global-only, so a project's config can no longer set either to 0. An unapproved project command's key is bound only if no termide action uses it, the approval window shows the debugger's arguments, and a changed parameter default asks again.
- **An SSH bookmark can no longer pass options to ssh.** A bookmark's address was split on spaces into the `ssh` command line, so a host such as `-oProxyCommand=…` ran a command. It is now parsed as `ssh://[user@]host[:port]` and passed after `--`; IPv6 addresses in brackets work too.
- **A database URL can no longer send a vault password to another server.** A PostgreSQL URL naming a server, port or login in its query, which PostgreSQL takes over its address, is refused; a Unix socket directory still works.
- **An NFS or SMB server cannot place a download outside its folder.** A listed name such as `../../.bashrc` stops the download; an SFTP, SMB or NFS directory download refuses any entry name with a path in it.
- **Local copies of remote files, fetched images and opened agent blocks stay private.** They went to shared names in the system temp directory, readable by others and written through planted symlinks; they now go to an owner-only `termide-<uid>/` folder.
- **A paste in the terminal cannot run what it carries.** Control characters other than Tab and line breaks are dropped, and the bracketed-paste markers go only to a program that enabled them.
- **The password vault stays as you left it.** A vault deleted while termide runs is not written back under the forgotten password, and a `vault.toml` asking for more than 1 GiB, 10 passes or 16 lanes of Argon2 work is refused.
- **termide's MCP server bounds connections before the token check.** A request must arrive whole within 10 seconds, and past 64 open connections a new one is closed unread.

### Performance

- **Switching projects no longer stalls.** A git status panel's counts come from a background refresh, external agents' models and settings are restored in the background, picking an external agent's model no longer holds the interface, and syntax highlighting is prepared at startup rather than on the first code block.
- **Git actions no longer freeze the interface.** Stash operations, staging, unstaging and reverting from a file's details, and Revert all run in the background, as a commit does; the stash dropdown and details load in the background too.
- **Changing the theme no longer freezes a long agent session.** The conversation is laid out once and takes the theme's colors as it is drawn, so a change of theme only recolors what is on screen; switching between two dark or two light themes also recolors the messages already shown.
- **Copying a large folder starts at once.** Its size is added up in the background.
- **Closing a terminal no longer stalls the interface.** The wait for its program to end runs in the background.
- **The file manager's status bar reads a file once**, when the cursor reaches it, so a stalled network mount no longer freezes drawing.

## [0.50.0] - 2026-11-16

[0.50.0]: https://github.com/termide/termide/releases/tag/0.50.0

### Added

- **SMB and NFS shares open in the file manager.** `smb://[user@]host/share/path` opens a Windows, Samba or NAS share over SMB 2 or 3, and `smb://host/` lists the server's shares; a refused login asks for the password and can keep it in the vault, and `DOMAIN;user` gives a domain. `nfs://host/export/path` opens an NFSv3 export, and `nfs://host/` lists the exports. Both are built in, with no system library or mount: files open, copy and move between panels, and a file or a whole directory uploads and downloads with progress, pause and cancel. An NFS export that takes only privileged ports or needs Kerberos is refused with a message saying what to change on the server or to mount it with the system. See [Remote filesystems](doc/en/vfs.md#smb-and-nfs).
- **The git diff panel stages, unstages and discards a hunk or lines.** A cursor walks the diff's rows: `Space` stages the file, hunk or line under it, or the lines selected with `V` or `Shift+↑↓`, and unstages them on the staged side; `D` discards them from the working tree after asking, and `U` brings the last discard back while the panel is open; `[` and `]` jump between hunks. Untracked, renamed and binary files go whole. `Space` no longer folds a file there (`Enter` does), except in a commit's or a stash's diff. See [UI](doc/en/ui.md).
- **Review the agent's changes in the diff panel.** `/changes` (or **Review changes** in the agent panel's menu) opens the git diff panel on what the agent changed since you last accepted, your own edits between requests left out. `Space` keeps a hunk or lines, `D` rejects them — they are undone in the working tree and the agent is told in its next request — `U` takes the last rejection back, `A` and `X` keep or reject everything; staging or committing a change keeps it too. Each request snapshots the working tree into git trees no log shows, so shell commands and external agents (Claude Code, Codex, Gemini CLI) are covered as well. A file you edited too is marked and never rejected unasked. See [UI](doc/en/ui.md) and [Agent](doc/en/agent.md).
- **Stage, unstage and revert a change from the editor.** `F7` and `Shift+F7` step through the changes the gutter marks; on a changed line, or on selected lines, the panel's `[≡]` menu stages the change as the editor holds it (saved or not), unstages a staged one, or reverts the lines to the index's version as an ordinary edit `Ctrl+Z` takes back. A staged change's line number is drawn hollow — its colour on the digits, no background — so staged and unstaged changes are told apart. The actions are `stage_change`, `unstage_change` and `revert_change` under `[editor.keybindings]`, with no default key. See [Editor](doc/en/editor.md).
- **The editor folds code blocks.** `Alt+,` folds the innermost block around the cursor, and again the block around it; `Alt+.` or a click on the `▸` in the gutter opens it, and a folded line ends in `⋯ N lines`. **Fold all** and **Unfold all** are in the panel's `[≡]` menu (`fold_all`, `unfold_all` under `[editor.keybindings]`, no default key), and Vim mode has `za`, `zc`, `zo`, `zM` and `zR`. The blocks come from the language server's folding ranges, or from the indentation when there is none or it is too slow to answer (its late answer serves the next fold); the cursor steps over a fold and opens it when a search or a jump lands inside. See [Editor](doc/en/editor.md).
- **Terminals know the shell's commands.** bash, zsh and fish in a terminal panel mark each prompt and command (`OSC 133`), still reading your own startup files. `Ctrl+Shift+Up` / `Ctrl+Shift+Down` jump from prompt to prompt, a failed command is marked on the panel's left border, the panel menu's **Copy command output** copies the last command's output, and **Send to agent** and `@term` hand over the last command with its output and exit code rather than the last lines of the screen. `shell_integration = false` under `[terminal]` turns it off. See [Terminal](doc/en/terminal.md#shell-integration).
- **The agent forks part of the work into a panel of its own.** The new `fork` tool copies the agent's session into a new agent panel, where the copy takes the part of the work the agent wrote for it as its first request. With a `focus`, the copy is first compacted on it, so it starts with what bears on its part rather than the whole history. The copy is named after its own part — the `title` the agent gives it, or the first line of its request — and that name is its panel's title, so several forks of one session are told apart. The fork is yours from the start, unlike a subagent: a session like any other, on the panel's usual rules, with no report back and no limit on its model calls, staying until you close its panel. It asks in `ask` mode, is refused in plan mode, and its first request counts among the messages agents pass one another without you. See [Forking part of the work](doc/en/agent.md#forking-part-of-the-work).
- **The agent offers a goal or a loop on a card.** Instead of writing out a `/goal` or `/loop` line for you to paste, the agent puts it on a card with the new `suggest_goal` and `suggest_loop` tools: the goal, or the loop's prompt, how often it runs and the condition that ends it, why it is offered, and the goal or loop under way it would replace. **Start** starts it as the typed line would, **Edit first** puts the line in the prompt, **Don't start** or `Esc` declines; nothing starts without the card. Codex and Gemini CLI are served both tools beside `suggest_command`. See [Tools](doc/en/agent.md#tools).
- **A loop ends on its condition, or when the agent stops it.** `/loop [interval] <prompt> until: <condition>` has the `/goal` judge check the condition after each run: met, the loop ends with the reason; out of reach, it ends with a warning; otherwise the next run goes as scheduled. The agent's `jobs` tool lists the panel's loop under `loop` and stops it once it is no longer needed, with a notice saying so — rather than letting it run on to its 100-run cap.
- **See what the agents spent across sessions and projects.** The session info (`F3`, `/usage`) becomes the usage window: beside **This session**, **Project** and **All projects** add up every session over today, 7 days, 30 days or all time — tokens, cache hits, by source, model, agent and project, the ten sessions that spent the most, each opening from the list in its own project, and a bar for every day of the period, or every month over all time. **AI → Usage…** opens it without an agent panel. The logs are counted once and kept in a cache, so later only the changed ones are read again. Token counts of a billion and more show as `B`. See [Coding Agent](doc/en/agent.md#usage-across-sessions).
- **The agent sees the language server's errors after its edits.** After `edit` or `write`, the file's language server is told of the change and the errors it reports are added to the tool's result — only the new ones when the file's errors before the change are known, 20 at most, warnings left out. A file no editor has open is opened in its server for the check, the server started if need be; the result waits for it at most 5 seconds. Claude Code on termide's tools gets the same. See [Coding Agent](doc/en/agent.md#tools).
- **Hand the agent your editor selection or terminal output.** `@selection` and `@term` lead the agent's `@` list: the selection of the editor you last used, and the terminal's selection or else its last 200 lines. Each goes into the prompt as a `[#2 selection src/main.rs:10-24]` placeholder holding the text as it was, spliced in with a line saying where it is from when you send. The editor's `[≡]` menu (while text is selected) and the terminal's offer **Send to agent**, which puts it in the last agent panel used, or a new one, and focuses it; `send_to_agent` can be bound to a key. See [Coding Agent](doc/en/agent.md).
- **Move or copy a project with everything Termide keeps of it.** `F6` on a project in the `Projects` menu or in its menu-bar button's menu moves the project's directory, and `F5` copies it. Its saved layout, unsaved buffers, agent sessions with their checkpoints and breakpoints go along, and a move also takes the permissions granted to it. The files go through a background operation. An open project closes for the move and opens again at the new path. A copy opens in the background beside the original, with its own session ids and no permissions granted. On a project marked ✗, whose directory was moved outside Termide, `F6` or `Enter` asks where it is now and carries the same state there, no file moved.
- **Vim mode shows the keys that may follow a prefix.** After `g`, `z`, `Ctrl+W` or an operator such as `d` (with or without a count), a box at the bottom right of the editor lists the keys that complete the command and what they do; the next key takes it away. See [Editor](doc/en/editor.md).
- **`/fork <focus>` forks with a focus.** The copy opens compacted on the focus, as `/compact <focus>` would, while the panel forked from stays as it is; `/fork` alone, `F5` and the menu entry fork the whole conversation as before.
- **The `/goal` judge, the `/handoff` brief and subagents each take a model of their own.** Side work is chosen one way throughout: `[ai.goal_judge]`, `[ai.handoff]` and `[ai.subagents]` join `[ai.auto_reviewer]`, each a connection and a model of it, empty for the session's — also on the settings window's AI tab. A connection's `reviewer` and `subagents` take the same table, or a connection's name as before, and come first. Judge and brief apply to termide's own loop; a CLI agent answers both itself. See [Configuring a model](doc/en/agent.md#configuring-a-model).
- **The limit of messages agents pass one another without you is a setting, and asks before it refuses.** `max_agent_messages` under `[ai]`, also on the settings window's AI page under Permissions, sets how many — 10 by default as before, `0` for no limit; open panels take a change at once. Past it, the agent asks you on a card whether to allow as many more, which starts the count again as a message of yours would; stopping or dismissing the card refuses the message as before. See [Agent](doc/en/agent.md).
- **A connection can cap the reasoning of one model call.** `reasoning_budget` on a connection, also **Reasoning budget, tokens** on its page in the settings window, bounds how many tokens one call may spend reasoning: a model that reasons past it is cut there and asked again at once without reasoning (at its least, for a model that cannot stop; a second cut stops the run), rather than reasoning on for minutes until the output limit stops it with nothing to show. On a Claude model that takes a thinking budget, the request asks for no more either. 0, the default, sets no limit; termide's own loop only. See [Agent](doc/en/agent.md).
- **The terminal's scrollback length is a setting.** `scrollback_lines` under `[terminal]`, also on the settings window's Terminal page, sets how many lines a terminal keeps above its screen — 10,000 by default as before, `0` for none; terminals opened after the change take it. See [Terminal](doc/en/terminal.md).
- **Four more settings on the settings window.** General gets *Option as Alt* (`general.report_all_keys`, macOS, after a restart) in Input and *Box-drawing graph in the git log* (`git_log.unicode_graph`) in Appearance; an open git log is read again in the style chosen. The AI page gets *Terminal sessions per agent* (`ai.max_terminal_sessions`) under Permissions and *Bell when an agent waits for you* (`ai.bell_on_attention`) under Notifications.
- **`--output stream-json` shows where a run spent its time.** Every line carries `elapsed_ms`, the time since the run began; a `tool_result` carries the first 2000 characters of the tool's `output`; the final `result` adds `usage_total`, the whole run's tokens, beside the last answer's `usage`. The reasoning comes as `thinking` lines while the model writes it, a call's arguments past 4000 characters as `tool_input` lines, a call cut for looping as a `loop` line and a reply that hit the output limit with nothing in it as a `cut_off` line, so a run killed by a timeout still shows what its last call was doing. See [Headless mode](doc/en/agent.md).

### Changed

- **A plan is carried out in the mode you worked in before planning.** The plan card's first two rows went to `edit`, which sets the configured `allow` rules aside, so every command of the plan asked, even one allowed for good. They now go back to the mode you last sent a message in outside plan mode (`auto`, say), named on the row; the modes `Shift+Tab` passes through on the way to plan do not count. From `ask`, or in a session that started in plan mode, they go to `configured`. Accepting edits stays on offer as the third row, and the separate "configured rules" row is gone.
- **A project's button opens the project's menu.** A project's button in the menu bar opens the project's menu, as a menu item opens its dropdown — by a click on the current project's button, or by walking onto any button with `←`/`→`: Switch to project, Move, Copy and Close. The button is shown even when only one project is open.
- **A written page opens from a row under its path.** The row a `write` of an HTML, Markdown or Mermaid file adds under its headline now reads `Open in HTML ↗`, dim and underlined like a link, and stands under the file's path instead of repeating its name in the accent color.
- **`Delete` in the file manager moves files to the trash.** `Delete` / `F8` move the selection to the system trash (macOS Trash, the freedesktop.org trash, the Windows Recycle Bin) after a prompt that starts on Yes; the new `delete_permanently` action, `Shift+Delete` / `Shift+F8`, deletes for good after a prompt that starts on No. Remote locations have no trash: `Delete` deletes there for good and its prompt says so. See [File Manager](doc/en/file-manager.md).
- **Each project keeps its state in one folder.** Everything Termide stores for a project now lives in one flat folder, `projects/<name>-<hash>/`, in its data directory. That covers the layout and root in `project.toml`, the granted permissions and approvals in `trust.toml`, the instance lock, the run logs in `logs/` and the unsaved buffers in `buffers/`. Agent sessions stay under `ai/sessions/`. The old `sessions/`, `trust/` and `locks/` trees and the path-mirroring `projects/` tree are folded in on the first start. An older Termide running beside a newer one does not see its locks, so the two can open the same project twice. `Delete`/`F8` on a project that is not open deletes all of this, not just the layout. When the project has agent sessions, it asks whether they go too. A project whose directory no longer exists is marked ✗ in the `Projects` menu and the switcher.
- **`F1` opens help in a window, on the keys of the panel in focus.** Help (`F1` / `Alt+H`, **Options → Help**) is now a large window over the panels instead of a panel squeezed into the layout. It opens on the section of the panel it was called from, typing filters the keys and descriptions, `Tab` / `Shift+Tab` step between sections, and `F1` or `Esc` closes it. The help panel is gone: closing the last panel now leaves a file manager at the project root in its place. See [Help Window](doc/en/ui.md#help-window).
- **Menus open with no item chosen.** A menu bar dropdown, a project button's menu, a panel's `[≡]` menu (`Alt+K`), an operation's menu and the stash menu open with nothing selected, so `←`/`→` walk the menu bar without stepping into a submenu such as `AI → Agents` or `Options → Themes` on the way. `↓` chooses the first item and `↑` the last; `Enter` does nothing until an item is chosen, so `Alt+K Enter` and `F9 Enter` now take a `↓` first. A submenu opened from an item with `▶` still starts on its first item.
- **`Projects` is the last menu item.** The menu bar now reads `Bookmarks`, `Commands`, `Windows`, `Options`, `AI`, `Projects`, so the `Projects` menu sits right before the open projects' buttons and `→` steps from it straight onto them.
- **AI → Sessions lists where sessions are, in every project and outside them.** The section showed only the current project's own sessions, so those of a directory inside it, outside any project or of a directory since moved were out of reach. It now lists each directory agents worked in, newest first, with the time of its newest session and how many it has dimmed before the path, and `✗` on one that is gone. `Enter` opens an agent panel there, whose banner lists the sessions to resume, rename or delete; on a gone directory it asks where it is now and carries the sessions there, with those of its subdirectories, the agent panels of saved layouts following them. `Delete` deletes all of a directory's sessions but those open in a panel.
- **The agent banner counts its sessions.** The heading over a fresh agent panel's session list shows how many sessions it offers, `Sessions (42)`, and during a `Ctrl+F` search how many match out of all, `Sessions (3/42)`.

### Removed

- **Change root path is gone from the `Projects` menu.** It pointed the current project at another directory, taking only its layout along. `F6` (Move project…) moves the directory with everything Termide keeps of it, and on a project marked ✗, whose directory was moved outside Termide, `F6` points it at the new place with all of that, no file moved.
- **Saved layouts are no longer deleted by age.** The `project_retention_days` setting and its field on the settings window are gone. A project's stored state stays until you delete it from the `Projects` menu or the switcher (`Delete`/`F8`). A `project_retention_days` line left in a config file is ignored.
- **The git log's `C` "checkout" key is gone, with its `checkout` setting under `[git_log.keybindings]`.** It only said checkout was not implemented; branches are checked out from the git status panel.
- **The shell tool's old name, `bash`, is no longer read.** 0.49.0 renamed the tool to `shell` and rewrote the old name out of the files termide keeps; a `bash` left in a project's own `[ai.permissions]`, hooks or an agent's `tools:` applied through that release only. It now matches no tool and is reported as an unknown tool name — rename it to `shell`.

### Fixed

- **A commit from the commit window reports its hash and leaves termide responsive.** The "Committed" message showed the last word of the commit's subject rather than its hash, and a subject ending in a word such as `исправлено` crashed termide right after the commit was made. `git commit` also ran on the interface's thread, so a pre-commit hook froze every panel until it was done; the commit now runs in the background with `Git commit...` in the status bar, and a failure shows git's own message.
- **A file with CRLF line breaks no longer shows every line as changed in the editor's gutter.** A file committed with CRLF marked every line once it was edited, and one checked out with CRLF from an LF commit (`core.autocrlf`) marked every line from the start; line breaks alone are no change now.
- **A message sent just as an external agent finishes starting is no longer lost.** With Claude Code, Codex or Gemini CLI over ACP, a message that arrived as the agent's session opened could end its turn at once without being sent: the panel showed the run over and the message went nowhere until you sent another. Claiming the turn and queueing its message now happen together, so the session's opening finds the message in place, and the same holds for trying a failed turn again.
- **A forked panel's counter stays in sight.** The title of an agent panel is cut from its end to fit, which took the counter off a fork's name — `Refactor (2)` and `Refactor (3)` both read `Agent: Refactor…`. The counter now sits next to the label, `Agent (2): Refactor`.
- **A gateway that refuses Claude's reasoning fields is asked again without them.** An Anthropic-compatible endpoint that rejected `thinking` or `output_config` failed every request, where one rejecting `cache_control` was already asked again without it. Any of the three it names is now left out from then on, as the OpenAI-compatible connection does with the fields it adds.
- **A headless run is not offered terminal sessions it cannot have.** `termide --prompt` offered the model `terminals` and the `session` and `background` arguments of `shell`, though a run with no session to own them could use none of them: each such call failed. They are no longer offered there, and `shell`'s description no longer mentions them. The panel and its subagents keep them.
- **A language server starts at a large Go workspace.** termide asks the toolchain where a package's workspace begins; an answer longer than 64 KB, such as `go work edit -json` on a big `go.work`, filled the pipe, the tool hung until the 3-second limit and the server started at the package instead. The answer is now read as it comes.
- **A mistyped `/command` lists what `/` offers.** The names it listed came from a list of their own, which had drifted: it left out `/undo`, named `/compact`, `/mcp` and `/trust` to an external agent that cannot run them, and missed `/continue` after a failed request. The built-ins now live in one table that the `/` list, this notice and the precedence over templates, scripts and skills all read.
- **A model that stutters is caught.** The loop guard counted repeated sentences only, so a model repeating one short piece ("PR PR PR …") ran on to the output limit; the last 2000 bytes repeating a piece of up to 64 bytes now count as a loop too.
- **A new session keeps the tools switched off, with every agent.** A session started in an agent panel came up with every tool on, though it kept the permissions granted for the session; it now begins with the set the one left had switched off, kept out of its context and written to its log. Claude Code, Codex and Gemini CLI follow the tools list as the built-in agent does: before the first request, a tool or skill switched off leaves the agent's context and one switched on comes back, the agent started again on the new set.
- **A number field left empty or mistyped in the settings keeps its value.** It was saved as `0`, which turned off the vault's auto-lock (**VFS → Lock password vault after**), made every remote connection time out at once and sampled the resource indicators on every pass of the loop; a number past a field's range wrapped around, so `65536` saved `0`. A connection timeout is now at least a second wherever it is set, and the settings window keeps the resource interval at least 100 ms and the tab size at least 1. Left and Right on **Logging → Min log level** also reach `trace`, which the list offered but the arrows skipped.
- **A parked task's row no longer looks like a paused session.** Its row above the input carried `⏸`, the mark the session lists give a session left with work to carry on; it now carries `↻`, as the panel's own wait for a limit does. The agent guide gains a table of everything that runs beside the conversation — who sets it going, its row, what stops it, what comes back and what bounds it.
- **`termide --prompt` takes a prompt that opens with a hyphen.** A prompt starting as a list item (`- keep the weights…`) was read as an unknown option and the run never started.
- **A refused, filtered or overflowing answer says so.** When a Claude model declined to answer or ran out of its context window, an OpenAI-compatible provider's content filter cut the answer short, or an OpenAI model sent a refusal, the turn ended as if the model had simply finished, often with nothing to show. It now ends as an error that names the reason. An external agent's refusal says so too, where it used to end the turn in silence when no text came before it.
- **A reopened session keeps the mode it worked in even when it never switched.** Only a switch of the permission mode was written to the session log, so a session that ran in the configured mode all along reopened — after a restart above all — in whatever the configuration said by then: change the default to `plan` and every such panel came back planning. Each request now records the mode it is sent in.
- **A reply that hit the output limit with nothing in it no longer ends the run.** A server that holds a tool call back until it closes sends nothing of a model stuck inside one, and the run ended on the empty reply as if the model had answered. The panel now warns, the model is told and asked for a smaller step, and a second such reply, or a loop, stops the run. When the model's reasoning is what used the limit up, the next call is made without reasoning, as after a loop: asked again with it, the model reasoned to the limit once more.
- **A terminal panel's title follows a program that quits.** After `less`, `vim` or another program quit, the title could keep its name, `(less)`, until something else redrew the screen. A change of title now redraws the panel by itself.
- **A terminal `send` waiting for text reports the text.** When the awaited text and the shell's return to its prompt arrived together, the call could answer that the command finished rather than that the text appeared; the text is now checked once more before the finish is reported.
- **A terminal that answers no queries no longer holds startup for seconds.** termide asked the host terminal about the keyboard protocol and the emoji width one question at a time, each waiting up to two seconds for a reply, so a terminal or relay that stayed silent delayed the first frame by about four seconds — and so did every start of a detached instance, which asked the session daemon. The questions now go out together, the terminal's reply to the last one ends the wait, a silent one is given up on after a second, and a detached instance asks nothing, taking the answers from the client as before.
- **A tool call the server cannot parse no longer ends the run.** When oMLX could not read a tool call the model wrote (broken JSON, arguments cut off), it ended the reply with an error and the built-in agent stopped. The agent now runs none of that reply's calls, tells the model its call was malformed and asks once more; a second such reply in the same step stops the run with the error, as before.
- **A tool call with malformed arguments says so.** When a model sent a call's arguments as broken JSON, an Anthropic connection ran the tool with none and an OpenAI-compatible one reported the first argument as missing; either way the model was told the wrong thing and tried again the same way. The call now does not run, and the model reads that its arguments were not a valid JSON object, with what it sent.
- **A tool that crashes fails only its own call.** A tool that hit an internal error took down the agent's run, or the call an external agent made through termide's tools, which then stayed listed as running. The call now ends with an error result the model reads, and the run goes on.
- **A turn an external agent stops at its request limit says so.** When an agent over ACP ended a turn because it reached its own limit of model requests (`max_turn_requests`), the turn read as a finished answer; it now ends as an error that names the limit.
- **Alt with a letter reaches the program in a terminal panel.** Without the kitty keyboard protocol, the terminal panel sent `Alt+D` as a plain `d`, so readline's `kill-word`, `Alt+.` (last argument), `Alt+Backspace` and Emacs's Meta keys typed a character instead. Alt now sends Escape before the key, as other terminals do. `Alt+D` outside a detached instance no longer stops at "not a detached instance" and reaches the shell too.
- **An agent in a background project grants rules to its own project.** Answering "always allow in this project" on an agent card saved the rule for whichever project was current at that moment. If the agent worked in a project open in the background, the rule went to the wrong one. It now goes to the project the agent panel belongs to. The same applies to approving a project command from the agent.
- **An answer cut off mid-stream says so.** When the connection to an OpenAI-compatible server or the Anthropic API closed before the model said its answer was complete, whatever had arrived counted as the whole answer, a half-written tool call included. The turn now ends with "the stream ended before the answer finished"; a stream that closed before anything arrived is asked again, as other dropped connections are.
- **`auto_reviewer = "name"` reads as the connection it names.** The string form, from before the reviewer could name a model, was set aside with a warning; it now reads as that connection.
- **Cancelling a batch copy deletes what you chose.** After a cancelled copy of several files, "Delete copied" did nothing and "Keep copied" deleted the files already copied; the buttons now do what they say.
- **Claude Code no longer thinks it is still in plan mode while it carries a plan out.** A Claude Code session started in plan mode kept the plan instructions in its system prompt for good. Only one note said the mode was off, and Claude Code's compaction could drop it. The instructions now come as a note ahead of the turn, never in the system prompt, and the current mode is told again after a compaction and when a session is resumed. The plan card also offers "from a clean context" on Claude Code, Codex and Gemini CLI: it starts a new session of the agent with a recap of the decisions and the plan.
- **Claude Code started by an `AGENT.md` `command` gets termide's tools.** An agent defined with `command: npx -y @agentclientprotocol/claude-agent-acp`, in a panel or as a subagent, was served an MCP server with no tools in place of its own, so it could not read a file or run a command; it is now served the same tools as a `claude_code` connection's agent, and Codex and Gemini CLI agents defined that way get the companion tools and MCP servers' tools a connection gives them.
- **`Ctrl+F` and `Ctrl+P` reach full-screen programs in a terminal.** The terminal took `Ctrl+F` for its find bar and the command palette took `Ctrl+P` even while `less`, vim, fzf or emacs had the screen, where they page down, complete or move. With the alternate screen up both keys now go to the program, while at a shell prompt they still open the find bar and the palette. The terminal guide now lists the readline `Alt` keys that global actions take.
- **Endpoints signed by a certificate authority the system trusts connect.** Model connections, MCP servers over HTTP and `fetch` trusted only the certificates bundled with termide, so behind a corporate TLS proxy, or with an endpoint on an internal certificate authority, every request failed with `UnknownIssuer` and only a rebuild helped. They now trust the system's store as well, and `SSL_CERT_FILE` or `SSL_CERT_DIR` can name the authority instead; the bundled set still applies where the system store is missing. Verification still cannot be switched off.
- **`Esc` in a terminal goes to the shell.** At an idle prompt `Esc` both reached the shell and asked to close the panel, so vi mode in bash or zsh raised the dialog on every press. A live terminal now gives `Esc` to its program and is closed with `Alt+W`; `Esc` still closes one whose program has ended.
- **`Escape` after a half-typed Vim command no longer offers to close the editor.** With a count, an operator or a prefix such as `g` waiting, `Escape` drops it and the panel stays open.
- **Every keybinding is on the settings window and checked for clashes.** `open_agent` (`Alt+A`) and the editor's `code_action` (`Alt+Enter`) had no row under **Keybindings**, so only `config.toml` could rebind them, and an editor key bound to the viewer's `Ctrl+E` or `Ctrl+L`, which the editor matches first, never fired and drew no warning. Both now have rows, and `[viewer.keybindings]` is checked with the rest.
- **FTP listings keep names with spaces and symlinks.** A name with several spaces in a row lost all but one, and a symlink was listed as `name -> target`, so every operation on it went to a path that does not exist. Deleting a directory now removes a symlink inside it as a link, without going into what it points to.
- **Highlighting Haskell no longer writes into freed memory.** The Haskell grammar's scanner keeps writing to its lookahead buffer through a pointer from before the buffer grew, once its C code is compiled with strict aliasing, as optimised builds are. Reparsing a pragma (`{-# … #-}`) as you edit could corrupt memory or abort termide, which glibc does on Linux. The grammars' C code is now built with `-fno-strict-aliasing`. The AUR source package keeps it under makepkg's own `CFLAGS` and builds without makepkg's LTO, which broke the link (undefined `tree_sitter_*` symbols).
- **Icons, logging and language servers change from the settings at once.** The icon mode, the log's minimum level and file, turning LSP on or off and editing a language server's entry took effect only after a restart, though the settings window applies every change at once. Now the panel headers change their icons straight away, the log goes on at the new level and in the new file, and open editors attach to the language servers as configured: turning LSP off stops the servers and clears their diagnostics, and an edited entry restarts that language's server alone.
- **Rebound keys show in messages, the help and the panel menu, and copy everywhere.** A rebound global `copy` did nothing in the outline, diagnostics, Markdown and HTML viewers, Mermaid and plugin list panels, which copied on a fixed `Ctrl+C`, and the help showed `Ctrl+C` for them and the agent; the "modified on disk" message named `Ctrl+Shift+R` and `Ctrl+Shift+S` whatever reload and Save As were bound to. Each now follows the keybindings. The panel `[≡]` menu shows the keys of the editor's stage, unstage, revert, fold all and unfold all too, and the find bar's match counter speaks the interface language.
- **Copies and moves to a server ask before overwriting.** Copying or moving several entries to an SFTP or FTP location asked about a name taken on the server only for the first entry; the rest overwrote what was there, or asked about a local file that happened to share the path. Each entry is now looked up on the server, and an upload resumed after the conflict dialog uploads instead of failing. Several entries copied or moved within one server all go, not only the first.
- **`task` describes `background` as it works.** The parameter's description told the model a background task ran in a panel of its own; it runs out of sight.
- **The agent looks at its own terminals without asking.** `terminals` listing, `read`, `screen`, `interrupt` and `close` asked in every mode but `all`, and `agents` and the `debug` session's `state` were refused in plan mode, though both only read: the plan guard and the modes kept two lists of the calls that ask no one, and they had drifted apart. One list now serves both.
- **The battery indicator follows the battery.** A new reading was drawn only when something else on the screen changed; the menu bar is now redrawn whenever any of its indicators would read differently.
- **The command palette's "Open preferences" opens the settings window.** It opened `config.toml` in an editor, while `Alt+P` and **Options → Settings** open the settings window; all three now do the same.
- **The database panel's "clear all filters" has a key that works.** Its default `Alt+F` is also the global "new file manager", which is matched first, so the key opened a file manager. It is now `Shift+F3`, beside the `F3` filter; a test keeps every panel default clear of the global keys.
- **The diagnostics panel highlights the row `Enter` opens.** With the Errors or Warnings filter on, the highlight was drawn by the row's place in the unfiltered list, so it sat on another row or on none, and `Enter` opened a diagnostic that was not highlighted; an update could also leave the selection past the filtered rows.
- **The diff panel reads git's own patch whatever your git config says.** With an external diff tool such as difftastic set as `diff.external`, forced colour (`color.diff = always`) or `diff.noprefix`, the panel got that tool's output, escape codes or bare paths instead of a patch, and showed nothing or garbage. Its diffs of the working tree, commits and stashes now ask git for a plain patch.
- **The editor's search keys work in its find bar as configured.** With the bar focused, `F3` and `Shift+F3` were fixed keys, so a rebound `search_next` or `search_prev` did nothing there, and `Ctrl+R` re-ran the search instead of `replace_current`, though the guide says the replace keys act with or without the bar. The bar now follows the editor's keybindings, and `replace_current` and `replace_all` replace from it while a replace is active.
- **The git log's keys follow the settings.** `info` and `view_diff` under `[git_log.keybindings]` were read but never checked — `Space`, `d` and `Ctrl+R` were fixed in the code — so rebinding them did nothing; they now work, with a new `refresh` (`Ctrl+R`).
- **The Nix package installs shell completions.** `nix build` and `nix profile install` now put the bash, zsh and fish completions in place as the deb, rpm and AUR packages do, and build with the compiler pinned in `rust-toolchain.toml` rather than nixpkgs' own. `nix build .#termide-static` targets the machine's own architecture instead of always x86_64.
- **An unfolded tool call's output wraps to the panel width.** A long line of a command's output, a file read or an edit's diff ran past the right edge of the agent panel and was cut off there; it now continues on the next rows under its indent, a diff line keeping its tint across each of them.
- **Vim operators work up the file and to its ends.** `dk` and `yk` take the line above instead of the one below, `dG`, `dgg` and `d{number}G` take the whole lines to the end, the start or that line, `d0` deletes to the line start instead of leaving `d` waiting, and deleting the last line no longer leaves an empty line in its place.
- **Messages, status bars and sizes follow the interface language.** The status bars of the editor, the hex viewer, the Markdown, HTML, diagram, CSV and image viewers, the find and replace bar, the command palette, the go-to-line and rename prompts, the cancelled-copy and bookmark dialogs, the background-operations indicator ("Copying 40% (+2 queued)"), the git push, pull and fetch notices, and the messages about stashes, staging, commits, deletes, saves and reloads, uploads and remote copies, failed operations, SSH and git start-up, fetched pages and images, code actions, plugins and failed opens were English in every language, and so were the hex viewer's errors and close prompt, the editor's force-save, reload, copy and replace notes, the Mermaid panel's notes on diagrams it does not draw, "No references found", the file manager's "No matches found" and the git panels' "Copied" notes; they now follow the interface language. A file's size in the git panel's properties and the memory and disk figures of the resource indicators use the translated units the file manager already did. About fifty labels and help lines added recently, such as the command settings and the help's key descriptions, were translated into Russian only and are now in every language. One pasted line or one copied character reads as singular in German, Spanish, French and Portuguese ("1 Zeile", "1 carácter"), and a few labels left in English in Indonesian, German, Spanish, French, Portuguese and Russian are translated.
- **Saving keeps a linked `config.toml` linked, and writes to a named pipe or a device.** A settings save wrote a fixed `config.toml.tmp` and renamed it over the file, which replaced a symlink — a config kept in a dotfiles checkout — with a plain copy, left the data unsynced before the rename, and let two saves at once share one temporary file; the editor's save likewise replaced a FIFO or a device node with a plain file. The editor, the agent, the project store and the settings now share one atomic write: a uniquely named, synced sibling renamed over a link's target, and anything but a regular file written in place.

### Security

- **A debugger is no longer looked up in a relative `PATH` entry.** A `PATH` with `.` or an empty entry made termide look for `lldb-dap`, `gdb`, `dlv` or Python in the directory it was started in, which may be a project's, and start whatever that project put there under the name. Only absolute entries are searched now, as for plugins.
- **Allowing one message to another agent for the session no longer lets every later one through.** The answer was kept as a rule for the message's kind, so every later `info`, `question` or `reply` went to any panel unasked, whatever it said. In `ask` mode each `send_message` now asks, shows whom it goes to and all it says, and offers no answer that outlasts it. See [Talking to other panels](doc/en/agent.md#talking-to-other-panels).
- **Allowing one `terminals send` for the session no longer lets every later one through.** The answer was kept as a rule for `send` alone, so any later keys typed into any of the agent's terminals ran unasked, past the checks `shell` goes through. A whole line typed into a shell at its prompt is now judged as the `shell` command it runs, under the `shell` rules; any other `send` — input to a program, keys that edit the line — asks every time, shows all it types and offers no answer that outlasts it. See [Terminal sessions](doc/en/agent.md#terminal-sessions).
- **Command hooks and the session's guards hold for subagents, headless runs and rewritten calls.** The hooks of `hooks.toml` did not run around the calls of a panel's subagents or of `termide --prompt`, so a guard hook could be got around by delegating the call; they now run there too. A subagent could also call a tool switched off in the Tools menu, and `/undo` did not restore the files it changed; it is now held to the panel's toolset, and its edits are kept for `/undo`. Arguments a hook rewrites go back through plan mode and the tools switched off in the session, which a rewrite approved by the hook used to skip. A hook that read nothing of a large tool result no longer holds the agent past its timeout. See [Hooks](doc/en/agent.md#hooks).
- **Permission cards show what a call does, and "allow always" saves the rule it shows.** A card about an MCP tool showed one of its arguments and "allow always" saved a rule for that argument's value; it now shows them all and saves `"*" = "allow"` for the tool, as documented. A `task` card shows the job as well as the agent, and an answer for the session trusts that agent's jobs; a `fork` card shows the work the new panel takes up; a rule on a skill's name holds whatever arguments the call passes. In `auto`, "allow always" is no longer offered for a rule the mode would set aside: the answer lasts for the session. See [MCP servers](doc/en/agent.md#mcp-servers).

### Performance

- **A long agent session no longer slows the panel while the agent works.** Each spinner frame copied every line of the session again, and each streamed piece of an answer laid out the whole answer anew. Now a frame lays out only what changed: the spinner, or the block being written, and of an answer only what came since its last finished paragraph or code block. On a session of 2,000 blocks a spinner frame went from 0.8 ms to a few µs, and a frame of a 40 KB answer streaming in from 2.5 ms to 0.3 ms.
- **A terminal's scrollback takes a fraction of the memory.** Each of its 10,000 lines was kept as wide as the screen, blank cells and all; a line is now kept up to its last visible cell. Ten thousand lines of `seq` in a terminal 66 columns wide took 9.8 MB and take 3.3 MB, and a full-width terminal saves more.
- **An idle termide no longer redraws for figures it does not show.** Every resource sample that moved used RAM by a megabyte redrew the whole screen, though the menu bar shows it in gigabytes; a sample now redraws only when an indicator would read differently, or the clock turns a minute.
- **Entering a reopened project no longer stalls on its agent sessions.** Each agent panel of a project read every session log of that project in full, twice, while the project loaded, so the first switch to a project with hundreds of logs froze the screen for several seconds. Session summaries — title, date, the `⏸` mark — are now kept while their log is unchanged, in memory and in a `summaries.json` index next to the logs, so a new run reads only the logs changed since; on 519 logs (365 MB) the first list after a start takes 14 ms instead of 0.7 s and 9 MB of memory instead of 140 MB. The logs that do need reading are read side by side.
- **Linux builds link with the toolchain's own linker.** The repository no longer forces GNU `ld`: x86_64 links with rust-lld, rustc's default since 1.90, and other architectures with the system's `ld` as before. Linking the binary took about 6.4 s with GNU `ld` against 1.0 s with lld; for packagers building from source, the only difference is the linker on x86_64. The developer guide shows how to use mold.
- **One crypto library instead of two.** SFTP's SSH ran on aws-lc while FTP's and the databases' TLS ran on ring; SSH now uses ring as well, which takes 0.7 MB off the binary and cmake off what building termide needs. Checked against OpenSSH with the ChaCha20-Poly1305, AES-GCM and AES-CTR ciphers and with ed25519 and RSA keys.

## [0.49.0] - 2026-11-05

[0.49.0]: https://github.com/termide/termide/releases/tag/0.49.0

### Added
- **CSV and TSV files open as a table.** `F3` in the file manager, Open…, a bookmark or a followed link shows a delimited file as a grid with column headers and a cell cursor; `Ctrl+E` switches to the source in the editor and back. The delimiter (`,`, `;`, `Tab`, `|`) and whether the first record is a header are guessed and switch from the status bar or the panel menu; a header click or `s` sorts a column — numbers by value — and `y` copies a cell, the menu a whole row tab-separated. The file is not loaded into memory: a background pass finds where its rows start and only the rows around the screen are read from disk, so a file of any size opens at once and scrolls, sorts and follows a scrollbar drag anywhere in it. See [CSV Table Viewer](doc/en/csv.md).
- **Terminal sessions for the agent.** `shell` takes `session` to run a command in a named terminal that keeps its directory, variables and background jobs between calls, and `background` to start a long command — a dev server, a watcher, a slow build — and return while it runs; a command in a terminal that outlives its timeout runs on rather than being killed. The new `terminals` tool lists the agent's terminals, reads what one printed since it last looked, types into one — text and keys by name — and waits for a text, for the shell to finish the command typed at its prompt (with its exit code) or for the output to settle before returning what came back (the screen, for a full-screen program), shows a terminal's screen, interrupts its command or closes it, so the agent can drive a REPL, a debugger or a prompt. A line a program redraws in place, such as readline's, reads as the screen shows it. The agent is reminded of its open terminals before each request. A terminal belongs to the agent session and ends with it: when its panel closes or switches session, when termide quits, or when a subagent's task is over; a subagent's terminals are its own. `[ai] max_terminal_sessions` caps them per session (10 by default). The panel's state strip shows each terminal with what it runs, and the status bar counts them; a click shows the terminal in a panel where you can type into it too, and closing that panel hands it back to the agent, still running.
- **Claude caches the conversation.** Claude caches a prompt only when asked, so an Anthropic connection now asks for automatic prompt caching, and so does an OpenRouter connection for Anthropic's models: each step of a run reads the conversation before it from the cache, at a fraction of the input price, and the status bar counts those tokens under `↻`. A gateway that refuses the field is asked again without it.
- **Termide names itself where usage is filed by app.** A hosted endpoint that keeps a breakdown of inference by the application that sent it — OpenRouter today — filed termide's requests under `Unknown`. A connection now names termide there: its name and address as the app, and its categories. This is **on by default**; a connection's page in the AI settings gains **Identify as Termide** (`app_attribution`) to turn it off, and the row appears only for an endpoint that keeps such a breakdown — a local llama.cpp, vLLM or Ollama ignores the headers, so there is nothing to switch there. The app's page at the service is shared by everyone sending that address and its usage shows in the open, so it is yours to switch off per connection.

### Changed
- **The agent's `bash` tool is now `shell`.** The tool that runs commands is named for what it does rather than for the shell behind it. termide renames it once in what it keeps itself: `[ai.permissions.bash]` in the global config and in rules granted for projects, `tools` in the global `ai/hooks.toml` and the global agents' `tools:`, the calls in session logs; an untouched `ai/tools/bash.md` is replaced by `ai/tools/shell.md` (an edited one moves there, with the new default beside it as `.new`). A project's own files are not rewritten — a `bash` left there is reported, and still applies through this release only. What changes for scripts: a hook's input names the tool `"shell"`, and an external agent sees termide's tool as `mcp__termide__shell`.
- **The agent runs commands in your shell.** `shell` and the agent's terminals use the shell terminal panels do — `terminal.default_shell`, or the one found on the system — when it is bash, zsh or fish, and bash otherwise; the tool's description names the shell to the model, and a terminal reads your startup file for it (`.bashrc`, `.zshrc`, `config.fish`). On Windows that is Git Bash where it is found.
- **An edited connection reaches the panels already open.** A connection changed in the settings used to apply only to agent panels opened afterwards; one already open kept answering on the endpoint, model and window it started on until it was reopened. Each open panel on that connection now takes the change, keeping its conversation; a run going on finishes on the old endpoint and moves when the turn ends.
- **The state strip keeps fresh launches in sight.** Above the input, the running subagents, the commands moved to the background and the agent's terminals each listed the oldest first and showed three, so whatever was just started was the first folded into `+N`. They now list the newest first and show five before folding the oldest away; the queued messages still run in the order the agent takes them.
- **A tool name no tool goes by is reported.** A name in an agent's `tools:` or a hook's `tools`, and a config's `[ai.permissions.<tool>]` table, that names no tool used to apply to nothing in silence; it is now reported under the agent's banner or among the config warnings. MCP and plugin tool names and wildcard patterns are taken as they are.

### Security
- **Commands are judged in the syntax of the shell that runs them.** In zsh a glob qualifier such as `*(e:'cmd':)` and an expansion flag such as `${(e)x}` count as substitution and ask; in fish `(cmd)` is a command substitution, and a fish command the rules cannot read as a whole — `switch`, `function`, an escape such as `\x41`, a here-document — always asks and gets no rule.
- **Three ways to slip a command past the look-only check are closed.** The agent's commands that only look ran without asking, and a few that run something passed for them: bash 5.3's `${ cmd; }` and `${|cmd; }`, which run a command as `$(…)` does; an array subscript in `test -v`, `[ -v ]` or a `[[ … -eq … ]]` comparison, which bash evaluates and substitutes in even within single quotes (`test -v 'a[$(cmd)]'`); and an option of `find`, `sort`, `rg` and the like written with quotes or a backslash inside it (`find . -del''ete`). Each of them now asks.
- **A variable's value is not run as code without asking.** bash evaluates some values as arithmetic or a prompt and runs the substitutions in them — an operand of `[ … -eq … ]` and the like that is not a number, the variable of `test -v`, `${!x}`, `${x@P}`, a subscript or substring offset given by a name (`${a[i]}`, `${s:i}`) — and a terminal session keeps the values an earlier command set. These now ask, so `[ "$n" -gt 3 ]` asks too.
- **SSH and SFTP on russh 0.65**, past the advisories against 0.64: agent signing without confirmation, unbounded allocations on crafted `EXT_INFO` and `CONSTRAIN_CONFIRM` messages, a channel stall on a zero maximum packet size, and Pageant frame buffering.

### Fixed
- **OpenRouter models showed by id and on the fallback window.** The **Model** chip now lists each model by the name OpenRouter gives it beside its id, and `Context:` adopts the model's `context_length`, as it does vLLM's and omlx's `max_model_len`, instead of the configured fallback.
- **The settings listed a CLI agent's models by their ids.** The model dropdown of a Claude Code, Codex or Gemini CLI connection, and the field showing the chosen one, now show the names the agent gives its models; the id is still what is stored. A dropdown is also wide enough for its longest option instead of cutting it.
- **Codex's commands and edits came through half-described.** Codex sends a command as its title or a word list, names the file of a read or an edit only in its locations or diff, and asks permission for an announced call by its id alone; such calls showed without their command or path, and `auto` judged the permission requests blind. They now carry what they run and touch, and are judged as the edit or command they are.
- **Gemini CLI's spending was miscounted.** Its cached input was counted twice and its thoughts left out of the output; the session's totals now count them as for the other agents.
- **A Codex or Gemini CLI thought showed its subject with asterisks.** The bold subject that heads each thought, folded headline included, now shows without its marks.
- **A streamed tool call kept one identity only when its id came first.** From an endpoint that sends a tool call's name before its id, the call's start went out under a stand-in id while its arguments and its end carried the real one. All three now carry the same id, and the message keeps the server's.

## [0.48.0] - 2026-10-31

[0.48.0]: https://github.com/termide/termide/releases/tag/0.48.0

### Added
- **Perforce, built in.** termide carries a Perforce plugin: nothing to download, the same on Linux, macOS and Windows, with `p4` on `PATH` all it needs. It is off until turned on, in Settings → **Plugins** or as `[plugins.perforce]` with `mode = "on"` in the global config; `mode = "opt-in"` leaves it to each project, whose `.termide/config.toml` turns it on with `enabled = true`. The status bar tells where the file in the editor stands: `p4: #3/5 (out of date)`, `p4: edit #5/5 · change 1234`, `also opened by …`, `locked by …`, `not in depot`. `Ctrl+E` in a read-only file opens it for edit, asking first when someone else has it open and refusing when it is locked; turned off in a file you have opened, it asks whether to keep it opened or revert it, and with unsaved changes whether to save or discard them. `Alt+G` in a project outside git lists the opened files by changelist in a tree of folders, with git status's keys: `Enter` or `F4` opens a file, `F3` shows its diff in the diff panel, `Backspace` reverts it, `Space` lists what can be done with it, and `Enter` on a changelist submits it — the default one from a dialog that takes the description and the files to send. The command palette opens a new file for add, shows the file's diff and syncs the workspace in a terminal. Opened files take their colour in the file manager, lines changed against the depot are marked in the gutter as for git, and the agent gets `opened`, `diff` and `edit` tools. A plugin of the same name in the plugins directory takes its place.
- **Plugins can stand in for another version control.** `files/status` colours files in the file manager in git's colours, the folders above them included, and `editor/base` gives the text the gutter marks changes against; git still comes first in both, so they fill in only where git has nothing to say. `file/will_edit` hands `Ctrl+E` to a plugin first — turning editing on in a file that is read-only on disk, or off in a writable one — so it can check the file out or revert it and have unsaved work saved or discarded. A command with `"replaces": "open_git_status"` runs on `Alt+G` in a project outside git. A plugin's panel may be a `list` — groups of rows with actions, run with git status's keys, rows with a path in a tree of folders, buttons under them — or a `diff` shown by the diff panel, and `window/dialog` asks in one window made of a message, a text field, a list to pick from or tick, and up to six buttons.
- **API keys in the password vault.** A connection's page in the AI settings has an **API key** field: the key typed there goes into the encrypted vault under the connection's name, never into `config.toml`, and the field shows only whether one is stored. A variable named by `api_key_env` still comes first. A key in a locked vault asks for the master password when a request needs it. Renaming a connection moves its key, deleting it removes the key. A key pasted into `api_key_env` by mistake is shown masked with a warning and moves into the vault in one step. A run from the command line cannot unlock the vault and needs `api_key_env`.
- **Who spent a session's tokens.** The agent panel's session info (`F3`, `/usage`) breaks the tokens down by who spent them — the conversation, subagents, the `auto` reviewer, `recall`'s solver, summaries, the `/goal` judge, `/handoff`, and what Claude Code spends inside itself — and by model, with the share the cache served and, where the provider reports it, the output spent reasoning. It also shows what fills the context — system prompt, tool definitions, skills, tool output, conversation, summary, and what a CLI agent holds of its own — and what each tool's results cost while they stayed in it. The figures come from the session log, so a reopened session shows them, the status bar's totals continue from what the session had spent, and a fork counts only its own.

### Changed
- **Claude Code and Codex review on their cheapest model.** With no reviewer named, the `auto` mode reviewer of a Claude Code or Codex session ran on the session's own, usually frontier, model, about a third of the Claude Code spend termide drove. It now runs on the cheapest model the CLI offers — Haiku for Claude Code — or on the session's when it offers none; a reviewer named in `[ai.auto_reviewer]` or on the connection still wins. Its calls also use Claude Code's five-minute cache rather than the twice dearer one-hour one.

### Fixed
- **A reopened agent session shows its whole conversation and how full its context is.** Reopening a session, or restarting termide, showed only what its last compaction left — the summary posing as your first message — and put the context at 0 until the next reply. The panel now shows every block, with the compaction's notice where it happened, and the context's fill as it was.
- **A Claude Code or Codex reviewer's tokens are counted.** The `auto` reviewer, `recall`'s solver and the `/goal` judge run on Claude Code or Codex reported nothing spent, so the session's totals left them out.
- **Leaving edit mode asks about unsaved changes.** `Ctrl+E` or a click on `Edit: Yes` with unsaved changes switched the editor to viewing and kept them out of sight, in the hex editor too, so closing it later could lose them. It now asks: save and view, discard and view, or keep editing.
- **An open file follows its write permission.** A file opened read-only stayed read-only in the editor after something outside made it writable, `chmod +w` or a version control checkout, until it was reopened. The editor now follows the permission when the file changes on disk, both ways, except over unsaved work; `Ctrl+E` overrides it until it changes next.
- **An external agent that exits at once says why**, with the last line it printed, instead of "Broken pipe".
- **The agent's write into a pipe or a device no longer fails on Linux** after the data went through.

## [0.47.1] - 2026-10-29

[0.47.1]: https://github.com/termide/termide/releases/tag/0.47.1

### Security
- **A crafted zip archive can no longer write outside its destination.** The zip library termide unpacks archives with read an entry's local and central headers inconsistently, so a crafted `.zip` could pass the checks and overwrite files outside the folder it was unpacked into (zip 9.0.0–9.0.4). It is now on a fixed version.

## [0.47.0] - 2026-10-29

[0.47.0]: https://github.com/termide/termide/releases/tag/0.47.0

### Added
- **An agent stops what it set going.** A task handed over in the background ran to its end even when the agent no longer needed it — the plan had changed, another source had answered — and so did a delegate or command Claude Code had moved to the background to take your message: only you could stop them, from their row's `✕`, and asked to, the agent could only say it had no way to. The new `jobs` tool lists what the agent set going that still runs — background tasks, tasks parked at a limit, calls moved to the background — each with its id, what it is and how long it has run, and `stop` stops one of them without asking you, since it is the agent's own work; no answer then comes from it, so the agent is not woken for nothing. The steps read `& Listing background work` and `& Stopping <id>`. A `/goal` or `/loop` stays yours. `jobs` comes with `task`.
- **A diagram wider than the agent panel pans sideways.** A ```` ```mermaid ```` diagram in an answer wider than the panel was cut at its right edge, with no way to see the rest. Its rows now stay whole, with a scrollbar under it; the horizontal wheel or `Shift`+wheel over it, a click or drag on its scrollbar, or `Shift+→`/`Shift+←` with its answer picked in the chat pan it, while the `┊` bar stays put. A diagram that fits looks as before.
- **Writing to an agent that waits on a delegate reaches it at once.** A message typed while the panel's agent waited on a `task` call sat in the queue until the delegate finished, however long that took, so telling the agent the task no longer mattered came too late. Now the task moves to the background: the call returns with the task's id, the task gets its row above the input, and its answer comes later as a message, so the agent reads your message straight away and can stop the task with `jobs`. Past the limit of messages agents pass one another without you, the task stays waited for.
- **Destination paths picked from a directory tree.** Copy, move, pack, unpack and Save As ask for their destination in one path field whose dropdown is a directory tree: `Tab`, a click or the arrow opens it, `↓` enters it, `Enter` keeps the path and `Esc` rolls it back. An untouched field lists the panels' directories, then the destinations confirmed recently in the project (`recent`, kept until termide quits, never written to disk), then the drives or mount points (`drive`); an edited one lists the directory its text names, filtered fuzzily by the tail. Moving through the tree writes the path into the field, keeping a single file's name; the tree creates, renames and deletes empty directories and shows hidden ones with the file manager's keys. Pack picks the archive format on a row that swaps the extension.
- **Pictures in the agent transcript.** A picture `read` returned shows under its call, even folded, and one you pasted shows inside your message, drawn with the terminal's graphics (Kitty, Sixel, iTerm2, or half blocks), centred and no larger than half the panel's height or width, whichever is more. It is drawn only while all of it is on screen, and on Sixel and iTerm2 only once it stops moving, so scrolling stays fast. An external agent's view shows the pictures termide's tools return too.
- **Long diagrams and written pages fold to a card.** A Mermaid diagram taller than half the agent panel shows as a one-row card until its answer is unfolded by hand. A `write` of an HTML, Markdown or Mermaid file adds a card under its headline: a click or `o` opens the file in its viewer, `Alt`+click outside termide.
- **An agent debugs commands that take parameters, and steps without asking.** `debug` `start` refused any command with `params`; it now takes values by name, the rest keep their defaults, and each must fit its field. Stepping, pausing, stopping, breakpoints and frames ask no one outside plan mode, since the launch was already decided; `start` and `evaluate` stay with the rules, which now see what runs (`start debug-server`, `evaluate <expr>`) rather than the bare action. A `debug` call is headed with its localized action — `→ Debugging debug-server`, `● Setting breakpoint src/main.rs:42` — instead of raw JSON.
- **SFTP checks server keys and follows ssh_config.** Every server key used to be accepted, so anyone on the network path could pose as the server and take the password. Keys are now checked against `known_hosts` before anything is sent; an unknown host shows its key type and SHA256 fingerprint with **Accept and remember**, **Accept once** or **Cancel** (preselected), and a changed or revoked key is refused, naming the `known_hosts` line and the `ssh-keygen -R` command. `ssh_config` is read as OpenSSH reads it — the user and system files, first value wins, `!` patterns, `Include` — and an `sftp://` host may be a `Host` alias whose `HostName`, `Port` and `User` apply. `ProxyJump` is followed as `ssh -J` does, each jump host checked and logged in to with keys or the agent only; `UserKnownHostsFile`, `GlobalKnownHostsFile`, `HostKeyAlias`, `HashKnownHosts` and `StrictHostKeyChecking yes` are honoured, and `%h`, `%p`, `%r` and the other tokens are expanded.
- **A crashed language server restarts.** A server that died stayed dead until termide restarted. It is now restarted up to three times within three minutes, every open document sent to it again, the editor title reading `(restarting)` meanwhile. **Restart language server** in the command palette and the editor's menu restarts it at once — also one that failed to start, say with its binary installed afterwards.
- **`ESC 7`, `ESC 8` and `ESC c` in the terminal.** The terminal panel saves and restores the cursor with its style, and resets the screen while keeping the scrollback; escape sequences with intermediates such as `ESC # 8` are no longer taken for their final byte.

### Changed
- **`termide --detached` attaches to the instance it starts.** Working in a detached instance took two commands, `termide --detached` and then `termide --attach`, for what is nearly always one intention. It now starts the instance and attaches straight away, the way `tmux new` does, and has the short form `-d`; `Alt+D` or a dropped connection leaves it running as before, and the client prints the `--attach` line to come back with. `--detached --no-attach` keeps the old behaviour, starting the instance and printing its id, for scripts. Without a terminal to attach from, a plain `--detached` is refused before anything starts, and says to add `--no-attach`.
- **The last run's projects reopen at launch.** Getting the working set back took `termide --restore` or a trip to the Projects menu after every start. Now every launch does it: the directory started in becomes the current project, joining the set when it was not in it, and the last run's other projects open in the background around it, loading when first entered. Unlike `--restore`, an agent's unfinished work in them — a failed request to try again, a goal to go on with — waits until its project is entered, so a plain `termide` sets nothing going on its own. Projects another instance has open stay with it, and those reopened are taken only when they first load, so a second `termide` can still start in one of them; the first then shows it crossed out. `general.restore_projects` (**Reopen the last run's projects** in Settings → General) turns it off, and `--no-restore` skips it once; `--restore` still restores with the setting off and starts where the last run was. A launch given a path — `$EDITOR`, `termide <dir>` — restores nothing.
- **A project is open in one termide at a time.** Two instances with the same project saved its layout over each other, ran its language servers twice, and both tried again the agent requests it left failed. Opening, creating or moving a project onto a directory another instance has open is now refused, and the status line names that instance — its pid, or the detached instance to attach to. Starting `termide` in such a directory stops before the UI with the same message; when a detached instance has the project and the launch has a terminal, it attaches to that instance instead, so `cd project && termide` gets you back into it. Reopening the last run's projects leaves out those another instance has. The project is let go when it is closed or its termide ends, a crash included, since the operating system holds the lock. `$EDITOR` launches, `--prompt` and `--recall` take no project and are never refused.
- **A panel's pause and stop reach every delegate.** A pause now also holds the delegate the run is waiting on, and an external agent's delegate has its turn cut short and carries on in its own session once the pause is lifted, so nothing "keeps running" behind a pause. Stopping the run stops every task it handed over, background ones included; their answers wait for your next request instead of starting a turn.
- **Syntax highlighting follows edits instead of starting over.** Each keystroke re-parsed and re-highlighted the whole file on the UI thread — about a second per key in an 820 KB Rust file. Every language, those with embedded languages included (HTML, PHP, Markdown, JavaScript, Lua, Nix, Haskell), now re-parses only what the edit touched and highlights only what is on screen: about a millisecond per key in that file. Files up to 2 MiB (was 1 MiB) are highlighted as a whole, and an escape inside a string no longer resets the rest of the string to the default colour.
- **Closing the terminal keeps unsaved changes.** A closed window, a dropped SSH connection, `SIGTERM` or `termide --kill` ended termide on the spot, losing unsaved edits and the layout. It now shuts down as on quit, first keeping every unsaved change, which reopens on top of the file at the next start; it exits with 128 plus the signal number. A failure of the main loop exits with status 1 and its error on stderr, so `EDITOR=termide git commit` notices.
- **The agent's look-only commands are judged more strictly.** A command let through unasked as look-only now asks when it reads outside the project — through a path, a glob, a symlink, a loop variable or a tree walk that follows links — or when its `sort`, `rg` or `git` options can run a program; file tools are judged by where their symlinks lead, and every edit under a `.git` directory asks outside the `all` mode. Shell parsing gained `&`, backquotes, plain `$` and loops that change directory. A project's MCP server is approved only as shown, and its approval lists the environment, headers and OAuth client it would receive.

### Fixed
- **A message typed while an external agent compacts no longer aborts the compaction.** It was steered into the turn at once, which aborted the compaction Claude Code had just started, and Claude Code ran it again later. The message now waits for the compaction to end, then joins the turn.
- **An older Claude Code adapter's compaction shows as a compaction.** An adapter that reports it as a "Compact conversation" step showed a nameless `think` block; it now shows as a compaction, without a summary, so the log keeps the history whole.
- **The notice after an external agent's compaction reads naturally.** It said "kept the last 0 messages"; a compaction that keeps nothing verbatim now reads "compacted N tokens into a summary".
- **An agent's debug launch bound to fail fails at once.** A `debug` `start` of a command that does not exist, runs a command-line debugger, takes `{file}` from the focused panel or is given a parameter it does not declare or a value its field could not hold was put to you or to the `auto` reviewer first — some 16 seconds of review — and only then refused. It is now refused before anyone is asked, with the same reason.
- **A Python debug command's parameters reach a program run in a terminal.** debugpy gave a program it started in a terminal panel termide's environment, not its own, so a command's `TERMIDE_PARAM_*` values reached the adapter and never the script. They now go with the launch. lldb-dap, GDB and Delve already handed them down.
- **A message between agents reaches the session it is for, not whatever its panel shows.** Agents wrote to a panel by its number, so an answer meant for a session you had left — gone back to the session list, or opened another — started a new session in that panel, or landed in an unrelated conversation. `agents` now lists the open sessions, each with its id, agent, state, directory and panel, and `send_message` writes to a session: to the panel it is open in now, wherever that is; when it is open in none, the message waits in its log, no new session starts, and the sender is told so. Opening that session again says how many messages wait, and they go with your next request there. A background task's answer goes to the session that handed it over the same way. A message sent reads `& Asking session 1a2b3c4d · …`.
- **A judge that echoes its instructions no longer ends a `/goal`.** The verdict was taken from the first line that opened with a verdict word, so a weak judge model repeating its prompt — "`DONE` if the goal is fully achieved" — dropped the goal silently. The verdict word must now stand alone on the first line of the answer, with at most a `:` or `—` and the reason after it; anything else counts as a failed check, which is tried again and then pauses the goal. The judge's prompt no longer opens lines with verdict words for it to echo. Every judge answer is written to the session log (`goal_verdict`: the verdict, its reason or why the check failed, and the raw answer), and a session whose goal was reached or found out of reach shows that notice again when reopened.
- **Saving never leaves a half-written file.** The editor, the agent's `edit`, `write` and undo, the layout and the unsaved-buffer backups wrote in place, so a crash or a full disk could truncate the file; they now write a copy beside it and rename it over, keeping symlinks and permissions. A file with a few CRLF lines keeps the line ending most of its lines have, instead of turning wholly CRLF. A layout that cannot be read is set aside as `session.toml.broken-<time>` and its unsaved buffers recovered, rather than overwritten by the default layout. An agent session log cut mid-line by a crash reads whole again.
- **File operations keep what they replace until they succeed.** An approved overwrite truncated the destination before copying, and a cancelled or failed copy then lost the original; copies now land beside it and replace it only when complete. Local copies keep modification times and directory modes, a cross-volume move on Windows falls back to copy and delete instead of failing, and two remote-to-remote transfers no longer share and delete each other's temporary directory. Save As of a remote file leaves a plain local file, where the next save uploaded a stale copy over the remote original. The hex editor no longer overwrites an earlier `.bak`.
- **Symlinks and odd names no longer turn operations against other files.** A recursive SFTP delete followed a symlink to a directory and emptied its target; archive extraction could be made to write outside the destination through a chain of links. A file whose name is not valid UTF-8 was handled as a different file, and git status broke for the whole repository on such a name or showed a staged rename as an unknown entry. A dangling remote symlink was taken for a free name, skipping the overwrite question.
- **Nothing typed into a shell runs more than it names.** A directory with a control character in its name, picked in the directory switcher, could erase the line and run a command; control characters are now escaped for bash, zsh, ksh and fish, and the line is refused, with a message, for shells that cannot escape them. Running an executable from the file manager quotes its path. A database panel's password no longer goes into the saved layout, and a termide started in a detached instance's terminal no longer takes itself for the hosted one.
- **The terminal panel's emulation.** A resize could panic the reader on a saved cursor; shrinking lost the prompt line, and growing back left the content pushed up — lines now go to and return from the scrollback as in xterm. Edit sequences without a count (`dch1`, `il1`), and `IL`/`DL` at the scroll region's edges, act as specified. A stalled synchronized update froze the panel for good, an unterminated OSC string grew memory without bound, a program that stopped reading its input froze the whole UI, a ringing loop flooded the host terminal, and a shell that exited by itself stayed a zombie.
- **termide stays responsive.** Holding a key or moving the mouse froze terminal output, agent streaming and file operations until input paused. `direnv` ran on the UI thread, freezing the screen for seconds with nix-direnv, and mangled backslashes in its values. Undo and redo no longer read the file from disk to tell whether the buffer is back at its saved state. Watching was reworked: closing one of two panels on the same repository no longer stops watching it, visited directories are let go, a new `target/` or clone is walked off the UI thread and its ignored directories left alone, nested repositories keep their watches, and worktrees and submodules hear their own git changes.
- **Language servers and debug adapters cannot hang or crash termide.** A message claiming a huge length aborted termide, and is now a protocol error. A dead language server stayed `Running` and leaked a thread per request, and one that ignored shutdown froze quit and project close; requests now fail fast and shutdown is bounded. A debug session no longer looks busy on requests that will never be answered.
- **The agent's tools stay within bounds.** `read` of a huge file loaded all of it; `bash` held all output in memory; reading `/dev/tty` or a pipe stole termide's keys. Reads now stream only the requested lines, `bash` keeps a bounded tail and spools the rest to the log, terminals and devices are refused, and an external agent starts off termide's terminal.
- **Search and replace in the editor with combining characters.** Replacing a literal match of `नमस्ते` or `👍🏽` ate text after it, and a case-insensitive `i` matched inside `İ`; matches are now measured in graphemes and mapped back to the line.
- **SFTP without a user in the URL** listed the home directory as the local user over a new connection; it now keeps the login's own.
- **Clicks and drags on the dividers between panel groups** missed where the dividers are drawn when the groups were squeezed.
- **The Windows menu shows the agent's shortcut.**

## [0.46.0] - 2026-10-26

[0.46.0]: https://github.com/termide/termide/releases/tag/0.46.0

### Added
- **`{file}`, `{line}` and parameters right in a command's line.** A command reached its parameters only as `TERMIDE_PARAM_*` environment variables, so running `p4 edit` on the file at hand took a form, a typed path and `"$TERMIDE_PARAM_FILE"`, which PowerShell and cmd do not even read. A `{name}` in `command` or `build` is now replaced before the command runs: by the parameter of that name, or by what the focused panel has — `{file}` and `{line}`/`{col}` of the editor's cursor, `{file}` under the file manager's cursor and `{files}` it has selected, `{dir}`, and the `{project}` root. `command = "p4 edit {file}"` is the whole command. A value is always taken literally, wherever its placeholder stands — bare, in single quotes or inside a double-quoted string — quoted by the rules of whatever reads the line: sh for background and report commands, the terminal's own shell (sh, fish, PowerShell, cmd) in terminal mode, one word per value for a debugger's program; a file named `$(rm -rf ~).c` is only a name. Without a value to give — a terminal focused, a remote file, `{line}` outside an editor — the command does not run and says what to focus. Only these names are replaced: `awk '{print $1}'`, `{{.Name}}` templates, brace expansion, `${VAR}` and a placeholder escaped for the shell stay as written, and the environment variables stay too.
- **A delegate stopped by a limit waits it out.** A delegated task that hit a quota, rate or transient limit answered its call with the limit's text, and the work was lost to the agent that handed it over. It now parks: its row above the input shows `⏸`, the delegate and when it goes again, and it wakes by itself at the reset, when you ask, or when the panel's connection has changed — so a subscription that ran out and was swapped for a local model picks the work back up from its own log. The delegating agent is told the task is parked and will report back, so it does not hand it over again. With `on_limit` asking, a card offers to try now or give up; giving up tells the agent the task did not finish. After six tries the limit reaches the agent, naming the connection and the reset. A failure that waiting does not cure — auth, a bad request, an overflowing context — is answered at once as before.

### Fixed
- **A theme or language picked from the menus holds across projects.** In a project with its own settings file the choice went into that file, so every other project opened with the old one and the choice seemed lost on a switch. The menus now save it globally; a per-project theme is still set in the settings with Stored: Project.
- **Git selectors show which repository and branch they hold.** Long repository paths and branch names share their start (`github.com/team/`, `feature/`) and differ at the end, yet were cut at the end. They now keep the end behind a leading `…`. The repository selector also takes what a short branch leaves instead of stopping at half the header, and every git dropdown is as wide as its widest option, within the panel.
- **A word wider than the row wraps instead of being cut off.** A long URL in an agent prompt or a path in an answer or a Markdown file ran past the edge. It now breaks onto rows of its own; copied, the rows join back without a space, and a link stays clickable on every row it spans.

### Changed
- **The name is written Termide** throughout the documentation, the READMEs and the program's own texts, where it was TermIDE.

## [0.45.0] - 2026-10-21

[0.45.0]: https://github.com/termide/termide/releases/tag/0.45.0

### Added
- **A panel's pause holds the delegates it handed over.** Pausing a panel stopped only its own loop: a delegate ran to the end of its task and a background one ran on untouched, so the panel stood at `‖` while its work went on behind it. Each task now holds before its next request or call and goes on where it stood when the pause is lifted — by `/continue`, `[▶]`, or a withdrawn pause; giving up the paused run and stopping it free what was held too. The pause's row in the state strip counts them (`‖ Paused · 2 waiting`), and a view of a held delegate says so on the rule above its buttons. A delegate run by an external agent runs its own program, which no pause can hold: it keeps going, is counted apart (`· 1 keeps running`), and only stops.
- **Delegated tasks survive termide closing, and are carried on by the panel that delegated them.** A delegated task's log now records its run's start and end, `paused` when the task stood at its panel's pause, so a task termide quit upon reads as unfinished and shows `⏸ &` in the session lists. The panel that delegated them is the one to carry them on, so it keeps them in view rather than opening panels: each unfinished delegate holds a row above the input (`& task · find the loader · search — unfinished`), and clicking the row opens that session, where its own card asks. No delegate's panel opens by itself. **Continue** on the carry-on card carries the panel's own work on and, with it, every delegate it left behind: each runs again out of sight under the `task` call that handed it over, taking its steps back from its own log — what it did stands there, so it goes on rather than starts over — and answering the panel that delegated it when it is over; its permission requests come to that panel as cards. A panel with nothing of its own left unfinished asks about its delegates alone, and there **Continue** starts only those. **Decide later** leaves the rows and the tasks in the session lists (`F6`); a delegate that cannot be carried on there says so in the panel that asked.
- **Commands that run from the project root.** A command ran in the directory of the focused panel, so the same line meant something else after every navigation: `cargo test` tested one crate from a deep panel, `./scripts/deploy.sh` found nothing at all. `cwd = "project"` in `commands.toml` runs it in the project root whichever panel is focused, in every mode, the terminal included, with direnv resolved from there; left unset it follows the focused panel as before. The command's create and edit form has a **Run from the project folder** box for it, so the file no longer has to be edited by hand. Where a command runs is part of what its approval covers, so moving a project's command to another directory asks again.
- **A project's repositories as the tree they live in.** A project that is a folder of checkouts grouped by host and team listed its repositories in one flat list by folder name, so two `crm` checkouts could not be told apart. The repository dropdown of the git panels now draws the tree with the file tree's lines: folders as dim rows that fold with `Enter`, `←`/`→` or a click, and the repositories under them; opening it reveals the current one. A folder named like the repository inside it adds no row, and a project whose repositories all sit directly under it stays flat. The closed selector shows the path inside the project, and the filter matches it, so typing a host or a group finds what is under it.
- **An agent delegates to a copy of itself.** `task` was offered only when there was another agent with termide's own loop to hand work to, so a lone `default` agent, as in a fresh setup, had no `task` at all. Every such agent can now hand a task to a fresh copy of itself: a clean context for a search, or work running in the background. A delegate still gets no `task` of its own, so delegation does not nest.
- **Web search without a browser.** `web_search` was offered only with a Chrome-family browser to run the search in, so where none runs — Termux, a server without a GUI — the agent had no search at all. Without the browser the engine's results page is now fetched over plain HTTP, as `fetch` does, so the tool is offered whenever an engine is set. DuckDuckGo, the default, works this way; an engine that builds its results with JavaScript (Google, Bing) returns none, and the call says so.
- **Watch a delegate at work.** A task running out of sight showed only a few lines in its block until it was over. `o` on its block, or a click on its row above the input, now shows a view of it over the layout, so that no column moves: the delegate's steps as its session log gains them, and the permission requests and questions it puts to you while the view is up. It ends in a row of buttons with their keys: **In a panel F9** moves the view into a panel of its own, **Take over Ctrl+T** takes the task over and **Stop** stops it, each of the last two after a confirmation, and **Close Esc**; a panel following a task has `[✎]` and `[■]` on its prompt's border instead. Like a modal, the view holds the window while it is up; `Esc` closes it and the task goes on; once the task is over, the view shows it as it ended, and in a panel its session opens to go on talking to.
- **External agents as delegates.** An agent with a `command` was never among those `task` could hand work to, and the docs' "only in a panel" had no way in. It is now listed with the others, and its task runs out of sight like any delegate's: its own program, started for the task and ended with it, with its own tools, its progress in the task's block, its session kept, and its permission requests put to you in the delegating panel.
- **All running subagents, on a click.** Past three running subagents the strip above the input showed `& +N` and nothing more. A click on it now shows them all, with a `& ▴` row after them that folds them back.
- **Plugins.** A program copied into `plugins/<name>/` beside the global `config.toml`, with a `plugin.toml` naming it, runs in the background for each open project and speaks JSON-RPC on its stdin and stdout: it hears files opened and saved, adds commands to the palette and the Commands menu, shows items in the status bar, opens panels of its own drawn from the Markdown it sends (a `plugin:<action>` link is a button back to it), asks in termide's windows — a question, a choice, a line of text, a form — headed with its name so that none passes for termide's own, marks lines in the editor beside the language servers' diagnostics, reads and edits the project's open buffers (an edit is one undo step), opens files and terminals, hears focus, change, close and git events, gives its commands keys of their own, notifies, and gives the agent tools that report progress. It may answer completion, hover, code actions, go-to-definition and references in the editor beside the language servers, or for a language without one; it may edit a file before `Ctrl+S` writes it (`file/will_save`, formatting on save) and hear an agent's runs start and end. The palette shows the plugins' state, reads the plugins directory again and restarts a plugin, and the settings have a Plugins tab for their modes and the project's switches. The global `config.toml` gives each plugin a mode — `on`, `opt-in` or `off` — and a project's `.termide/config.toml` can only switch it within that mode, so no repository wakes a plugin you did not allow. A plugin that keeps crashing is restarted with backoff and given up on after three crashes in a minute. See `doc/en/plugins.md`; `examples/plugins/` holds a small Python library for writing plugins and three plugins built with it.

### Removed
- **`subagent_run` and delegated tasks in panels.** Where a delegated task ran was a setting (`[ai] subagent_run`, **Delegated tasks run** in the settings, `subagent_run` in an `AGENT.md`): out of sight, in a free agent panel, in one opened for it, or as a card asked. Every delegate now runs out of sight, asks you what its rules leave open in the panel that delegated it, and is watched in a panel you open on it when you want to, so the setting, its card and the panel a task took over are gone. The key is ignored in `config.toml`; in an `AGENT.md` it is reported as a key termide does not read.

### Changed
- **Repository discovery stays inside the project.** Nested repositories and submodules are now looked for three levels under the project root instead of two, so a layout like `<project>/<host>/<group>/<repo>` lists its checkouts where it listed none. A repository that contains the project — a dotfiles repository over the whole home, a parent monorepo — no longer joins the git panels' list once the project's own repositories are found, where it could become the default one; it stays when nothing at or under the root is a repository, as for a project opened at `repo/src`.
- **Git network failures name the repository and the server.** A failed fetch, pull or push said only `git fetch failed`; with many repositories on different servers in one project, it now says which: `git fetch services/api (gitlab.corp): …`.
- **Background tasks run out of sight.** A `task` handed over in the background took an agent panel, a free one or a new one beside the others, and changed the layout for as long as it ran. It now runs out of sight as a task the call waits for does, and has a row above the delegating panel's input — the delegate, the task, what it did last and its time — whose `✕` stops it, after a confirmation, and whose click shows a view of it. Its cards stay up when the delegating panel's own run stops, and closing that panel or its project stops its tasks, after a confirmation that counts them. The panel's session stays while they run, as it does during a run: a new session, another one opened or a switch of model or agent waits for them.
- **A project's MCP server is approved with a tick in the toolset list.** A server waiting for `/trust` had a `[✓]` button at the right end of its heading, which closed the list as it approved. Its heading now has a checkbox of its own on the left, unticked (`[ ] MCP: ext`); ticked, it is approved at once and the list stays open: the server connects and its tools appear under the heading, on, even if the session had switched them off. The buttons that remain — `[↻]`, `[⇥]`/`[⇤]` — no longer close the list: they do what they say and the list stays open, brought up to date.
- **Every running row of the strip stops from its `✕`.** Only a task handed over in the background had a `✕` on its row above the input; a subagent the agent waits on and a command the agent moved to the background could be stopped only by stopping the whole run, or for a subagent from a view of it. Each of them now has a `✕` that stops it alone after a confirmation, worded alike wherever a task is stopped: it names the delegate, as the view's **Stop** now does too.
- **A delegate asks you instead of being refused.** A delegated task running out of sight could do only what the rules and the mode already allowed: anything that would have asked was refused, though you were right there in the panel that delegated it. Its permission requests now come to that panel on the usual card, headed `& <delegate> ·` as its questions are, for termide's own loop and for a copy of Claude Code alike; only a `termide --prompt` run, with no one to ask, still refuses them. Delegates working side by side ask in turn, one card at a time, where a second question at once used to be turned away. What you grant a delegate for the session holds for its task alone, and "always" is not offered it.

### Fixed
- **A restored git panel sees the whole project.** The git panel a saved layout reopened at startup listed the one repository it was saved on, with neither the project's other repositories nor the tree they sit in; only a panel opened from the menu had them. It now finds them as a new one does, and keeps its repository chosen.
- **Scrolling up the repository and branch lists no longer jerks.** The lists kept the cursor pinned to their bottom edge; the window now stays put and moves only when the cursor leaves it.
- **A Claude Code panel's delegate could not be watched.** In a panel on Claude Code a click on a running task's row, or `o` on its block, did nothing: termide's tools serve Claude Code over MCP, which gave each call an id of its own, so the task was registered under an id its block did not have. A call now takes the id the agent announced it by, and a view of the task opens as it does in a panel on termide's own loop.
- **An external agent that fails to start says why.** When its program went away at once — `npx` refusing to run an adapter whose cached copy had lost its executable bit, a missing login, a crash — the panel, a delegated task or the auto mode's review showed only `initialize: the agent closed the connection`, and the reason went to the log at `debug`. The failure now ends with the last line the program printed, as a debug adapter's does: `initialize: the agent closed the connection: sh: …/claude-agent-acp: Permission denied`.
- **The `Tools` chip agrees with the list.** A session that had switched off the tools of an MCP server took them all off the count, offered or not: resumed while that server had not connected — a project's server waiting for `/trust`, one gone from the configuration — it showed `0/25` with every box in the list checked. The chip and the banner now count the list's items and the checked ones among them.
- **`install.sh` on systems without glibc.** The installer always picked the gnu build on Linux, which needs the system's glibc loader; where there is none — a 32-bit Raspberry Pi OS booted with a 64-bit kernel (`arm_64bit=1`), Alpine, NixOS — the installed binary failed with "No such file or directory". It now checks for the loader and installs the fully static musl build when it is missing.
- **The system monitor shows small amounts of RAM in megabytes.** Below 2 GB it now reads in MB: a board with about 0.9 GB showed `RAM 0/1GB`, since whole gigabytes rounded the total up and the usage down.

### Security
- **Distrusted emSign certificates are refused.** The TLS stack termide uses for HTTPS and FTPS — the agent's connections and web tools, the FTPS file manager — could accept a certificate chain through distrusted emSign intermediates, whose private keys are now public (RUSTSEC-2026-0381, RUSTSEC-2026-0382). It now rejects them.
- **A project's config can no longer name what termide runs or loosen the agent.** `.termide/config.toml` comes with the repository, and it could set a debugger's or an LSP server's `command` and `args`, the terminal's `default_shell`, the web tools' `chrome_path`, the log `file_path`, a connection's `base_url` and `api_key_env` (sending a key from any variable to any server), and the agent's permission `mode` and `allow` rules. These now come from the global file only; in a project file they are ignored with a line in the log, and the settings window shows them as set in the global settings when it stores in the project. A project may still make the agent ask or refuse. A shell picked from the menu is now saved globally.
- **A project's MCP servers and hooks wait for approval.** A server from a project's `mcp.toml` or any `.mcp.json`, and a hook from a project's `hooks.toml`, used to start on their own when an agent panel opened. They now wait: the panel says what each would run, `/trust` lists them and `/trust <name>` approves one as it is configured now, kept in termide's data directory; a change to its command, arguments, environment or address makes it wait again. A project can no longer switch off or replace one of your own hooks.
- **A project's commands ask before their first run.** A command of the project's `commands.toml` ran as soon as it was picked, or as soon as its hotkey was pressed — and a repository could bind one to any key, plain letters included, so typing in the editor could run it. Its first run now shows what it runs, its `build` included, and asks; the approval is kept outside the project and holds while the command stays as it was, and until then its hotkey asks only if it is held with `Ctrl` or `Alt` or is an F-key; a key text is typed with is bound only once the command is approved. Commands written in termide's own forms are approved as they are saved.
- **A project's agents cannot loosen the mode or start a program.** An `AGENT.md` under a project's `.termide/ai/agents/` could start in `all` — and the model could delegate to it by itself — or be an external agent whose `command` termide ran when it was picked. A project's agent now starts only in `plan` or `ask`, and external agents are defined in the configuration's `agents/` only.
- **Search engines come from the configuration only.** A project's `ai/web/engines/<name>.toml` could redefine an engine, sending the agent's web searches to a server the repository chose; only the configuration's engines are read now.
- **"Allow always in this project" is kept outside the project.** The rule goes to `trust/<project path>/permissions.toml` in termide's data directory instead of the project's `.termide/config.toml`. Rules an earlier version wrote there are now ignored, since termide cannot tell yours from a repository's: answer "allow always" again once, or move them to the global file.

## [0.44.0] - 2026-10-19

[0.44.0]: https://github.com/termide/termide/releases/tag/0.44.0

### Added
- **Debugger settings.** `[debug]` in `config.toml` says how each debugger starts, globally or for one project: `[debug.debuggers.<name>]` gives its program (`command`, a custom LLVM's `lldb-dap`, a `dlv` outside `PATH`, the Python debugpy needs) and the flags it gets in every launch (`args`, in place of its defaults, before a launch's own `debugger_args`); `native` orders the debuggers a Rust file tries without a command, and `console` is where an adapter runs the program by default. Delve's `--only-same-user=false` in Termux is now the default `args` of `dlv-dap` there, shown and replaceable rather than fixed in code. The settings window has a **Debug** tab for all of it, a page per debugger.
- **The debugger's own flags.** `debugger_args = ["--log", "--log-output=dap"]` in a debug command of `commands.toml` adds flags to the debugger itself, where it reads its options: after an adapter's own arguments, before `--`/`--args` for lldb and gdb, before the subcommand for Delve, before pdb's `-c`. The **Set up debugging** form has a field for them. Until now the only way was a wrapper script under the debugger's name.
- **Rust debugs without a command.** `F5` on a Rust file in a Cargo project offers its binaries, found with `cargo metadata`: the one whose main file it is, or else those of its package, or else every binary of the workspace. Each is built with `cargo build -p <package> --bin <name>` first and runs from the workspace root under `lldb-dap`, GDB's adapter or `lldb` in a terminal, whichever is installed. Without any of them, or without Delve for a Go file, a window says what to install, where Go used to start a `dlv` that was not there. The agent's `debug` tool starts Rust files the same way.
- **Set up debugging…** in the editor's `[≡]` menu and the command palette opens a form for a launch: its name, the program and its arguments, the build to run first and the debugger, filled in for the file in the editor. **Run** saves it as a debug command in the project's `.termide/commands.toml` and starts it. `F5` opens the same form when there is nothing to launch, where it used to do nothing visible.

### Changed
- **Messages between agents read as steps, all under `&`.** Another agent's message — a panel's answer, question or note, a background task's answer, the task a delegate panel was given — showed on the plate of the user's own messages, headed `› & default · reply`, and read as the user's words or a final answer. It is now a step like a tool call, its text folded under it: `& Receiving reply from default (panel 3) · …`, `& Receiving question from …`, `& Receiving note from …`, `& Taking task from …`. A message sent reads by its kind too, `& Asking panel 3 · …`, `& Replying to panel 1 · …`, `& Telling panel 3 · …`, and `agents` is `& Listing agent panels`: `&`, a task's glyph, now opens every exchange with another agent, where `send_message` and `agents` had `@`, the reasoning block's glyph.

### Fixed
- **Library files open in the project's language server.** A file of the standard library, where the debugger stops, or of a dependency in `~/.cargo/registry`, where go-to-definition leads, got a rust-analyzer of its own: for the standard library it failed on nightly manifests, built build scripts inside the toolchain and ran `cargo check` there, keeping the spinner going and the CPU busy. Such files — Rust's `rustlib/src`, `~/.cargo/registry` and `~/.cargo/git`, Go's `GOROOT` and `pkg/mod` — now open in the server of the project last opened for the language, which has them loaded.
- **A debug build no longer waits for rust-analyzer.** rust-analyzer checked and built its build scripts in the project's `target/`, holding the lock a `cargo build` for the debugger needs; it now gets `target/rust-analyzer` (`cargo.targetDir = true`). Its artifacts are built twice in exchange, once after the update.
- **Go debugs in Termux.** Delve accepts a local connection only from the user who started it, and on Linux it checks that by reading `/proc/net/tcp`, which Android 10 and later deny to apps; it then closed termide's connection with "closing connection from different user" and the session ended (go-delve/delve#3202). Where that file cannot be read, termide now starts `dlv dap` with `--only-same-user=false`, so the wrapper script that added the flag is no longer needed; elsewhere the check stays on.
- **Status messages reach the journal.** What termide reported in the status line — a failed preview switch, a cleared set of breakpoints, a panel's notice — was kept for a status bar that no longer draws it, so nobody saw it; it is now written to the journal too, errors as warnings.
- **A debug session that fails to start says why.** An adapter that went away before the launch left only "the debug adapter exited" in the panel and nothing in the log, even when it had hung up on termide while still running. The failure now says whether the adapter exited, and with what status, or only closed the connection, and ends with the last line it printed: for Delve in Termux, whose same-user check cannot read `/proc/net/tcp` on Android, that is `closing connection from different user`. What the adapter prints until the program is launched goes to the log at `info`, and termide waits for its last lines before it reports the failure. A failed build names its last line in the same way, and the log records when a session ends, stops, or the program exits with its code.
- **Agents no longer question a panel nothing was asked in yet.** An agent looking for whoever made the uncommitted changes asked every panel `agents` listed, a fresh one too, which started a session there only to answer that it knew nothing. `agents` now marks such a panel `free (nothing asked yet)` and says its agent knows nothing of the work so far, and `send_message` refuses a `question` to it; `info` still goes.
- **An LSP server opens on a page of its own, like an AI connection.** **+ Add Server** or a server in the LSP tab of the settings opens its page: language, command, arguments and root markers as ordinary fields, saved as they are edited, then **Back to list** and **Delete server**; `Esc` or `Backspace` goes back too. The form it replaces kept the list's rows under it for the mouse, so a click on a field could open another server or the add row, and it showed a line of key hints. A server added and left without a command is dropped on the way back.
- **Long lines in the debug panel's output wrap.** They were cut at the panel's edge, which hid the end of an adapter's error, usually the part that says why.
- **The outline fills in for a restored layout.** At startup, on a switch of project or when a parked project came back, the outline stayed empty until the editor was edited, refocused or reopened: nothing passed it the restored editor's text, and the live sync waits for an edit. It is now filled from the active editor at once, and when it has to pick an editor itself it takes the active one rather than the first in the layout.
- **A click on the agent banner's list selects a session rather than opening it.** A single click on a recent session opened it at once in place of the fresh one. The first click now moves the list's cursor there; a click on the session already selected, or a double click, opens it.
- **Picking a launch from the debug list starts it.** When `F5` or **Start debugging** offered several launches — a debug command and the Python, Go or Rust file in the editor — the one chosen from the list did nothing.

## [0.43.0] - 2026-10-17

[0.43.0]: https://github.com/termide/termide/releases/tag/0.43.0

### Added
- **Breakpoints and a debug launch.** `Ctrl+F8` in the editor, or a click on a line number, sets a breakpoint on the line, drawn as `●` beside the number; it stays with its text as lines are added or removed above it, and is saved per file across restarts. `F5` starts a command-line debugger in a new terminal panel with the project's breakpoints set and runs the program to the first one: a command in `commands.toml` with `debugger = "lldb"`, `"gdb"`, `"dlv"` or `"pdb"` names the program to debug (with an optional `build` to run first), and a Python or Go file needs no command at all. Several launches are offered as a list. The command palette has **Start debugging** and **Remove all breakpoints** from any panel, and so does the editor's `[≡]` menu, and debug commands show 🐞 in the Commands menu.
- **Debugging inside Termide over DAP.** `debugger = "lldb-dap"`, `"gdb-dap"`, `"debugpy"` or `"dlv-dap"` drives a debug adapter and shows the session in a new debug panel: where it stopped and why, the call stack, the variables of the selected frame as a tree that opens on demand, and the program's output. `c` continues, `n`, `s` and `o` step over, into and out, `p` pauses, `x` stops, `r` runs the launch again — its build first, with the same parameters — and `e` evaluates an expression; `F5` in the editor continues too. The line the program stopped at is marked `→` in the editor's gutter and followed as you step, without taking the focus from the panel, and breakpoints changed during the session reach the adapter at once. A Python file debugs under debugpy and a Go file's package under `dlv dap` with no command when they are installed.
- **The agent drives the debugger.** The panel's agent gets `debug`: it sets breakpoints, starts a debug command or a Python or Go file, steps, selects frames and evaluates expressions, and each answer is the session as text — where it stopped, the call stack, the variables and the last output. Starting and stepping wait for the next stop. The session is the one in the debug panel, opened beside the others without taking the focus, so the user can watch and step it too. In plan mode only `state` is allowed.
- **The debugged program reads the keyboard.** A program debugged through an adapter runs in a terminal panel of its own beside the debug panel, so it can be typed to and shows its output as in any terminal. debugpy and Delve ask for it with `runInTerminal`; lldb-dap, whose own terminal launcher fails on macOS, is pointed at the panel's terminal device through lldb's target settings. `console = "panel"` in `commands.toml` keeps the output in the debug panel instead, as GDB's adapter and the agent's sessions always do.

### Changed
- **A queued message has a `✕`.** Its row in the agent's state strip, which already showed how long it has waited, now ends in a `✕` like the goal's and the loop's; a click on it takes the queue back into the input, as `↑` does.
- **Reasoning and its echo need no settings: the server decides.** An OpenAI-compatible connection to OpenAI, OpenRouter or the Gemini API sends the reasoning level as `reasoning_effort`; any other server, whatever its address, gets `chat_template_kwargs.enable_thinking` and the model's reasoning of the current turn back — the answers since your last message, between the turn's tool calls — as `reasoning_content` and as `reasoning` (the field Ollama's OpenAI layer reads, [ollama#18534](https://github.com/ollama/ollama/issues/18534)), with `preserve_thinking`, without which llama.cpp's Qwen template drops it. The reasoning of earlier turns no longer goes back: it cost input tokens on every request for little the model used, and the Qwen and DeepSeek templates drop it themselves. A server that refuses one of these fields — a 400 or 422 naming `chat_template_kwargs`, `reasoning_effort`, `return_progress`, `reasoning_content` or `reasoning` — gets the request again at once without it, and every session and side call on that server leaves it out until termide restarts, when an upgraded server is asked again.
- **One language server per cargo or Go workspace.** A crate that is a member of a cargo workspace higher up, or a Go module listed in a `go.work`, used to get a server of its own, each loading the same workspace again; the server now starts at the workspace root, so all its members share one. Membership is asked of the toolchain — `cargo locate-project --workspace`, `go env GOWORK` and `go work edit -json` — rather than read from the manifests, once per package; a standalone crate or module, one under a workspace it is not a member of, or a missing tool keep the nearest marker as before. The query never starts a toolchain download.

### Fixed
- **Nothing an agent runs can take over termide's terminal.** The agent's `bash` started its commands in a process group of their own but kept termide's controlling terminal, so whatever they ran — a debugger, `stty`, a password prompt — could open `/dev/tty` and take termide out of raw mode: every key then showed on screen as an escape code with a bell, and no hotkey, not even quit, worked. A command now runs in a session of its own, with no controlling terminal; a program that asks for one gets an error instead of termide's terminal.
- **A session runs in one termide at a time.** A second termide opening the same project — while the first still ran in a terminal window closed by mistake, which kept it alive out of sight — took the first one's run under way for one cut off, offered to carry it on, and so ran the same Claude Code session twice: two agents writing the same branches and running the same gates, each taking the other for a stranger. A session is now leased to the termide that holds it, through an OS lock on a `.lock` file beside its log, which the OS drops however that termide ends. Another termide shows it read-only, with no agent started and nothing sent or offered, names the process holding it, and takes it up once it is let go. Before, two panels of one termide were kept off one session, but two termides were not.
- **A `/goal` whose agent waits on you pauses instead of spinning.** The judge has a fourth verdict, `WAITING`: the agent stopped on something only you or an outside event can settle — a question, an approval, a process or another session it will not touch. The goal then pauses at once, still set, as one that only talks does; before, it was sent back every turn, restated the wait with a status check that defeated the no-tool count, and spent a full model call each time until the subscription ran out.
- **A tool the model made up is named in its block.** An external agent's call of a tool it does not have — a `bash` in place of `mcp__termide__bash` — showed as `other`, the kind ACP gives it; the block now shows the name called.
- **`send_message` and `agents` read like the other tools.** Their blocks showed the raw tool name and JSON; they now read `@ Writing to panel 7 · info: …` and `@ Listing agent panels`.
- **Stopping the agent hands its queue back.** A message typed while the agent worked and still waiting when you stopped it stayed in the state strip after the stop with nothing to send it, until `↑` took it back or the next request carried it along; an external agent dropped it with the cancelled turn. The stop now puts the queue in the input, ahead of anything typed, for you to send or change.
- **The hover popup renders Markdown.** A gopls answer showed its ```` ```go ```` fences, the `---` between its sections and the backticks and asterisks of inline markup as typed; Markdown hovers now go through the renderer the Markdown panel and the agent's transcript use — code blocks highlighted behind a bar, rules as lines, emphasis and inline code styled. A plain-text hover is shown as it is.
- **Tabs no longer leave holes.** A tab reached the terminal raw, which moves the cursor to the next tab stop without painting, so tab-indented text — a Go struct in the hover popup, a Go code block in the Markdown and HTML panels or the agent's transcript — showed gaps with leftovers of earlier frames in them. Tabs are now expanded to spaces first.

### Removed
- **The connection settings `reasoning_param` and `send_reasoning`** (**Reasoning parameter** and **Send reasoning back** on a connection's page). They chose by hand what the server's own answer now settles, and their `auto` guessed from the host name: a server named `.lan`, or llama.cpp on a rented machine, got no reasoning switch and no `preserve_thinking`, so it dropped the model's reasoning between the steps of a turn and the model answered with a number it had just invented instead of the one it had thought of ([#62](https://github.com/termide/termide/issues/62)). A config that still names them loads; the keys are read past.
- **The connection setting `prefill_progress`** (**Prefill progress (llama.cpp)**). Every server but the hosted APIs is now asked for its prompt-processing progress, so a llama.cpp server shows its prefill bar without being told to; a server that refuses `return_progress` is asked again without it, the others ignore it. A config that still names it loads.

### Security
- Updated `zip` to 9.0, clearing RUSTSEC-2026-0367 to 0369: its `extract()` kept setuid bits and followed links out of the destination. termide unpacks zip archives with its own code, which keeps names and links inside the destination, and never called `extract()`; the update clears the audit.

## [0.42.0] - 2026-10-16

[0.42.0]: https://github.com/termide/termide/releases/tag/0.42.0

### Added
- **A double click selects a word and a triple click the line in every text field.** As in the editor, a quick second press in a dialog's field, a find bar, the agent's prompt box, an answer to the agent's question, the commit message or a Settings field selects the word under the pointer — letters and digits of any script and `_` — and a third press selects the line, or all of a one-line field; a drag that follows extends the selection by character. Settings used to select the whole field on a double click.
- **`read` shows the agent a picture.** A PNG, JPEG, GIF or WebP file comes back as the picture itself, scaled down to 1568 px, instead of being refused as binary, so the agent can look at a screenshot it took or a page or figure it rendered and correct it. Anthropic models get it in the tool result, OpenAI-compatible ones in a user message after the tool results, external agents calling termide's `read` as an MCP image.
- **Skills kept to the user.** A skill with `disable-model-invocation: true` in its front matter stays out of the system prompt, the `skill` tool and the toolset count; it is still sent as `/name`, and the `/` list and AI → Skills mark it *(manual only)*. Skill packs written for Claude Code, such as mattpocock/skills, keep their user-invoked workflows from being started by the model.
- **Delegated tasks run in agent panels.** `subagent_run` in `[ai]` (the settings' AI tab) or in a delegate's `AGENT.md` picks where a `task` runs: `hidden`, out of sight as before (the default); `existing_panel`, in an open agent panel that still shows its banner, has nothing typed and is not focused, else hidden; `panel`, in a new panel opened beside the others without taking the focus when none is free; or `ask`, a card that lists the tasks handed over together and asks once where they go. In a panel you watch the delegate work and answer its permission requests on the usual cards, so Claude Code, Codex and Gemini CLI can be delegates too. The input reads `& Delegate of <agent>: <task>` and takes nothing; `Esc` stops the task, `Ctrl+T` takes it over after asking, closing the panel asks first and names the agent waiting for it. A taken panel keeps its number, and once the task is over goes back to a fresh panel of the default agent in the directory it had. A click on the task's row in the delegating panel's state strip brings the delegate's panel forward. The `auto` reviewer of a delegate panel judges by what you asked the delegating agent, not the task alone.
- **A hidden delegate can ask you.** It gets `question` when its parent has a user to ask; its cards come up in the parent's panel headed `& <delegate> ·`. Its permission requests are still refused — a panel is the place for those.
- **Every delegated task keeps a session log.** Hidden or in a panel, on termide's loop or Claude Code, a stopped one included: it names the delegating session, agent and `task` call, opens on the connection, model and agent it ran with, and is marked `&` in the session lists. `o` on a `task` block opens it.
- **Agents in different panels talk to each other.** The built-in agent, and Claude Code on termide's tools, get `agents`, which lists the project's agent panels with their numbers, agents, state and directories, and `send_message`, which hands one of them an `info`, a `question` or a `reply`. A message starts a turn on an idle panel or joins the run under way; the transcript heads it with the sender, and the model and the `auto` reviewer read it as another agent's words, never yours. `ask` mode confirms each message, plan mode sends none, and after ten messages without a word from you the next is refused until you write. A panel running a delegated task takes no messages.
- **An agent's edit over another panel's change is caught.** Agents in different panels may work on the same files: an `edit` or `write` of a file another panel changed after this one last read it, or that this one never read, is refused and the agent is told to read it again first. Changes made through `bash` or outside termide are not seen.
- **`on_limit = "ask_else_wait"` asks about a limit, then waits it out unanswered.** The failure card comes up as with `ask`, and if nobody answers by the time a wait would try again — the reset the error named, or the backoff — the request goes again by itself, so an unattended `/goal` or `/loop` is not left stopped at the card. The card counts that moment down. A card brought back on reopen after its reset passed leaves about half a minute to read it first.
- **Delegated tasks in the background.** `task` takes `background`: the task goes to an agent panel and the call returns at once, so the delegating agent carries on while the delegate works; its answer arrives later as a message of the delegate's. Closing the task's panel ends it. Skills that ask for a background agent, such as `research` and `implement-spec` from mattpocock/skills, get one.
- **A delegate's input leads back to the delegating panel.** While a panel runs another agent's task, a click on its input, which reads `& Delegate of <agent>: <task>`, brings the delegating agent's panel forward, as a click on the task's row there brings the delegate's.
- **Reasoning sent back to local models** ([#62](https://github.com/termide/termide/issues/62)). An OpenAI-compatible connection takes `send_reasoning` (`auto`, `on`, `off`; **Send reasoning back** on its settings page): it sends the model's reasoning back as `reasoning_content` with its earlier answers and, with `enable_thinking`, asks the chat template for `preserve_thinking`, without which Qwen 3.6 loses its earlier thoughts and answers worse. `auto` turns it on where the reasoning level goes in `enable_thinking`, local servers by default.
- **Search the sessions on the agent banner.** `Ctrl+F` on a fresh session's banner turns the prompt box into a search of its list of sessions, titled **Search sessions** and counting the matches: the list keeps the sessions whose titles match, fuzzy and best first, the matched letters underlined. The arrows walk the matches straight from the query, `Enter` opens one, `F2` and `F8` rename or delete it, and `Esc` ends the search at once with what you had typed back in the prompt.
- **Skills from `~/.agents/skills/`.** The user's cross-agent skills directory, where `npx skills add -g` and Codex, pi and others keep skills, is read as the lowest skill level.
- **The context is cut to fit without a model call when it has to be.** When a compaction's summary is refused, or the model calls a tool instead of summarising, the context is cut to half the window by what is cheapest to lose — reasoning first, then read-only output, long output and arguments, then old exploration down to its decisions and the oldest messages — keeping the recent turns, your requests and every call with its result. The summarising call's own input is cut to the window the same way, so it no longer runs for half an hour over it. An external agent taking over a conversation is told the whole of it within half its window, instead of a recap of the decisions capped at 100 K characters.

### Changed
- **MCP tools work in plan mode, on your word.** Plan mode no longer refuses every MCP tool: one its server marks read-only (`readOnlyHint`) runs, one a configured rule or your answer for the session allows runs, and any other asks, with "Allow always" on offer — so the agent can read a ticket from a tracker's MCP server while it plans. A `deny` rule and a tool switched off in the tools menu still keep one out.
- **An MCP tool its server marks read-only runs without asking in `edit` mode**, as the web does there.
- **One look for every row of the state strip.** A retry waited for, a pause asked for, a queued message, `/goal`, `/loop`, a subagent and a background command now read the same way: glyph and what it is in the accent, dim facts and what it works on, and at the right edge how long it has gone on and `✕` where it can be called off. The loop shows how long it has run, its period, count and next run on the left; a queued message and a pending pause show how long they have waited. No row spins any more — the transcript's live line does — and a retry wait gets a `✕` that gives it up.
- **`Esc` clears a typed prompt before it stops the run.** While the agent works, the first `Esc` empties the prompt box; the next stops the run, and an active `/goal` or `/loop` with it.
- **The failure card says what happens next, and keeps to the clock.** Its detail opens with what is about to happen — the reset, the backoff, the wait already running — instead of repeating the error shown above it, and while the card stands open its countdown moves; once a reset has passed its row goes, leaving **Try again now**. The row that switched to another agent is gone: a limit belongs to the connection, which is switched from the status bar, and the card stays up through that switch.
- **An external agent's status bar no longer says `(acp)`**; the connection chip beside it names the program.

### Fixed
- **A click on a field's border places the cursor too.** In the bookmark, command, command-parameter, save-as, input, rename-by-pattern and editable-select dialogs, a press anywhere on a field's box focuses it and puts the cursor in it, as a press on its text does: on the border above or below at the column pointed at, on the left border at the start of what is shown, on the right border at its end. Before, it only focused the field, or in some dialogs did nothing. A combo field's arrow still opens its list.
- **A drag past the commit message's edge scrolls it.** Dragged above or below the visible rows, the message scrolls a row with each move of the pointer and the selection follows onto the rows that come into view, as in the editor; before, it stopped at the first or last row shown.
- **A click places the cursor and a drag selects in every dialog's field.** In the rename-by-pattern dialog, the copy, move, pack and unpack destination dialogs, the bookmark, command and command-parameter dialogs, and in the directory picker's new-folder and rename field, a press puts the cursor on the character under the pointer and focuses the field, and a drag selects from there, reaching the text's start or end past the field's sides; the commit message selects by dragging too. The binary viewer's find bar takes clicks and drags, and a drag begun in the terminal's find bar keeps selecting there when the pointer leaves the bar instead of starting a selection in the terminal. The command-parameter dialog's text fields are drawn on their own row again, not over the next label.
- **A paste into a one-line field keeps its words apart.** A line break inside the pasted text turns into a space instead of gluing the lines together, and the break a copied line ends with is dropped rather than left as a trailing space.
- **The LSP server form in Settings types what the keyboard sends.** Its fields got the key turned to the Latin layout, so Cyrillic came out as Latin letters and `+` and `_` as `=` and `-`; they now take the key as typed, as the other settings fields do, and `Ctrl` shortcuts still work in any layout.
- **A terminal's paste goes to the open dialog, never the panel below.** The rename-by-pattern dialog and the copy, move, pack and unpack destination dialogs take a bracketed paste into their field, as typing does; before, it went to the panel underneath — into the file being edited or to the shell. A dialog with no field now keeps a paste away from the panel too.
- **Copy, cut and paste work in the find bars.** With the find bar of the editor, the terminal, the file manager, the binary viewer, the journal, Markdown or HTML in focus, `Ctrl+C`/`X`/`V` and a terminal's paste act on its field and search again; before, a paste went into the file being edited, to the shell or nowhere, and in the file manager the keys copied files.
- **`Ctrl+Y` redoes in text fields, as in the editor.** In inputs, filters and the agent's prompt it undid instead, against the documented keys; `Ctrl+Shift+Z` now also redoes where the terminal sends the capital letter.
- **A panel opened for a delegated task closes when the task is over.** It was set up anew as an empty agent panel and stayed open; a free panel taken for the task is still set back to the default agent where it worked before.
- **Filters and small editors edit like every other field.** The command palette and project switcher filters, the git status repo and branch filters, the database filter value, the row editor's fields, the grid's cell editor and the commit message now share the app's editing keys: the cursor shows as an inverted cell where it stands and text goes in there, not only at the end; `Shift`/`Ctrl` with the arrows select and jump by words, `Ctrl+A`, undo and redo work, and `Ctrl+C`/`X`/`V` copy, cut and paste instead of typing `v` into a filter. A paste lands in the field. In the palette and the project switcher `Home`/`End` now move in the filter, and `Ctrl+Home`/`Ctrl+End` jump to the first and last entry; in an open cell editor the copy, cut and paste commands act on the cell's text, not the grid.
- **A typed answer to the agent's question edits like any field.** The cursor shows as an inverted cell wherever it stands, spaces are no longer squeezed out while typing, `Shift`/`Ctrl` with the arrows, `Ctrl+A` and undo work, a click places the cursor and a drag selects, and a paste, copy or cut goes to the answer instead of the prompt below it; a pasted line break becomes a space.
- **`Ctrl+K` shows the hover documentation** ([#63](https://github.com/termide/termide/issues/63)). The popup asked for from the keyboard was only drawn at the mouse pointer, so with no mouse over the editor the server's answer, gopls' godoc among them, never appeared. It now opens at the text cursor; a hover from the mouse still opens at the pointer.
- **`suggest_command` works in plan mode.** Its card comes up with only Copy and Don't run, as documented; before, plan mode refused the call and no card appeared.
- **Delegates of a project open in the background get their panel.** An agent of a project that was not on screen could not reach its project's panels: a task meant for a panel ran hidden, an external agent as delegate and a background task failed, and `agents` and `send_message` were refused. The task now takes a panel in that project, which shows when you switch to it, and messages and background answers reach its panels.
- **A command Claude Code moved to the background stays in sight.** To take a message typed while a long command of termide's tools ran, Claude Code moves the command to the background and answers; the run then ended, though the command went on, and nothing showed it. The agent's own run now goes on while termide still runs a call for it: the clock ticks until the command ends and the agent has taken it up, the state strip pins a row for the command (`$ Running cargo test …` with its own clock; a click brings its block into view), and `Esc` stops the command too.
- **`recall` on Claude Code, Codex and Gemini CLI leaves out the session it is called from.** The panel's session log was not passed to an external agent's calls of termide's tools, so its own question and the steps after it came back as the first results; now, as on the built-in agent, only what a compaction took out of the context is searched.
- **`recall` results carry less noise.** Its own earlier calls and results are no longer searched (they repeated old questions and the snippets of other entries, and a deleted session lived on in them), and a tool call — an edit's or a script's body naming a subject in passing — counts half as much as an answer, down from 0.8.
- **A limit's question survives closing termide, switching the connection and a sleep.** Closed with the failure card up or during a wait out of a limit, a session now reopens on the same card, marked ⏸ in the lists, with its `/goal` or `/loop` waiting on it, and runs nothing until answered. Switching the connection from the status bar — the way past a subscription limit — no longer drops the card and leaves the request neither retried nor given up, and a session whose request went through is no longer asked about it again. A reset that passed while the machine slept is tried on waking, not hours later. A project of the last run whose agent held such a request loads in the background on start, so its wait or card goes at its time without entering the project.
- **A run cut off inside an external agent's call offers to carry on.** Closing termide while Claude Code ran a long command left the session looking finished, and the reopened panel asked nothing; the cut-off calls now show in the transcript with a result saying so, and the carry-on card comes up, ringing the bell.
- **A reopened session keeps its permission mode.** A run paused in plan mode went on under the configured mode, without the plan prompt and guard; the mode is now logged and restored, and an undo or rewind keeps the one you are in.
- **Continuing a `/goal` on a reopened external agent no longer drops it.** Its check came while the agent was still starting and the refusal ended the goal; it is now asked again a second later, and a stopped agent counts as a failed check, retried and then paused with the goal kept.
- **A message typed while Claude Code works shows in time.** It vanished from the queue strip as soon as the agent took it and reached the transcript only after the answer to it, so it read as ignored; it now stays in the strip until logged and is logged before its answer.
- **An external agent's usage is no longer taken for the context size.** Claude Code reports the whole turn's spending with cache reads, which filled the context bar and set off a compaction at once on return to the built-in agent.
- **The mouse wheel scrolls the view** in the settings, including the Keybindings tab, and in the diagnostics, outline and git log panels, three rows a notch. Before, it moved a hidden selection and the view followed only once it reached the edge, so the first notches seemed lost.
- **Selector dropdowns close when their panel loses focus** — the repo and branch selectors in Git Status and Git Log, and the database and table selectors in the database viewer.
- **Stray system messages no longer draw over the screen.** Output other code wrote to stderr — on macOS, `sandbox_extension_consume failed` after pasting files cut with `Ctrl+X` — went across the panels; it now goes to the journal.

### Security
- Updated `rustls` to 0.23.46, clearing RUSTSEC-2026-0346 to 0349, and `ruzstd` to 0.9.1, clearing RUSTSEC-2026-0344. `rustls` carries termide's TLS — the model providers, `fetch`, remote MCP servers, database and FTPS connections — and `ruzstd` packs and unpacks zstd archives.

## [0.41.0] - 2026-10-12

[0.41.0]: https://github.com/termide/termide/releases/tag/0.41.0

### Breaking Changes
- **Links open inside termide; `[viewer] open_links` and `open_images` are gone.** A followed link opens a web address in the viewer, a file where Open… opens it, an image in the image preview, and a web bookmark always in the viewer. To open one outside, use `O`, `Alt+Enter` or `Alt+Click` in the HTML and Markdown viewers (`open_external` under `[viewer.keybindings]`, rebindable, listed in Settings and the help) and `Ctrl+Alt+Click` in the terminal and agent panel, where `Ctrl+Click` still follows a link inside. The old keys in `config.toml` are ignored.

### Added
- **Unpack archives with `Alt+F9`.** The selected archives, or the one under the cursor, unpack through the Operations panel with progress, pause and cancel. The prompt offers a directory named after the archive in the other file manager's directory, the other panels' directories or the archive's own; several archives get a directory each. An encrypted zip asks for its password first, and again when it is wrong; unpacking over existing files asks first. Unpack and pack failures are worded in your language.
- **Select by mask.** `+` and `-` in the file manager select and unselect what matches a mask — glob patterns, case-insensitive, a trailing `/` for directories (`*.rs *.md`, `target/`) — and `*` inverts the selection. `Alt+Click` toggles a row like `Ctrl+Click`, which macOS terminals turn into a right click.
- **Mount points in the directory switcher.** On Linux and macOS it lists the root, mounted disks, removable media and network shares, leaving system mounts out.
- **Far / Total Commander aliases in the file manager**, beside the existing keys: `Alt+F1` directory switcher, `Shift+F4` new file, `Alt+F5` pack, `Alt+F7` search, `Alt+F9` unpack. All are rebindable.
- **Pictures in the agent prompt.** `Ctrl+V` attaches a picture on the clipboard (a screenshot, an image copied in a browser) or picture files copied in a file manager, and pasting or dropping the path of a PNG, JPEG, GIF or WebP does the same. Each stands in the prompt as `[#1 pasted image 1280×720]` and goes with the message while the placeholder is there; pictures over 1568 px are scaled down. External agents get them when they declare image support. On macOS use `Ctrl+V`: `Cmd+V` is the terminal's own text paste.
- **Work left going when a panel closed can be carried on.** Closing the panel or termide during a run, `/goal` or `/loop` now asks first. A session reopened with a run cut off or paused, or a goal or loop left going, says how far it got and offers **Continue**, **Drop it** or **Decide later**; nothing runs by itself. Calls the cut-off run left without a result are not repeated blindly: the model is told they may have run in part.
- **Running subagents stay in sight.** The state strip above the input keeps a row for each running `task` call, `& Delegating to agent · task` with what it did last, a spinner and its time, so one whose block has scrolled away still shows it works; a click on the row brings the block into view.
- **`/goal` can say a goal is out of reach.** The judge may answer `IMPOSSIBLE` besides `DONE` and `CONTINUE`, which ends the goal.
- **Make, rename and delete directories in the directory picker.** New project, Change root path and the other directory pickers take the file manager's `create_dir` (`F7`/`D`, or a **New folder** button), `rename` (`F2`/`R`) and `delete` (`F8`/`Delete`). The name is typed into a tree row beside the entry under the cursor — at its level, not inside it — and `Esc` takes the row away; the new directory is left under the cursor, ready to pick. Only an empty directory can be deleted there.
- **A compression level for packing.** The pack prompt (`P`) has a **Compression** row — None, Fast, Normal (the default) or Best — that sets the zip, gzip, bzip2 and xz level; zstd tells only None from the rest.
- **Limit a CLI agent's context window.** A Claude Code or Codex connection takes a **Context window limit** (`context_window_limit`) smaller than the model's: Claude Code gets it as `CLAUDE_CODE_AUTO_COMPACT_WINDOW` (at least 100000), Codex as `model_context_window` through `CODEX_CONFIG`. The agent compacts at it, and the panel's `Context:` shows no more than it.
- **A CLI agent's models in the settings.** Opening a Claude Code, Codex or Gemini CLI connection lists the models of its sign-in in the model dropdown, and the field shows a spinner while any connection's models load.
- **A model that reasons in circles is caught.** The built-in agent watches the reasoning and the answer as they stream; once most recent sentences restate ones already said several times, it cuts the call, keeps the reasoning up to where the circling began, tells the model what it kept going back and forth between, and calls it once more without reasoning. A second loop stops the run, and an active `/goal` with it, and shows those points for you to decide. Before, such a reply ran on to the output limit — 140 KB and 18 minutes in one case — and the run ended with nothing shown. Reword `system/loop.md` to change what the model is told.

### Changed
- **One ticking timer everywhere.** The agent's run clock, subagents, pauses, `/loop` countdowns, the file operations panel and a remote connection's status all show the same `✻` spinner beside the same duration: whole seconds as the two largest parts (`45s`, `1m13s`, `2h5m`, `3d4h`), a zero smaller part left out (`5m`, `1h`). The operations panel and the `/loop` interval used other formats before (`1h 10m 5s`, an untranslated `60m`).
- **A stop reads as one line, then one status.** While a run stops, the run clock gives way to `stopping… ✻ 2s`; the stopped answer then ends on a translated `✗ cancelled` with its time and status. The `stopping…` notice and the provider's raw `aborted` no longer both stay in the transcript, and sessions reopened from the log show `cancelled` too.
- **An active `/goal` and `/loop` stay in sight.** The state strip above the input pins a row for each while it goes on, beside the running subagents: `◎ Heading for the goal …` with how long it has run (and the judge's check while it runs), `↺ Repeating every 5m …` with its run count and the countdown to its next run. A click on the row's `✕` stops it; elsewhere on the row brings its latest run into view.
- **Settings save as they change.** The settings modal has no Apply: switches and dropdowns save when set, text and number fields on `Enter`. The bottom row is **Stored: Global / Project**, **Reset** and **Close**. Switching to Project creates `.termide/config.toml`; switching back asks whether to discard the project's settings or move them to the global file. Reset asks first and resets a project to the global settings, or the global settings to the defaults. Keybindings changed there apply at once.
- **`--config` names the global file for saving as well as loading**, with the project file on top; a missing or unreadable one is now an error. `--no-lsp`, `--log-level` and the Linux console theme are no longer written into the config files, and a detached instance keeps all three flags.
- **A `/goal` has no turn cap.** It used to stop at 50 turns; now it ends when the judge finds it reached or out of reach. A goal whose agent only talks — three work turns in a row without a tool call — pauses, still set, for `/continue` or `/goal stop`.
- **A `/goal` can start while the agent works, and is taken at once.** It used to be refused, and then queued as a steering message that a stop left behind; now nothing is queued, and once the run ends its first turn, headed by the `/goal` as typed, goes in place of the judge. Starting a goal no longer prints it twice. A stop or `/loop stop` also withdraws a loop turn still waiting in the queue.
- **CLI agents start from npm's cache.** Claude Code, Codex and Gemini CLI no longer ask the npm registry on every start, which cost seconds per panel, reviewer and subagent and over a minute offline; a newer release is looked for once per run in the background and used from the next start.
- **The AI menu dates its sessions as the panel does** (`YYYY-MM-DD HH:MM`, dimmed), instead of "2h ago".
- **The agent's status bar shows only the connection name**; the protocol stays in the welcome banner, and stands in only for a connection without a name.
- **The attention bell precedes the text in the menu bar** (`🔔 name`), as icons do everywhere else.

### Fixed
- **An external agent working on by itself shows that it works.** Claude Code moves a running command to the background to take a message typed meanwhile, and goes on when it finishes — after its turn has ended. That work is now a run of its own: the clock ticks, the session cannot be switched or deleted under it, `Esc` stops it, and a message typed meanwhile goes as the next request. It ends once the agent has no call open and stays quiet (5 s after its answer, 30 s otherwise). A new session (`F7`) no longer inherits a ticking clock left behind.
- **A Claude Code request sent right after a quick stop no longer hangs.** Stopped before it answered anything, Claude Code's ACP adapter could go on with the cancelled prompt out of sight and keep the next one waiting behind it. An external agent stopped before its first reply is now started anew on the same session, which also ends the hidden work, and the transcript says so.
- **The `/goal` check shows that it is working.** While the judge decides, the transcript shows the live line a model message has: the ticking clock, and with the built-in agent the reading progress (`⏫`) and the answer's tokens. A long check on a local model no longer looks hung.
- **An active `/goal` or `/loop` rings the bell at its end only.** A run the goal's judge or the loop's next run follows rings no bell, however long it took; the goal reached, given up, paused or failed, and the loop ended at its cap, ring.
- **A bare `/goal` or `/loop` no longer stops the active one.** It reports it — the goal and its turn, or the loop, its run and the wait for the next — and shows the usage when nothing is active. Only `stop` (or `off`) ends either.
- **The `/goal` judge's verdict is read past markup and a preamble.** A judge that wrapped the word (`**DONE**`) or wrote a line before it was read as `CONTINUE`, and the work turn it sent told the agent only `Still missing: CONTINUE`.
- **A dismissed question no longer bars the agent from asking again.** Its result told the model never to ask again, which in a long `/goal` kept it from asking about later decisions that were the user's to make.
- **A failed `/goal` check no longer drops the goal.** A judge call that errors is tried again after 10 s and 20 s; when those fail too, the goal pauses, `/continue` checks it again and `/goal stop` ends it.
- **A `bash` call no longer hangs on a process that left its group.** A daemon or an ssh `ControlPersist` master that kept the output open held the call forever, even past its timeout or a stop; the output is now read until it goes quiet, and the result says when something was left running.
- **Claude Code's tool calls show their full arguments.** Its arguments arrive in pieces and only the first was kept, so a subagent call showed as `default:` with no task, in the panel and the session log alike.
- **Closing an agent panel no longer freezes the UI** for up to 2 s per remote MCP server while their HTTP sessions were closed.
- **The mouse wheel scrolls the settings**, the Keybindings tab included; before, the next frame snapped it back.
- **The paste placeholder reads as a phrase** with the count declined (`[#1 вставлено 6 строк]`), and English no longer says "1 chars".
- **Entering another open project applies its own settings**, the global baseline follows every global save, and saving `config.toml` in the editor keeps the project overlay and the command-line flags. Config files are written through a temporary file.
- **`install.sh` uses the right Homebrew tap**, `termide/termide`; the `termide/tap` it named does not exist.

## [0.40.0] - 2026-10-08

[0.40.0]: https://github.com/termide/termide/releases/tag/0.40.0

### Breaking Changes
- **`Alt+1`…`Alt+9` switch open projects instead of panel groups.** Open projects now keep the order you give them, like tabs, so their numbers stay put. Jumping to a panel group by number (`goto_panel_N`) ships unbound; bind it in **Settings → Keybindings** if you used it. A `goto_panel_N = "Alt+N"` that an older version saved into `config.toml` gives way to the projects; to keep the digits for panels, also move `goto_project_N` to other keys in the same file.
- **`[ai.auto_reviewer]` is a table** of `connection` and `model`; a model alone reviews on the session's connection. The old `auto_reviewer = "<connection>"` under `[ai]` is dropped with a warning: move it into the table as `connection = "<connection>"`.

### Added
- **A password vault for remote logins.** SFTP, FTP/FTPS, PostgreSQL, MySQL and git over HTTPS or SSH ask for a refused password and can keep it in an encrypted vault under a master password (`~/.config/termide/vault.toml`). A password is saved only after the server accepted it, saving never needs the master password, and the vault locks after `[vault] lock_after_mins` of idle time or from the command palette. Saving a bookmark whose URL holds a password offers to move it into the vault. See [Password Vault](doc/en/passwords.md).
- **Open projects show as buttons in the menu bar**, the current one bright and a waiting one with 🔔. A click switches; drag a button, or use `Alt+PgUp`/`Alt+PgDn`/`Alt+Home`/`Alt+End` in the `Projects` menu, the switcher or on the bar, to reorder the projects, and `Delete`/`F8` closes one. The order is saved and restored with the set. `Delete`/`F8` on the current project in the `Projects` menu now closes it and returns to the project left last.
- **`termide -r` / `--restore`** reopens the last run's projects at startup, in the project that run was in. Without a saved set it is an ordinary launch, so it is safe in a shell alias.
- **Failed agent runs offer a way on.** A subscription limit, a rate limit or a network outage is recognised, with its reset time, and the panel offers to wait until the reset, retry, keep retrying, compact, restart a dead external agent, switch agents or stop. A retry sends no new message. `[ai] on_limit = "ask" | "wait" | "stop"` lets an unattended `/goal` or `/loop` wait out a limit.
- **Subagents work in parallel and on any connection.** The read-only calls of one reply (reads, searches, fetches, `recall`, look-only commands) and delegated tasks now run side by side. A connection names, in `subagents`, where its delegates run, and on Claude Code a delegate can be a fresh Claude Code session. Subagents get the MCP servers' tools, show their tool calls in the task block, honour an agent's subagent turn limit, and their tokens, like the `auto` reviewer's, count in the session totals.
- **Cap the requests a connection serves at once** with `max_concurrent_requests`, so several panels, subagents and the reviewer do not crowd a local server; a waiting request shows ⏳ with its place in the queue.
- **Each connection can name its `auto` mode reviewer**, and a Claude Code or Codex subscription can serve as one. External agents are now reviewed in `auto` mode too.
- **External agents are level with the built-in loop.** A message typed during a turn steers it where the agent supports that; the model, reasoning level and the agent's other options (on a new **Options** chip) switch at any time and survive a reopen; the agent's own slash commands join the `/` list; `/goal` and `/handoff` work; Codex and Gemini CLI get `recall`, `skill`, `question` and `suggest_command`. The Model chip shows the model's own name and a spinner while the agent starts.
- **An `icon` in an agent's `AGENT.md`** replaces the 🤖 in its panel header, the agent picker and the AI menu.
- **Six night-path themes**: `black-earth`, `moonlit-dew` and `fireflies`, with their daytime light pairs `dry-path`, `morning-mist` and `summer-meadow`.

### Changed
- **Typing on a chat block goes to the prompt** instead of being swallowed.
- **The first click on an unfocused agent panel only focuses it.**
- **The agent's welcome banner scrolls as one page**, so on a short panel the fields make room for the recent sessions.
- **`suggest_command` reads as a shell call** in the chat, with its own "Suggesting" action.
- **The Projects menu no longer has a Switch project item**; the list below it and `Alt+\` do the same.
- **The Permissions guide states that agent tools run unsandboxed**: permissions are a control, not isolation.

### Fixed
- **Copying an agent answer copied its drawn rows**: the `›` mark, code block bars and breaks where the panel wrapped, so a copied command would not run.
- **An unused agent panel forgot its connection, model and options** when the project was reopened, and switching connection or agent emptied the prompt.
- **`termide -r` added the directory it was started from** to the saved set of projects.
- **The journal's level pills could not be toggled from the keyboard**; plain `1`…`5` now do it.
- **A message sent to an external agent stayed on the queue strip** after its turn had taken it.
- **Claude Code wrote commands as `! cmd`** in its replies instead of offering them on a card.
- **A subagent kept running after Stop** until its next event, and showed nothing while it waited for a slot.
- **Connection passwords could appear in debug logs.**

## [0.39.0] - 2026-10-06

[0.39.0]: https://github.com/termide/termide/releases/tag/0.39.0

### Breaking Changes
- **An agent is defined by one `agents/<name>/AGENT.md`.** Its settings (`description`, `model`, `mode`, `tools`, or `command` for an external agent) live in the front matter and the prompt template in the body, like a `SKILL.md`. `SOUL.md` and `agent.toml` are no longer read: move their content into `AGENT.md`. A directory under `agents/` without an `AGENT.md` no longer defines an agent; an empty one will do.
- **The default agent is `ai/agents/default/AGENT.md`.** An existing `ai/AGENTS.md` is moved there on start, so your edits stay in effect; `ai/AGENTS.md` is not read afterwards.

### Added
- **The agent recalls what the project already knows.** A read-only `recall` tool searches earlier agent sessions, the git history and the project's files together and returns cited results, with no memory store to curate. It also reaches a directory the panel moved to outside the project, can answer from its results with a model of your choice, and runs headless as `termide --recall`. Time limits are under `[ai.recall]`.
- **Plan mode works the task through with you.** The agent explores, then settles the open decisions in rounds of question cards, each with a recommended answer, before it writes the plan. It can delegate searches to read-only subagents. The plan card can carry the plan out from a clean context, which drops what was read along the way and keeps your messages and answers word for word. `←` and `→` step back and forth between the model's questions.
- **Claude Code, Codex and Gemini CLI get the tools of termide's MCP servers**, beside their own, and every call goes through termide's checks. On Claude Code, termide's tools show in the Tools chip and the checklist again and can be switched off. External agents also get the plan card, and Claude Code learns when plan mode switches mid-session.
- **A session carries over between agents.** Reopening a session, or switching it to an external agent, resumes that agent's own session where it can, and otherwise starts the new one with a recap of the conversation. An external agent's tool calls are now logged in the session, so `recall` and a reopened session see them.
- **Reopen the projects of the last run** from the `Projects` menu. The set is saved whenever it changes, so it also survives a crash; reopened projects load only when you enter them.
- **Links open the same way everywhere.** A Markdown link in the agent chat keeps its address, and a path or URL in a tool headline opens with `Ctrl+click` across all the rows it wraps over; holding `Ctrl` highlights the whole link. Bare web addresses in Markdown become links. A followed link opens by the same rules in every panel: a web address by `[viewer] open_links`, a directory in the file manager, a file where `Open…` would open it, an image by `open_images`.
- **Edit each key of a binding in the settings.** `←`/`→` walk the keys of an action, `Enter` replaces the one under the cursor or adds a new one on the `[+]` button, and `Delete` removes the selected key. A chord the action already answers to is refused.
- **The help panel lists the agent panel's keys.**
- **The agent reports mistakes in its definitions**: front-matter keys nothing reads and tool texts with an empty body or named after no tool.
- **What the model is told about each built-in tool lives in `ai/tools/<name>.md`** and can be edited like the service prompts.

### Changed
- **Waiting panels and projects are marked with a bell instead of a colour.** The 🔔 takes the place of the panel icon (`!` without emoji icons), and entering a project moves the focus to the panel that waits.
- **The agent chat reads quieter.** An edit shows its diff hunks with the added and removed counts in the headline; a tool call's prefix turns success or error colour once it finishes; long read, edit, search and fetch headlines wrap instead of clipping; finished reasoning dims; the cursor and run controls dim in a background panel.
- **In the agent prompt, `↑`/`↓` move through wrapped rows** before recalling history, and a recalled request opens with the cursor at its start.
- **More read-only commands pass plan mode**: printing `sed`, listing `git tag`, `git branch`, `git stash` and `git worktree`, other git reads, and the listing and viewing forms of `gh`, `glab` and `tea`. A refused command names the part that is not read-only.
- **Compaction shows its progress** and the new context size as soon as it ends.
- **The operations panel follows you across project switches**, and a command running in another project names it.

### Fixed
- **Dismissing a build report with `Enter` could quit termide.** A quit refused with `Esc` stayed armed until the next modal closed. Quitting now takes an accepted confirmation.
- **A report finishing over an open question replaced it** and lost the answer; it now waits until the question is answered.
- **Long calls from Claude Code to termide's tools timed out** after five minutes, and one long call held up every other; a question card the agent gave up on stayed open.
- **Styled text split words apart**: `**bold**ly` read "bold ly" and `[docs](u).` read "docs .".
- **The context bar ran up to a cell ahead** of the figures beside it.
- **The auto mode reviewer and the recall solver failed** on a connection that names no model.
- **Claude Code could not ask a question or offer a command on a card**: its `question` and `suggest_command` calls found no one to ask, so commands ended up as text in its reply.
- **Long lines in code blocks were cut off** at the panel's edge in the agent chat and the Markdown and HTML viewers; they now wrap.
- **A paused run's controls carried over into a newly opened session.**

## [0.38.0] - 2026-10-04

[0.38.0]: https://github.com/termide/termide/releases/tag/0.38.0

### Added
- **Projects stay open in the background.** Switching to another project no longer closes the one you leave: programs in its terminals keep running, its agents keep working and unsaved edits stay as they were. A project stays open until you close it or quit. The `Projects` menu and the `Alt+\` switcher list the same projects in one flat list — the open ones first, sorted by path, then the others, the most recently used first, with the time you last worked on them. ● marks the current project, ○ one open in the background and 🔔 one whose panel waits for you (an agent's question or finished work, a terminal bell); while any does, the `Projects` title is highlighted. `Alt+\` then `Enter` goes back to the project you left last. `Delete`/`F8` closes a background project, or deletes the saved layout of one that is not open, after a confirmation; quitting names the background projects that still run something. `prev_project`, `next_project` and `goto_project_1`…`goto_project_9` switch by keyboard; they ship unbound, see [`doc/en/keybindings.md`](doc/en/keybindings.md). Requested in [#61](https://github.com/termide/termide/issues/61).
- **Files travel through the system clipboard.** `Ctrl+C` in the file manager puts the selection on the clipboard as files, so Finder, Explorer or a file manager pastes them as files, and `Ctrl+V` (also `Cmd+V`) pastes files copied there into the panel. `Ctrl+X` marks the selection as cut, so the next paste moves it, and the confirmation says Move before anything is deleted; a cut is refused in a remote panel or inside an archive rather than turning into a copy. Paths copied as text paste too. Linux keeps a text-only clipboard. See [`doc/en/file-manager.md`](doc/en/file-manager.md).
- **An `auto` permission mode with a reviewer model.** What would put a permission card up is decided by a separate model call that sees your messages and the agent's calls, never tool results, so content from files and pages cannot talk it into anything. Rules, plan mode and hooks still come first, and a block reaches the agent with its reason. Every call records who decided it. `[ai] auto_reviewer` picks the connection.
- **Rewind to a chosen message.** `Esc` in the empty prompt (or `F4`) lists the messages you sent above the prompt; picking one rewinds the conversation to before it and puts the message back in the input. When files changed since, a card asks whether to restore the files, the conversation or both.
- **Fork a session.** `F5`, `/fork` or the `[≡]` menu copies the session into a new agent panel, which continues from the same point while the original carries on; the copy is named `Refactor (2)`, `(3)` and so on.
- **Run shell commands from the agent prompt.** `$` in the empty prompt turns it into a shell line that runs at once without asking the model; the agent reads the command and its output at your next message. A new `suggest_command` tool lets the agent hand you a command instead of running it, on a card offering Run, Edit first, Copy and Don't run.
- **MCP servers over HTTP.** `url` servers in `.mcp.json` connect over streamable HTTP, with server push, OAuth sign-in (grants kept in `mcp-auth.json`) and `/mcp reload`, `login` and `logout`. `.mcp.json` is read from the panel's directory and every directory above it. Each server keeps one live status line, and the open toolset checklist fills in as servers connect.
- **Save the agent chat as Markdown** with `Ctrl+S`.
- **A livelier welcome banner.** It draws the project logo, is titled by the agent with its description, lists notices that arrived early under it, dates sessions to the minute, and lets a fresh session pick its directory with a click.
- **URLs in the agent chat open with `Ctrl+click`**, and a fetched URL is dimmed.
- **Built-in language servers for PHP, Terraform and Docker** (`phpantom_lsp`, `terraform-ls`, `docker-language-server`, with its telemetry turned off), used automatically when the binary is on `PATH`. Dockerfiles and Compose files are recognized by name. `.tsx` and `.jsx` files now start the TypeScript server.
- **Lua** syntax highlighting and outline.
- **Tabs reach the next tab stop.** A tab used to be drawn one column wide whatever the tab size; it now spans to the next stop everywhere the editor measures text — drawing, the cursor, clicks, wrapping and scrolling.
- **`.` toggles hidden directories in the directory picker.**
- **A bell from a terminal asks for attention**: the header of a terminal panel that is not focused turns the warning colour until you focus it.

### Changed
- **New agent sessions start in `auto` mode.** Pick another starting mode in the settings.
- **Service prompts and the root prompt template are read from the configuration directory only.** A repository can no longer ship a `.termide/ai/system/` or `.termide/ai/AGENTS.md` of its own that changes how the agent summarises, plans or judges, or drops its base guidelines. A project's conventions still reach the prompt through its `AGENTS.md` instructions.
- **Your own `[lsp.servers.*]` entries add to the built-in servers instead of replacing them all**; an entry for a built-in language changes only the fields it sets.
- **The Projects menu is a flat list instead of a directory tree**, and deleting the saved layouts of every project in a directory at once is gone with it. The `Alt+\` switcher shows one row per project with an inverted cursor.
- **Up and down keep the cursor in its screen column**, also across short lines without word wrap.
- **Auto reasoning reaches local servers.** A connection left to `auto` now sends the chat template's `enable_thinking` switch to servers on this machine or the local network (llama.cpp, vLLM, omlx, LM Studio), so their Reasoning chip appears.

### Fixed
- **Pasting a file into its own directory could empty it.** Choosing Overwrite on the conflict truncated the source before copying it onto itself. A copy onto itself now gets the next free name (`notes (1).txt`), a move onto itself does nothing, and copying or moving a directory into itself is refused.
- **A panic in one detached instance could take down every other instance** served by the same daemon; the web tools could likewise fail for good after one error.
- **On Windows, paths showed a `\\?\` prefix** in panel titles, bookmarks, git and the terminal.
- **Diagnostic underlines, completion and code actions sat in the wrong column** on lines with tabs, a repeated diagnostic was counted twice, and git diffs lost the indentation of tab-indented lines.
- **A click in a long, scrolled text field landed on the wrong character** and the field jumped back to its start; the editor's find bar now takes mouse clicks.
- **The status bar misplaced text with wide characters.**
- **The language server could receive requests before it was initialized.**
- **The toolset checklist dropped changes when closed without `Enter`**, and the agent banner's labels were not translated.
- **The rename dialog showed a "Move … to:" hint.**
- **The fullscreen column expanded when a fit-height panel took focus.**
- **russh updated to 0.63** for open security advisories in SSH connections.

## [0.37.0] - 2026-09-30

[0.37.0]: https://github.com/termide/termide/releases/tag/0.37.0

### Added
- **Archives open in the file manager like directories.** `Enter` on a zip, a tar (plain, `.gz`, `.bz2`, `.xz`, `.zst`) or an ISO 9660 image lists it read-only, and `..` or `Backspace` at its root goes back to the directory holding it. Files can be viewed, copied and extracted out of it with progress, pause and cancel; commands that would change the archive are refused up front. Archives open wherever they lie: on the local disk, on a connected server, or inside another archive. An encrypted zip (ZipCrypto or AES) asks for its password, and asks again after a wrong one. Zip names written by Russian Windows (CP866) come out as Cyrillic instead of box drawing, and an ISO image shows its Rock Ridge or Joliet names when it has them. Entry names are treated as untrusted: nothing is ever extracted outside the target directory. See [`doc/en/vfs.md`](doc/en/vfs.md).
- **Pack the selection into an archive with `P`.** The file manager asks where to write it, `<name>.zip` next to the selection by default, and the suffix picks the format: zip or tar (plain, `.gz`, `.bz2`, `.xz`, `.zst`). Permissions, modification times and symlinks are kept, the archive only appears once it is complete, an existing file is never overwritten, and the run shows in the Operations panel. The key is `file_manager.keybindings.pack`.
- **A reasoning level per model.** The **Reasoning** chip now opens a level picker (off, minimal, low, medium, high, xhigh, max) offering what the model accepts, and is hidden when the model cannot be asked. Before, the on/off switch never reached the server, so no model was actually asked to reason. Anthropic models get adaptive thinking or a thinking budget; OpenAI-compatible connections choose how to ask with `reasoning_param` (`reasoning_effort`, the chat template's `enable_thinking`, or nothing). `[ai] reasoning` replaces `prefer_reasoning`, which is still read as `high` or `off`.
- **The prefill shows live.** Until the first token arrives the footer shows how long the model has been reading the prompt and roughly how big it is. With `prefill_progress` on a connection (also in the settings modal), a llama.cpp server reports its progress and the line shows a bar, the tokens read out of the total, and the speed.
- **Recent sessions on the agent's welcome banner.** A fresh session's banner lists the directory's other sessions, newest first. A click or `Enter` opens one, `Tab` moves into the list, and `Delete`/`F8` deletes the session under the cursor. Sessions open in another panel are left out. The banner now sits at the top of the panel, leaving the room below to the list.
- **Save a web page as Markdown.** `Ctrl+S`, or **Save page as Markdown…** in the HTML viewer's `[≡]` menu, saves the page with its headings, lists, code, tables and links, relative links made absolute. Like a reader mode it keeps the page's main content and leaves out navigation, sidebars and footers. Requested in [#56](https://github.com/termide/termide/issues/56).
- **Web pages show that they are loading.** `Ctrl+G` with a URL opens the viewer at once, with a spinner and the URL in its title, and fills it when the page arrives, or shows the error. A followed link keeps the page on screen and spins the title until the next one arrives. Several pages can load at once, and closing a viewer drops its request.
- **`Ctrl+A` in the HTML and Markdown viewers** selects the whole document, so `Ctrl+C` copies the page.
- **Conditional sections in prompt templates.** `{{if name}} … {{else}} … {{/if}}` drops a section when its value is empty. The shipped system prompt uses it to leave out empty sections, such as a skills section in a session without skills.
- **An agent's `tools` list can leave out `task`**, so that agent cannot delegate.
- **Checklist groups toggle from their heading.** In the **Tools** picker, the checkbox on a group's heading switches the whole group, and shows `[-]` while the group is partly on.
- **The AI menu lists agents, skills and prompts with their descriptions.**

### Changed
- **"Allow always" and "for the session" are offered only where the rule can vouch for the calls it will allow.** One click on a permission card could grant `rm *`, `git push *` or `env *`, which also vouches for whatever program `env` runs. A lasting grant now needs a single command whose program is known, and neither lasting grant is offered for a command that destroys what it touches or runs a program its name does not tell. Denying for the session is still offered.
- **The shipped system prompt is shorter.** It no longer lists the tools, which the model already receives with their descriptions. It no longer carries a date, which went stale in a long session and was in UTC; instead it tells the model to check the date, a file or the history with a tool rather than guess, and to say when it did not check.
- **An empty `SOUL.md` means no system prompt.** It used to fall back to the shipped prompt.
- **Modals close on a click outside them**, as they do on `Esc`: selection lists, checklists, input prompts, confirmations and info windows. The pickers the agent panel opens could only be left with `Esc`.
- **The file manager no longer stalls in repositories with huge ignored directories.** Git status used to walk every ignored directory, which took up to 19 seconds per directory load with a large `target/`. A directory that no ignore pattern matches but that holds only ignored files now shows its files dimmed, not the directory itself.
- **File manager statuses and item counts are translated** in all fifteen languages.

### Fixed
- **Indented files scrambled the screen.** Since 0.35.0 a TAB in the editor was written to the terminal as is, so the rest of the row landed at the next tab stop and the screen slowly filled with fragments of earlier frames, on every terminal. Control characters now render as blanks in the editor, the status bar and other text cells. Reported in [#55](https://github.com/termide/termide/issues/55).
- **`Ctrl` shortcuts on a Cyrillic layout.** `Ctrl+С` did not interrupt a program in the terminal; a `Ctrl` chord on a letter of another layout now goes out as the Latin key under the same finger. Text fields (select all, copy, cut, paste, undo), the find bar's `Ctrl+R`, and the letter shortcuts of modals and panels (`y`/`n`, `j`/`k`, `q`, …) now work on any layout too.
- **Copying from a server could copy a local file instead.** A batch copy or move of a remote path that also existed locally (`/etc` on a server) read it from the local disk. Sources now come from the panel they were selected in.
- **A `$(…)` in a command made every part of the line ask**, and answering the card could write rules such as `cd *` or `ls *` to the configuration, which silence the built-in check of those commands' dangerous flags. The substitution now counts only for the part that carries it.
- **Multi-line prompts were shown as one line in the transcript.**
- **Long options and answers of the agent's questions were cut off**; they now wrap.
- **The Save As field could not be selected with the mouse**, and a click on a long path landed on the wrong character. A click now places the cursor, a drag selects, and a paste goes into the field.
- **Going up in a remote panel left the cursor on the old row**; it now lands on the directory just left, as in a local panel.

## [0.36.0] - 2026-09-28

[0.36.0]: https://github.com/termide/termide/releases/tag/0.36.0

### Breaking Changes
- **`--list-sessions` is gone, and shell completions installed by 0.35.0 must be installed again.** A detached run is now an *instance*, and the flag that lists them is `--list-instances`; the old spelling is removed rather than hidden, so a script that still calls it fails loudly instead of quietly getting nothing. The completion scripts that `termide --install-completions` wrote in 0.35.0 call `--list-sessions` to offer the ids after `--attach`, so after upgrading run `termide --install-completions` once more. The `.deb`, `.rpm` and AUR packages update their system-wide copies on their own, but a copy that `--install-completions` placed in your home directory stays as it was and keeps calling the old flag. See the "Session now means one thing" entry below for the rest of the rename.

### Added
- **Built-in coding agent.** A new panel (`Alt+A`, Windows → Agent, or **Open Agent** in the command palette) where you describe a task and a language model carries it out in your project: it reads files, edits them, runs shell commands, searches the web and asks you when a decision is yours. Like a new terminal, the panel works in the directory of the panel that had focus. Each `Alt+A` opens another panel, so several agents can work side by side, and two panels never share one session. An agent panel is saved with the project layout and comes back on the session it was in. See [`doc/en/agent.md`](doc/en/agent.md).
- **A conversation made of foldable blocks.** Your message, the agent's reasoning, each tool call and the answer are separate blocks, each opened by a glyph and an action (`$ Running`, `< Reading src/main.rs`, `± Editing`, `↓ Fetching`, `& Delegating to reviewer`, …). Reasoning and tool calls fold to their one-line headline; `[ai] fold_blocks` (**Fold blocks** in settings) sets whether that happens immediately, once a block finishes, or never. `Ctrl+O` unfolds every block and keeps new ones unfolded until pressed again. `Tab` moves into the chat, where `↑`/`↓` pick a block, `Space`/`Enter` or `→`/`←` unfold and fold it as in the file manager's tree, `o` opens it in its own read-only panel and `Ctrl+C` copies it. A click selects a block and a second click folds it; a mouse drag selects transcript text the way a terminal does. Edits show a coloured diff. Every block carries a dim time and `✓`/`✗`, a tool call its duration (`🕒 6s`), and a turn its prefill and generation figures (`⏫ 6s (↑42k, 7k tok/s)`, `✍️ 12s (↓5k, 420 tok/s)`). While a run works, an animated run clock under the last block counts its total time, and it freezes when the run ends. A fresh session opens on a banner naming the connection, model, agent and tools, each a click away from its picker. The status bar holds the agent, **Permissions**, **Reasoning**, connection and model chips, plus the session's token totals (`↑` billed input, `↻` cache hits, `↓` output) and the context window as a fill bar.
- **The prompt box.** `Enter` sends; text typed while the agent works is queued in a strip above the input and goes out as one message at the next turn, and `↑` takes the queue back to edit. `↑`/`↓` also recall earlier requests. `@` completes a file or directory path from the panel's directory with fuzzy matching (`@srmain` finds `src/main.rs`), leaving out what git ignores. A paste of more than five lines or 2000 characters is held as a `[#1 pasted 40 lines]` placeholder and spliced back in on send; pasting it again unmasks it. The box wraps long lines and grows to half the panel. It selects, cuts, pastes and undoes like every other input. The run controls on its top border pause (`[‖]`), continue (`[▶]`) or stop (`[■]`) a run.
- **Permissions, with five modes.** Nothing that changes the project runs unasked. A card above the input offers allow once, allow for the session, allow always in this project or everywhere, deny, deny for the session, deny with a reason the model reads, or stop the run. Allowing always writes a rule to `[ai.permissions]`. Rules are per tool, and the strictest match wins. A shell command is judged part by part: `cargo build && rm -rf target` needs both halves allowed, termide follows `cd` through the line, and a quoted script or here-document stays one command. Reading inside the project and a list of look-only commands (`ls`, `rg`, `git status`, …) never ask. The **Permissions** chip and `Shift+Tab` switch between `ask`, `plan`, `edit`, `configured` (the default) and `all`, and a change reaches a running task at its next tool call; settings pick the mode new sessions start in. In `plan` mode nothing that could change anything runs; the agent answers with a plan, and a card then offers to carry it out, accepting edits or under the configured rules. A panel waiting on you while out of sight turns its header the warning colour and rings the terminal bell, as does a long run that finished; `bell_on_attention = false` silences the bell.
- **Connections to any model.** Models are configured as named connections under `[ai.connections.<name>]`, each with a `provider`, `base_url`, `model`, `api_key_env` and `context_window_fallback`, and edited on a **Connections** page in the settings modal's new **AI** section. `openai_compatible` covers local servers (llama.cpp, Ollama, vLLM, omlx), OpenAI, OpenRouter, the Gemini API and most gateways, with no key needed for a local server. `anthropic_compatible` speaks Anthropic's Messages API. An API key is read from the environment variable `api_key_env` names and never stored in the config. A connection may leave the model to the provider, and when the endpoint reports a model's context window, the panel uses it; `context_window_fallback` applies only when it does not. The **Connection** and **Model** chips switch a session to another connection or model and carry the conversation over; the session log records both, so a reopened session continues where it ran. **Reasoning** turns extended thinking / `reasoning_effort` on or off per session (`prefer_reasoning`, on by default). By default no output limit is sent (`max_tokens_per_turn = 0`).
- **Claude Code, Codex and Gemini CLI in the same panel.** The `claude_code`, `codex` and `gemini_cli` providers drive those CLIs over the Agent Client Protocol through `npx`, on their own sign-in or subscription; a **Model** chip lists each agent's own models. Claude Code runs on termide's system prompt and tools, served to it over a local MCP server, so every call goes through the same permission mode, rules, plan mode and `/undo` checkpoints as the built-in loop. Codex and Gemini CLI keep their own tools and are put in the approval modes that match the panel's. Any other ACP agent can be added with an `[acp]` table in an agent's `agent.toml`. An external agent's permission requests go through termide's rules and session answers first, so nothing already allowed is asked twice.
- **An `ai` directory for everything the agent reads.** It exists at three levels: the panel's directory, the project root (`.termide/ai/`) and the configuration directory. The system prompt is a template, `AGENTS.md`, assembled from files alone; `/prompt` shows the result. The service prompts are files as well: compaction, plan mode, `/goal`'s judge and `/handoff`. Further agents are directories under `agents/`, with an optional `SOUL.md` and an `agent.toml` naming a description, model, mode and a subset of tools. With more than one agent, a `task` tool hands a self-contained job to another agent, which reports back only its final answer. Skills in the agentskills.io shape (`skills/<name>/SKILL.md`, also `.agents/skills/`) are listed in the prompt and loaded on demand, or sent by hand as `/name args`. Prompt templates (`prompts/<name>.md`) and executable command scripts (`commands/<name>`) run as `/name args`, and a script that came with the project asks first. MCP servers in `mcp.toml` join over stdio as `server__tool`. Command hooks in `hooks.toml` run around tool calls and may block, rewrite or approve them. Shims in `shims/` shadow shell commands to save tokens. The agent follows `AGENTS.md` (or `CLAUDE.md`) files from the filesystem root down to its working directory. The **Tools** chip switches built-in tools, skills and MCP tools off for a session. Shipped files are kept current on upgrade, and a file you edited is left alone, with the new version written beside it as `<file>.new`.
- **Web tools.** `web_search` and `fetch` work through a local Chrome, Chromium, Edge or Brave, on a profile of the agent's own that has none of your logins. The browser runs without a window by default; when a search engine asks for a human check, a window opens to solve it. **Show browser window** in the AI menu shows the browser so you can watch it work. Without such a browser, `fetch` falls back to plain HTTP. `[ai.web]` picks the backend, the search engine (DuckDuckGo, Bing, Google, Yandex, or a file of your own) and the window mode.
- **A `question` tool.** The agent can put up to four questions to you in a card, with a note per choice, one or several picks, and a line for your own answer. Declining stops the run.
- **Sessions, and taking work back.** Every session is a JSON Lines log under `ai/sessions/` in the configuration directory. `F7` starts a new session, `F6` switches between this directory's sessions, `F8` deletes one, `F2` renames it and `F3` shows its details (also `/usage`). The new **AI** menu in the menu bar browses and edits agents, sessions, skills and prompts at both project and global level. A session you never sent anything to is discarded on close. `/undo` restores the files the last request edited or wrote and rewinds the conversation to before it, and `F4` rolls back to a chosen checkpoint. When a session nears the context window, older messages are summarised automatically, and `/compact [focus]` does the same on request. Command output is cleaned for the model before it enters the context: escapes, progress redraws and repeated build lines are stripped, and the passing tests of `cargo test`/`nextest`, `pytest`, `go test`, `jest` and `vitest` are dropped. The raw log stays on disk.
- **Built-in slash commands.** `/new`, `/clear`, `/rename` (`/name`), `/compact`, `/undo`, `/usage` and `/prompt`. `/pause` and `/continue` pause a run between tool calls and resume it. `/loop [interval] <prompt>` re-runs a prompt on an interval or back-to-back. `/goal <what to achieve>` works autonomously until a separate judge call says the goal is reached. `/handoff` writes a brief of the unfinished work, which you can save to `HANDOFF.md` or open as a new session. A built-in command always wins over a template, script or skill of the same name, and names defined more than once are reported.
- **Headless runs.** `termide --prompt "..."` (or `--prompt -` to read the prompt from stdin) runs one task without the UI and prints the answer, for scripts and CI. `--agent` picks the agent, and `--output json` or `stream-json` gives a machine-readable result. With no one to answer a card, it does only what the rules and the mode already allow.
- **Take over or end a detached instance from outside.** `termide --attach <ID> --force` (`-f`) takes an instance over from a client left attached on a locked desktop or behind a hung SSH link, and the displaced client is told so. `termide --kill <ID>` ends a wedged instance with everything running in it, and completion offers ids after `--kill` too. Requested in [#53](https://github.com/termide/termide/issues/53).
- **The Open prompt suggests paths and opens on `Ctrl+G`.** **Windows → Open…** now lists suggestions as you type. A name is matched fuzzily against the project's files, skipping what git ignores; a path starting with `/`, `~/`, `./` or `../` completes from its directory. `Ctrl+G` opens the prompt from every panel except the file manager, where the same suggestions now drive its "go to path", and the terminal, which passes the key through. The Markdown and HTML viewers' own `Ctrl+G` gives way to it. Requested in [#50](https://github.com/termide/termide/issues/50).
- **View a branch without checking it out.** Choosing a branch in Git Status only changes what the panel shows. A branch checked out in the main copy or a linked worktree shows that working copy, and staging, committing, push and pull act in it. A branch checked out nowhere shows how far it is ahead of and behind the main copy's branch, with a `[Checkout]` button; a refused checkout shows git's message as an error. The branch lists in Git Status and Git Log mark the main copy's branch with `●` and a worktree's with `⧉`, and a linked worktree no longer shows up as a repository of its own. `[Log]` opens the log on the same branch.
- **The Projects menu lists every known project as a directory tree.** Single-child chains fold into one row, and the current project is shown in bold. `Delete`/`F8` removes the saved layout of a project, or of every project in a directory, after a confirmation. The current project is never deleted.
- **The system monitor understands APFS.** All volumes of one APFS container share a single space pool, so the disk list shows them as one row instead of six identical ones, with the filesystem type in a second column.

### Changed
- **"Session" now means one thing.** The word used to cover three things: the saved panel layout of a directory, a detached run that outlives its terminal, and now a conversation with the agent. The first two are renamed, so "session" belongs to the agent alone, as it does in every other coding agent. Saved layouts are now **projects**: the menu is `Projects`, and storage moves from `<data>/termide/sessions/` to `<data>/termide/projects/`. Existing layouts are moved across automatically on first launch, whatever an older termide writes to `sessions/` afterwards is folded in on the next launch, and the Journal reports what was moved. A detached run is now an **instance**: `--list-sessions` becomes `--list-instances` (see Breaking Changes), and `Options → Detach session` becomes `Detach instance`. Configuration keeps working as written: `session_retention_days`, `open_sessions`, `new_session` and `detach_session` are still read as `project_retention_days`, `open_projects`, `new_project` and `detach_instance`.
- **The editor follows its file on disk.** A buffer without unsaved work used to show `[changed on disk]` and wait for `Ctrl+Shift+R`, which then put the cursor back at the top. It now reloads by itself when a formatter, a checkout or the agent rewrites the file, and keeps the cursor and scroll position, clamped when the file got shorter; `Ctrl+Shift+R` keeps them too. A buffer with unsaved work behaves as before: it keeps its changes, shows the marker and refuses to save over the newer file.
- **One input bar under every panel.** The find/replace bar and the agent's prompt box are now the same widget, so they type, scroll, place the cursor and take focus the same way. The find/replace bar moves to the **bottom** of the editor, file manager, terminal, markdown, binary and HTML panels (it used to sit at the top). It gains a titled top border — `─ Find ─`, `─ Search ─` or `─ Replace ─` — that doubles as the divider from the content above. `Tab` still moves focus between the bar and the panel body.
- **Every text field edits the same way.** Find bars, settings fields and prompts now share one grammar: character and word movement, `Shift`+arrows and mouse-drag selection, `Ctrl+A`, the clipboard and undo/redo. A settings field used to take only typing and `Backspace`, and a find field could not select at all.
- **Lists that filter as you type rank by fuzzy match.** The command palette, the project switcher, the Git Status repository and branch selectors, and the editor's completion popup all now match fuzzily (fzf syntax: `'exact`, `^prefix`, `suffix$`, `!negated`) and list the best match first. The command palette used to promise fuzzy filtering while doing substring matching; it now also underlines the matched letters.
- **Git Log reads the whole history as you scroll.** The panel stopped at the first 100 commits. It now reads more as the view nears the end, `End` reads to the oldest commit, the scrollbar spans the whole history, and a reload keeps the selected commit in place instead of jumping to the top.
- **F5/F6 copy and move default to the other file manager.** The destination was the alphabetically first panel directory outside the source, so a pane in a subdirectory of the source was skipped, and a terminal or editor counted as much as a file manager. The nearest other file manager now wins, as in two-pane file managers. Prompted by [#54](https://github.com/termide/termide/issues/54).
- **Files given on the command line open where they belong.** `termide inventory.db` or an image used to fail with "Failed to read file", because every path went to the text editor. Text files still open in the editor, so termide stays a drop-in `$EDITOR`, while images, SQLite files, other binaries and directories go where the file manager would send them. Paths are made absolute first, so a language server started for `termide report.py` gets a real workspace root.
- **Markdown tables wrap their cells.** Columns are sized to their content, and a long cell wraps onto extra lines instead of being cut off.
- **Status bars keep their indicators on narrow terminals.** Background operations and disk usage sit flush right, and on a narrow bar the panel's own text is cut with an ellipsis instead of pushing the indicators out.
- **Every checkbox is drawn as `[✓]` or `[ ]`.** Settings used `[✓]`/`[✗]`, other modals `[x]`/`[ ]`, so a cross meant "off" in one place and "on" in another.

### Fixed
- **One bad setting no longer discards the whole configuration.** A value of the wrong type or out of range made the entire file fall back to defaults, and the next save from Settings then wrote those defaults over it. Such a value is now dropped on its own, the file is first copied to `<name>.bak`, and the warnings go to the Journal and to `--diagnostics`.
- **MySQL databases showed no tables.** MySQL 8 reports `information_schema` names as binary strings, which failed to decode, and the error was swallowed, so the panel showed no databases, no tables and every column as "Other". Text filters (`contains`, `starts with`, `ends with`) also failed on MySQL with error 1064, and a connection URL with a trailing space broke the reconnect after picking a database. Contributed by [@MathysHaubert](https://github.com/MathysHaubert) in [#52](https://github.com/termide/termide/pull/52).
- **Menu clicks landed on the wrong row.** Nested submenus (shells, themes, languages, command and bookmark groups) were hit-tested at a different width than they were drawn at, so clicking a shell did nothing while clicking the parent's shortcut column launched one. Near the screen edges, where dropdowns shrink, shift or scroll to fit, a click picked a different row or closed the menu. Contributed by [@MathysHaubert](https://github.com/MathysHaubert) in [#47](https://github.com/termide/termide/pull/47) and [#49](https://github.com/termide/termide/pull/49) (fixes [#48](https://github.com/termide/termide/issues/48)).
- **Disk sizes on macOS were 256 times too large.** Block counts were scaled by the preferred I/O size instead of the fragment size, so a 1.8 TB APFS volume showed as 464 TB. The percentages were right, which hid the bug.
- **Windows: the terminal ignored `cd`.** A terminal reported the directory it started in, so `Alt+F`, the directory switcher, the title and layout restore all missed every `cd`. It now reads the shell's directory, and a directory PowerShell announces with `OSC 9;9` or `OSC 7` takes precedence; `doc/en/terminal.md` shows the prompt setup.
- **Windows: other drives were out of reach from a drive root.** At a drive or share root, `..` and `Backspace` now open the directory switcher, which lists every drive, and the switcher spells its `cd` for cmd and PowerShell as well.
- **Deleting a project's saved layout also deleted those of the projects nested inside it.**
- **A detached instance could leave a frame on the shell's screen.** On attach, the hosted termide could paint a whole frame before entering the alternate screen, and it stayed on the shell's screen after `Alt+D`. The client now enters the alternate screen before any output.
- **An image stayed covered after a menu or modal over it closed.** Overlays drawn over an image are now painted over again once they go.
- **Pickers and settings measured text in bytes.** Cyrillic labels and `●` widened select modals up to the screen width, and a long multi-byte value could crash the settings modal. Both now measure display width.
- **`(indexing)` stuck in the editor title** for a language server that reports no progress.
- **The file manager's loading row acted as a file.** While a directory was being expanded, `Enter`, `F3`, `F4`, rename and batch operations could pick up its `…` placeholder. And with the cursor on an expanded directory, a new file or directory is now created inside it, where its visible children are.
- **Commands menu fixes.** A command with parameters run from the menu no longer skips asking for them, and in terminal mode the values reach the shell as `TERMIDE_PARAM_*` too. Saving, renaming or deleting a command edits `commands.toml` in place, keeping the other commands, their order and comments, and a new command with a taken identifier gets a free variant instead of replacing the other one. The report window keeps the output's indentation and blank lines.
- **The command palette's Switch directory opened the project switcher** instead of the focused panel's directory switcher.
- **Mermaid flowcharts.** An inline edge label (`A -- yes --> B`, also dotted and thick) became a node of its own, sibling boxes in one rank were spaced too tight, and edges attached to box corners.


## [0.35.0] - 2026-09-13

[0.35.0]: https://github.com/termide/termide/releases/tag/0.35.0

### Added
- **Zoom in the image viewer.** An image used to be drawn at its own size in the top-left corner of the panel, shrunk only when it did not fit, so a small icon sat in a corner of an otherwise empty panel and a photo could not be inspected closer than the panel allowed. It now opens fitted to the panel — as large as the width or height permits, aspect ratio kept, centred — and `+` / `-`, the mouse wheel over the panel, or the `[−]` `[+]` buttons in the status bar zoom around the centre of the visible part; the arrow keys pan a magnified image and `0` (or the `Fit` button) returns to the fitted view. The status bar shows the pixel size and the zoom as a percentage of the source pixels. Only the visible window is handed to the terminal's graphics protocol, so zooming into a large photo costs a crop rather than a full re-encode, and magnified pixels are drawn crisp instead of blurred.
- **Shell completions.** `termide --install-completions` writes the script for the shell in `$SHELL` where that shell looks for it: bash and fish then need nothing else, and for zsh the one `fpath` line to add to `~/.zshrc` is printed rather than written, since it has to land before `compinit` and rc files are the user's. `termide --completions bash|zsh|fish` prints the script for placing by hand. Loaded, it completes the options, the values `--log-level` and `--completions` take, and — the part that matters on a server with several detached sessions — the session ids after `--attach`, read from `--list-sessions` at the moment Tab is pressed. The scripts are hand-written and live in `completions/`, so packagers can install them without running the binary; the release tarballs carry them, and the `.deb`, `.rpm` and AUR packages install them system-wide. Prompted by the bash script shared in [discussion #45](https://github.com/termide/termide/discussions/45).

### Changed
- **The line-number gutter is only as wide as the last line number.** It reserved four digit cells for every file, so a three-line file carried three blank columns before each number. The gutter now takes what the buffer's line count needs — one digit for a short file, five for 10k+ lines as before — and hands the rest to the text. The content shifts one column when a buffer grows past 9, 99 or 999 lines; that trade was made in favour of the width, which a narrow terminal feels on every line.
- **Enter and double-click in Git Status open the file.** They used to stage or unstage it, so the gesture that opens a file everywhere else in termide silently changed the index here. Both now open the file in the editor; staging keeps its own keys, the header buttons and the popup menu. The help panel's Enter entry says so.
- **The Operations panel is as tall as its cards.** Opening it used to take an equal share of the column — half of it next to a single editor, the whole column under the fullscreen preset — for what is usually one progress card. It now asks for exactly the rows its cards need, grows and shrinks as operations start and finish, never claims more than half of the column (the cards scroll beyond that), and keeps that height through the fullscreen preset. Resizing it by hand switches it to an ordinary fixed height until it is closed. Panels declare this through a new `height_mode` in the `Panel` contract; every other panel keeps sharing the column as before.

### Fixed
- **Directory rows in Git Status were painted as created when most of their changes were new files.** The folder colour was the most common status among its changed files, so an existing directory with one modified file and two new ones turned green as if it had just been created, and one with a deletion and two additions did the same. A folder is now shown as created only when every change in it is an addition, and as deleted only when every change is a deletion; any mixture means the folder already existed and it is shown as modified, as the file manager's nested status does.
- **Directory rows in Git Status were not coloured by their contents.** The per-directory aggregate that gives a folder the colour of its changed files was computed only when a folder was folded or unfolded; a refresh rebuilt the tree without it, so after every update the directories sat in the plain text colour until one was toggled. The rebuild now derives it along with the visible rows, as the file manager's nested status has done all along.
- **Unfocused git panels showed stale content.** Watcher and git updates went in full only to the focused panel of each column; every other panel was "marked stale" and caught up when it next took focus — a rule from the accordion layout, where the focused panel was the only one on screen. With free heights the rest of the column is visible too, so a Git Status panel next to an editor updated its title counts (which the stale path refreshes) but kept the old file tree until clicked. Updates now go to every panel that shows content; only a panel collapsed to its title bar — by the fullscreen preset or a manual shrink — is marked stale, and it catches up as soon as it grows again, whether or not it takes focus. Git Log and Git Diff, which used to reload on every focus gain, now reload only when an update actually arrived while they were collapsed; live updates while visible are unchanged.
- **Windows menu entries opened their neighbour.** The shortcut annotation in 0.34.0 dropped the separator row under `Open…` from the list, while the row indices the dispatcher uses still counted it, so from `Terminal` down every entry ran the action of the one above and the shell picker never appeared. The row is back, and a test now ties the list to the indices.
- **Leftover fragments on panel borders and inside TUI applications.** The workspace's `unicode-width` fork had dropped the emoji sequence rules, so `✔️`, `⚠️`, `❤️`, skin-tone and ZWJ emoji counted as one column while every terminal draws them in two. ratatui's frame diff then shifted the rest of the row by a column and never repainted it, leaving pieces of a previous frame — a border line through `pi`'s editor, a stray cell on a panel border — until something else touched those cells. The fork now carries the upstream tables and state machine again, keeping only the Bengali spacing-mark override it was created for. Variation selectors are the one place terminals disagree — Ghostty, WezTerm and iTerm2 make `⏱️` two columns while `wcwidth` terminals such as alacritty and foot leave it at one — so termide asks the host terminal at startup (the attach client asks for a detached session) and follows its answer; the Journal records it, and `TERMIDE_VS16_WIDE=0|1` overrides it. ratatui's frame diff has its own workaround for such emoji — it writes the cell after them as an explicit blank, assuming the terminal kept them narrow — which on a terminal that widens puts that blank one column too far and shifts the rest of the row (`twoocolumnsswide`); termide now flags those cells as skipped before the diff runs.
- **The terminal grid understands character width.** Wide characters (CJK, emoji) occupy two cells, combining accents and variation selectors attach to the character before them, and skin-tone and ZWJ sequences stay one cluster. Before, every code point took exactly one cell: a padded full-width line with an accent wrapped onto an extra row and pushed a differential renderer such as `pi`'s out of sync, so old lines were erased in the wrong place, and the cursor sat a few columns off after any emoji. Erasing or overwriting half of a wide character now removes the whole character, as terminals do.
- **Minutes of stutter after opening a session with a large repository on macOS.** The watcher registered one non-recursive watch per directory, and notify's FSEvents backend rebuilds the whole event stream — thread teardown, thread spawn, `FSEventStreamCreate` over every path so far — on each of those calls, all on the main thread. A repo with a tracked `node_modules` (about 2,500 directories) kept the UI frozen for most of a minute or more. FSEvents is recursive by nature, so a repository is now a single recursive watch on its root, and events from `.gitignore`d subtrees are dropped when they arrive instead of by never subscribing to them. Linux keeps the per-directory inotify walk, which is cheap there.
- **`\[` and `\]` are no longer stripped from terminal output.** They were treated as bash prompt markers, but readline consumes those before anything reaches the terminal; program output such as regexes, LaTeX and escaped markdown lost the characters, and a backslash at the end of a line was held back or dropped.


## [0.34.1] - 2026-09-11

### Added
- **The hover popup's text can be copied.** `Ctrl+C` while the popup is open puts the symbol's type, signature or documentation on the clipboard instead of the editor selection — what a reader usually wants it for is pasting an unfamiliar signature or error into a search engine, and until now it could only be read and retyped. The copy carries the text as the language server sent it, not as the popup wrapped it.


## [0.34.0] - 2026-09-11

### Added
- **Detached sessions.** `termide --detached` starts a session that outlives the terminal it was launched from: close the SSH connection, come back hours later, `termide --attach`, and the editors, shells, LSP servers and long-running jobs are where you left them. `--list-sessions` shows what is running, and `Alt+D` — or Options → Detach session — lets go of the client without stopping anything. This is what `tmux` and `screen` give, without a second multiplexer between you and termide: no prefix key competing with termide's own bindings, and no second layer to configure for colours or mouse reporting. Unix only; Windows has no `fork`/`setsid` and its ConPTY model needs a different host.
- **`general.always_detachable`** makes every session detachable without having to remember `--detached` at launch. Off by default, because it changes what closing a terminal means: the session survives it, and so do its language servers and shells. Ignored for `$EDITOR`-style launches — `git commit` waits for the editor to exit, and a detach would tell it the edit finished when it had not.
- **Enum settings open a dropdown** instead of only cycling through variants. Enter and Left/Right stepped to the next value with no way to see what else was on offer or to reach a distant entry — workable for three icon modes, not for twenty-five themes. The list takes keyboard, wheel and click selection.

### Changed
- **`Alt+D` now detaches and `Alt+W` closes a panel.** Both letters were held by the WASD navigation alternatives (`Alt+W/S/A/D` mirroring the arrows), which are no longer bound by default; the arrows keep doing the navigation and `Alt+X`/`F10` still close. Those alternatives also covered terminals that swallow `Alt+<arrow>` — Ghostty rebinds `Option+Left`/`Right` to `ESC b`/`ESC f` out of the box — and that now belongs in the terminal's own configuration, which `doc/*/keybindings.md` explains. Configs still carrying the old defaults verbatim are migrated automatically; a binding you chose yourself is never rewritten, even when it names the same keys.
- **Menus show the shortcut of every action that has one** — Windows, Sessions, Bookmarks, Options, Commands and the panel context menu — in a dimmed column on the right. The keyboard route was discoverable only through the help panel or Settings. Commands, whose hotkey used to be glued onto the label as ` [Ctrl+K]`, now use that same column.
- **Reset to Defaults moved to the right of the button row**, next to Cancel, and the per-project buttons now read **Apply to Project** / **Remove from Project**. Reset sat between the two Apply buttons, where a miss while reaching for the project one wiped the configuration; "Create project override" named the file being written rather than what pressing it does.
- **The Keybindings group in Settings starts expanded.** It holds nine sections, and collapsing it by default hid every binding behind a step users have no reason to expect.

### Fixed
- **Settings did not respond to the mouse.** Clicking a control only moved the cursor and left the switch alone, and on a localised build the buttons could not be clicked at all: the renderer drew `[ label ]` character by character while hit-testing measured it in bytes, so every button past the first sat some columns away from where clicks landed.
- **"Reset to Defaults" was greyed out exactly when it had the most to do**, and left the Keybindings tab empty when it did run. It keyed off whether the modal had unsaved edits — the state it opens in — instead of whether the config differs from the defaults, and it installed a bare `Config::default()`, whose bindings are all unset.
- **Saving froze the entire keybinding table into `config.toml`.** Settings you never touched were written out on the first save, because the diff ran against a baseline whose bindings were all unset. A binding frozen that way stops tracking the defaults, so a later version that adds or moves one collides with the copy instead of applying it.
- **Settings showed only the first key of a multi-key binding.** `Close panel` answers to `Alt+W`, `Alt+X` and `F10`, but the list displayed `Alt+W` alone — and `Delete` then removed all three at once, two of them invisible. Every alternative is now listed, and `Delete` removes them one at a time (`Shift+Delete` clears the action outright), which also makes a multi-key binding editable at all: the capture dialog can only add.
- **The theme could not be changed from Settings on a fresh install.** Cycling looked the current value up in the theme list by position, and the stock config ships `theme = "default"` — a fallback name rather than a theme — so it found nothing and silently did not move.
- **A long field label ran into its own value.** The label column was fixed at 32 characters, which the longest English label already filled and a translated one overran.

[0.34.1]: https://github.com/termide/termide/releases/tag/0.34.1

[0.34.0]: https://github.com/termide/termide/releases/tag/0.34.0

## [0.33.0] - 2026-09-07

### Added
- Settings now exposes the **Database** and **Viewer** keybinding sections. The modal listed seven of the nine sections the configuration defines, so the database panel's six bindings and the viewer's two could only be changed by editing `config.toml` by hand.

### Changed
- The **git diff panel loads in the background**. It used to run `git status` twice plus a `git diff` for every changed file on the UI thread — and not only when opening: the panel refreshes on filesystem and git events, so editing a file anywhere in the repository froze the interface on each watcher tick. Measured on a warm cache, that was 90 ms for four changed files and 360 ms for thirty. The panel now opens immediately with a loading marker in its title and keeps showing the previous diff while the new one loads.
- **Language servers receive only the ranges that changed.** Every keystroke used to ship the whole document, which allocated a copy of the file and walked the entire buffer — a cost that grew with the file rather than with the edit, and was noticeable on multi-megabyte files. The whole document is still sent where ranges cannot be trusted: to a server that only advertises full synchronization, after a reload from disk, and when a backlog of unsent changes accumulates.
- The contributor gate now also checks for unused dependency declarations (`cargo machete`) and runs tests through `cargo nextest`, which cut the workspace suite from 21.5 s to 4.1 s. The pre-commit hook checks what is actually staged rather than the working tree, so splitting a session into separate commits no longer needs `--no-verify`.

### Fixed
- **Hover, completion, go-to-definition, find-references and rename asked language servers about the wrong token** whenever an emoji, a combining accent or a ZWJ sequence sat earlier on the same line. Editor columns count grapheme clusters while the Language Server Protocol counts UTF-16 code units, and one was being passed as the other; the two agree for ASCII and for the whole Basic Multilingual Plane, which is why plain text and Cyrillic were unaffected. Completion's own text edits were misread the same way and could replace the wrong span.
- **Opening an SFTP bookmark could take down the whole application.** Failing to start the SFTP backend panicked on whichever thread reached it first, which is the interface thread; it now surfaces as a connection error.
- **Cancelling a file copy left a truncated file behind** that looked like a finished one. The destination is now removed unless the copy completes. Note that cancelling a copy *over an existing file* now removes that file: it was already destroyed when the copy began, and a fragment posing as a complete copy is worse than its absence.
- **Creating a file or directory on an SFTP, FTP or SMB share froze the interface** for the length of the round trip — up to the backend's thirty-second deadline on an unresponsive server. The entry now appears when the server answers, and the interface stays usable meanwhile.
- **Double-clicking `some_long_name` selected only `some`.** Word selection treated `_` as a separator, while this editor's own vim motions and the terminal's double-click both already counted it as part of a word.
- Timestamps a year or older fell back to English in Bengali, Hindi, Indonesian, Japanese, Korean, Thai, Turkish, Vietnamese and Chinese: the `year` plural was missing from those nine translations.

[0.33.0]: https://github.com/termide/termide/releases/tag/0.33.0

## [0.32.0] - 2026-09-06

### Added
- Startup diagnostics for keybindings the terminal cannot deliver. On macOS, termide reports how many `Alt+<key>` bindings are lost to Option composing text, and lists the actions bound to a function key and nothing else, each with the setting that fixes it for the terminal at hand.
- `general.report_all_keys` (macOS only, on by default) — asks the terminal to report every key as an escape code, which is what makes `Alt+<letter>` hotkeys reachable there. Turn it off if you need dead-key or IME composition inside termide.

### Changed
- macOS: `Alt+<letter>` hotkeys work out of the box on terminals with the Kitty keyboard protocol (Ghostty, kitty, WezTerm, iTerm2 3.5+). Previously all ~25 of them were swallowed by Option's text composition.
- Continuous integration runs the full format / lint / test gate on macOS as well as Linux. macOS used to be built only at release time, so platform regressions could not be caught before a tag.

### Fixed
- **Save as, Reload, Redo, Search in files and Replace in files** (`Ctrl+Shift+S`, `Ctrl+Shift+R`, `Ctrl+Shift+Z`, `Ctrl+Shift+F`, `Ctrl+Shift+H`) never worked on any terminal implementing the Kitty keyboard protocol, on every platform.
- **Find references** could not be triggered by its `F24` fallback on xterm-style terminals: function keys above F12 were rejected when the binding was read.
- macOS: the file watcher ran out of file descriptors on any real project and crashed its thread, and panels re-ran git status in a loop — visible as a spinner appearing in panel titles roughly once a second.
- macOS: the terminal panel showed the directory it was opened in instead of the shell's current one, left the running command missing from its title, and never noticed a running process — so closing a busy panel asked no confirmation, and "open here", the directory switcher and the git panels' repository search all worked from the wrong directory.
- macOS: the resource monitor listed no disks at all.
- macOS: opening a bookmark that points at a file or a URL did nothing.
- Rebinding a key through Settings could store a chord that no keypress would ever match, most visibly for `Alt+<letter>` on macOS.

### Security
- Remote connection diagnostics no longer write the account's user name to the log. Two `VfsManager` error messages printed the raw provider lookup key, which embeds the user name; they now use the same redacted form (`sftp://***@host:port`) as the rest of the codebase. No password was ever logged.

[0.32.0]: https://github.com/termide/termide/releases/tag/0.32.0

## [0.31.0] - 2026-09-01

### Added
- The Structure panel now recognizes Alatyr `.al` files. Alatyr has no declaration keywords — a declaration binds a name to a value (`name := value`) — so the outline lists bindings and classifies the right-hand-side introducer: `fn`, `struct`, `enum`, `union`, `mod` and `brand`, including declarations inside inline `mod { ... }` values. Locals inside a function body are skipped, and `:=` inside strings or comments is not mistaken for a declaration. Works whether or not you have set up `[[highlight.custom_languages]]` for the extension.

### Fixed
- The editor's line-number column now grows for large files. It was fixed at four digits, so from line 10 000 on the number overran the diagnostic marker and the separator space next to the code; the width is now derived from the file's line count, keeping the four-digit minimum so ordinary files look exactly as before.

### Security
- Updated the `suppaftp` FTP client to 10.0.2, clearing RUSTSEC-2026-0271 (FTP command injection via CRLF in control-channel arguments). Command arguments — user name, password and remote paths — are now validated before they go on the wire, so a path containing `\r` or `\n` fails with an error instead of smuggling a second FTP command into the session.

[0.31.0]: https://github.com/termide/termide/releases/tag/0.31.0

## [0.30.0] - 2026-08-21

### Added
- Database viewer: values can now be edited. `Enter` on a cell opens it in place with a caret — `Enter` again saves, `Escape` discards — and `Space` opens the row dialog, where every field is editable next to the copy actions it already had. A column that accepts NULL gets a `NULL` checkbox; clearing a text field writes an empty value, not NULL. Editing requires a table with a primary key, since without one there is no way to name exactly one row; other tables stay readable and say why. A SQLite file is still held open read-only while browsing and reopened for writing only on the first edit.
- Panel scrollbars can be dragged with the mouse. Grabbing the thumb on a panel's right border (or the bottom border, where a horizontal bar is drawn) scrolls the panel to that position, following the cursor as you drag; the bar's track and borders without a bar keep resizing the layout as before. Works in every panel that draws a scrollbar, and dragging an unfocused panel's thumb scrolls it in place without stealing focus.

### Changed
- Terminal panels now track the shell's working directory. The title shows the directory you are actually in and follows a `cd`, the panel reports that directory to the directory switcher, to "open a panel here" and to the git panels' repository search, and a restored session reopens the terminal where you left off rather than where the panel was first created.
- Bulk file operations no longer walk the tree when they don't have to. Moving inside one filesystem is a rename, so it no longer scans the whole subtree first — for a 35k-entry tree that scan cost more than the move itself. Deleting reads the file type from the directory listing instead of a separate stat per entry, and reports progress on a timer instead of once per file. The burst of filesystem events that follows a large delete is collapsed per directory, which removes a visible pause after the operation finished.
- The delete confirmation now starts on "No", so a stray `Enter` cannot remove files. Other confirmations keep "Yes" as the default.

### Fixed
- Git panels no longer lose repositories. A repository open in one panel stayed out of the dropdown whenever another panel sat in a parent directory, the repository of the session's own directory was missing unless a panel happened to be inside it, and a repository the panel was opened for could disappear a moment after unrelated panel paths arrived.
- The elapsed-time counter in the operations panel now uses the current language's units instead of always showing `h`/`m`/`s`.

[0.30.0]: https://github.com/termide/termide/releases/tag/0.30.0

## [0.29.7] - 2026-08-01

### Security
- Updated the `russh` SSH library to 0.62.5, clearing advisory GHSA-m65r-rprj-r5rg (a server-side channel-lifecycle flaw). Termide only uses russh as an SFTP client, so the vulnerable server path isn't exercised, but the dependency is bumped to the patched release.

### Fixed
- A single invalid field in the config (most easily an `[lsp.servers.*]` entry with no `command`) no longer discards every other setting — configuration now degrades to the largest valid subset instead of silently falling back to defaults.
- Terminal panel: a leftover text selection is now cleared when the mouse wheel scrolls a mouse-tracking application (e.g. an agent or editor) inside the terminal, instead of the highlight staying stuck on screen and bleeding over the freshly scrolled content.
- The editor's "file changed on disk" message no longer points at a non-existent force-save shortcut; it now names the actions that actually exist (reload with `Ctrl+Shift+R`, or Save As).

### Changed
- Completed localization for the remaining 12 languages (de/es/fr/pt/ko/hi/ja/th/tr/vi/id/bn): the database viewer, in-files find/replace, and the remote-connection dialog strings are now translated instead of falling back to English; all bundled locales are now at full key parity.
- Corrected documented keybindings across the English/Russian/Chinese docs: the directory switcher is `Ctrl+\` (not `Ctrl+/`), "Add bookmark" is `Alt+B` (not `Alt+K`), and `Alt+P` opens the Settings modal.

## [0.29.6] - 2026-08-01

### Fixed
- Markdown and HTML tables now render inline formatting (inline code, `**bold**`, `*italic*`) and clickable links inside cells. Previously a formatted cell was left blank and its content leaked out as plain text below the table.
- The diagnostics panel no longer panics when the terminal is only a few rows tall.
- Git status and log panels no longer stack redundant background refresh workers during rapid `.git` activity (rebase, gc, fetch, large checkout), avoiding CPU and git-subprocess spikes.
- The editor's inline git diff no longer risks a git/SSH credential prompt being drawn over the interface, and now resolves diffs correctly for files opened through a symlinked path.

### Changed
- Git blame ages and the relative times in the session list now follow the interface language (blame was previously always English) and gain a "years" bucket; the new string is translated across all bundled locales.
- Faster editor rendering while searching in large files, and lower per-frame work in the git-status panel.

## [0.29.5] - 2026-07-28

### Security
- Updated the `russh` SSH library (used by the SFTP remote-file backend) to 0.62.4, addressing three medium-severity advisories affecting russh ≤ 0.62.3: GHSA-5xvq-cp9x-6p6r, GHSA-cqjc-rmpq-xprq and GHSA-g9hv-x236-4qp3.

## [0.29.4] - 2026-07-16

### Fixed
- Terminal panel: a completed text selection no longer gets "stuck" after a mouse-tracking application (e.g. an agent) turns mouse reporting on. Previously any subsequent click extended the stale selection to the click point with no way to clear it. Selection now only keeps capturing the mouse while a drag is actually in progress, and clicking into a mouse-tracking application clears the leftover local highlight.

### Changed
- Copy / cut / paste are now a single set of **global** keybindings (`Ctrl+C` / `Ctrl+X` / `Ctrl+V`) routed to the focused panel, instead of being configured separately per panel. Each panel handles them by capability — the editor copies/cuts/pastes selected text, the file manager the selected paths, the database the current cell, the git panels the file path / commit hash. In the **terminal**, `Ctrl+C` copies the selection when there is one and otherwise sends `SIGINT` to the shell, and `Ctrl+V` pastes (previously `Ctrl+Shift+C` / `Ctrl+Shift+V`). The per-panel `copy` / `cut` / `paste` / `clipboard_copy` bindings were removed from the settings; rebind them once under **Global**.

### Added
- The file manager status bar now shows a labelled **Size:** field (to the right of **Owner:**) for the entry under the cursor — a plain byte size for files, and `<size> (N items)` for directories, where `N` is the immediate (non-recursive) child count. This matches the properties modal (`Space` / `F12`), whose **Size** line likewise appends the item count in parentheses (e.g. `1.2 MB (42 items)`); the count appears immediately while the recursive size is still being calculated.

## [0.29.3] - 2026-07-15

### Fixed
- The git status/log panels no longer reset the selected repository when working in a directory that contains many git projects. Navigating (which re-derives the repo list) dropped the asynchronously-discovered nested repositories and submodules, resetting the selection to the first repository; the repo list is now merged instead of replaced, so the selection is preserved.
- The diagram viewer now shows a horizontal scrollbar on the bottom border for diagrams wider than the panel, so you can tell how far along the X axis the view is (and that there's more to the right). Previously only a vertical scrollbar was drawn.
- Diagram layout is more balanced: a rank's nodes are now centred on their connected neighbours instead of drifting to one side, so a hub with many connections (e.g. an entity referenced by many others in an ER diagram) straddles its neighbours symmetrically. This removes the wide empty channels and long connecting lines that stranded the first boxes far to the left, and makes wide diagrams noticeably narrower.

## [0.29.2] - 2026-07-10

### Added
- **Open databases without a bookmark.** Pressing `Enter` or `F3` on a `.db` / `.sqlite` / `.sqlite3` / `.db3` file in the file manager now opens it in the database viewer (instead of the hex viewer).
- **`Windows ▸ Open…`** — a universal opener prompt (replacing the old `Web` entry, now the first item in the menu) that routes what you type by type: a file (by extension), a directory (file manager), a database URL (`sqlite://` / `postgres://` / `mysql://`), or an `http(s)://` address. `Ctrl+G` in any viewer shares the same behaviour.

### Fixed
- The database viewer's table and database dropdowns now draw a border, matching the git panel's branch/repository selectors (previously they rendered as an unframed list).
- The database viewer's data grid now shows scrollbars drawn on the panel frame: a vertical bar on the right border (position within the whole table, across pages) and a horizontal bar on the bottom border when the columns are wider than the panel. Previously there was no indication of how many pages remained or that columns extended off-screen.
- **File and git panels now track external changes live.** A watcher bug meant a git repository's per-directory watches were never actually installed, so the file manager and git panels only refreshed on focus or navigation — changes made from a terminal (or an agent) appeared to be ignored. Fixed, plus: directories created after a panel opened are now watched too; the file manager recomputes git status on watcher events instead of reusing a stale cache; the git log and git diff panels refresh from watcher events (and on focus), not only on manual reload; a directory reload coalesced away during a burst of changes is retried so the final state always lands; and watcher latency is lower (file debounce 1000→300 ms, git debounce is now a fixed 250 ms window instead of resetting on every change).

## [0.29.1] - 2026-07-08

### Added
- **Kotlin support.** `.kt` / `.kts` files now get syntax highlighting, an outline of their classes, interfaces, objects, enums and functions, and rich class diagrams (`View as diagram`) with properties, function signatures, `val`/`var` constructor properties, superclass/interface relationships, and top-level declarations collected in the file box.

### Fixed
- Project sessions are no longer deleted wholesale during cleanup. A stale parent directory that contains a fresh, in-use nested session now keeps that session — only the parent's own expired files are removed — so active sessions and their settings are no longer silently lost.

## [0.29.0] - 2026-07-03

### Added
- **Class diagrams from source code.** The editor's `View as diagram` menu entry builds a Mermaid class diagram of what the open file declares and opens it in the diagram viewer. Each box is titled with the declaration (`pub struct Cli`, `enum Mode`, `public interface Draw`, …), members carry UML visibility markers (`+`/`-`/`#`/`~`), and inheritance, trait/interface realization and field composition are drawn as edges. Rust, Python, TypeScript/TSX/JSX, Go, Java, C, C++, Ruby and PHP have rich extractors (types, signatures, relationships); other tree-sitter languages fall back to type boxes with method names plus a box of top-level functions named after the file.
- **Save a generated diagram** to a permanent `.mmd` file with `Ctrl+S` or the `Save diagram as…` entry in the diagram viewer menu.
- **Type-to-filter** in the git panel's repository and branch dropdowns — start typing to narrow the list.
- **Word delete in the editor:** `Ctrl+Backspace` (or `Alt+Backspace`) deletes the previous word, `Ctrl+Delete` the next.
- **Word/line selection by mouse:** double-click selects the word under the cursor and triple-click selects the whole line, in both the editor and the terminal.

### Changed
- Git status and git diff panels now refresh automatically when they gain focus, so changes made outside the panel show up without a manual `Ctrl+R`.
- Clipboard copy now detects an available display server (X11/Wayland) instead of guessing from SSH, so the OSC 52 fallback is used correctly in headless, Docker and serial-console sessions.
- The help panel is now fully localized across all 15 languages; previously many descriptions rendered in English even in translated locales.

### Fixed
- Pressing Enter in the git repository/branch filter with no matching entry no longer switches to the first repository/branch.
- Panel-specific actions (such as `View as diagram`) now appear in the panel `[≡]` dropdown menu.

## [0.28.0] - 2026-06-30

### Added
- **HTML preview panel.** `.html` / `.htm` files open as a rendered, read-only view (`F3`) with the full viewer UX — movable cursor, text selection, clipboard copy, incremental search (`Ctrl+F`), reload from disk (`Ctrl+R`), and `Ctrl+E` to toggle to the editable source. A supported subset of tags is styled (headings, lists, tables, `<pre>`/`<code>`, `<kbd>`/`<b>`/`<i>`/`<sub>`, links, image pictograms); unknown tags stay transparent and author CSS/scripts are ignored.
- **HTML embedded in Markdown now renders.** Raw HTML in `.md` files — centered `<img>` badges, `<details>`/`<summary>`, HTML `<table>`s, and inline tags like `<kbd>`/`<sub>` — renders through the same engine instead of appearing as literal angle-bracket text.
- **The Markdown and HTML viewers are now a text-mode browser.** `Ctrl+G` — or the new `Windows ▸ Web` menu entry — opens a path or an `http(s)://` URL; pages are fetched and rendered, links are followed in place with back/forward history (`[` / `]` or `Backspace`), relative and `#section` anchor links resolve, and image links open in the image preview. A fetched view shows the URL as its title with a 🌐 icon. Fetching is security-bounded: http/https only, verified TLS, 15-second timeout, at most 5 redirects with no `https→http` downgrade, an 8 MiB body cap, and embedded resources (e.g. `<img>`) are never loaded. The `[viewer] open_links` and `[viewer] open_images` settings choose panel-vs-external (default `panel`); `O` always opens the link in the external browser.
- **Bookmarks open in the viewer.** HTML / Markdown / Mermaid / image files and `http(s)` web links open in the built-in viewer by type (honouring `[viewer] open_links`), instead of always launching an external program. Directories, remote paths, SSH, and databases are unchanged.
- **Transparent background via the `"Reset"` theme colour.** Set any theme colour to `"Reset"` to use the terminal's native colour (e.g. `bg = "Reset"` shows the terminal background through). Named theme colours are now matched case-insensitively. (#37, thanks @shepelpavel)
- **Viewer shortcuts in the help panel** (`Alt+H` / `F1`) — a new "Viewers" section documenting the Markdown/HTML/diagram hotkeys.

### Fixed
- Markdown / diagram viewers: take focus on open, open a fresh viewer per file, draw the scrollbar on the panel border, reload from disk with `Ctrl+R`, hide the cursor when unfocused, and keep a heading that follows an HTML block on its own line.
- Git log panel: the selection cursor is now full-width (no uncoloured edges, no blank bottom row), and a stray "Refreshed" status note was removed.

### Documentation
- Added a Russian README (`README.ru.md`) and reworked the README with a hero screenshot and a feature-comparison table; synchronised the installation guides, new viewer docs, and translations across en/ru/zh.

## [0.27.0] - 2026-06-24

### Added
- **Mermaid diagram viewer.** `.mmd` / `.mermaid` files open as a read-only diagram drawn in text pseudographics — flowchart, sequence, state, class, ER, gantt, pie, journey, mindmap, timeline, gitGraph, and quadrant — with two-dimensional scrolling, copy to clipboard (`y` / `Ctrl+C` or the `[≡]` menu), and `Ctrl+E` to switch to the editable source. Fenced ```` ```mermaid ```` blocks render as diagrams inside the Markdown preview too. (#34)
- **Markdown preview panel.** `.md` / `.markdown` files open as a rendered read-only view — headings, lists, tables, block quotes, syntax-highlighted code blocks, clickable links, and image pictograms — with a movable cursor, text selection, clipboard copy, and `Ctrl+E` to toggle to the editable source. (#32)
- **Hex / binary viewer and editor.** Binary files open in an adaptive hex/ASCII view with a dual-zone byte cursor, drag / Shift selection and clipboard copy, ASCII and hex-byte search, and a hex↔text toggle (`Ctrl+L`); `F4` opens the same file for overwrite-in-place editing, writing a `.bak` backup on save and confirming on close with unsaved changes. (#31, #33)
- **Syntax-highlight language picker in the editor.** Pick the highlight language from the editor status bar to re-highlight a mis-detected file, without renaming it.
- **Clickable per-panel status-bar segments.** Panels contribute their own status-bar chips and `[≡]` action-menu entries; the editor and the new viewers use them for the view/edit toggle, copy, and type indicators. (#36)

### Changed
- The editor status bar was rebuilt from clickable segments, giving it parity with the hex viewer and mode-aware view/edit swaps.

### Fixed
- Selection dropdowns and menus now scroll with the mouse wheel and show a scrollbar where the list overflows — the Git branch / repository pickers, the editor's syntax-highlight picker, and the menu-bar and `[≡]` dropdowns. Previously the wheel scrolled the panel underneath and long lists had no scrollbar.

## [0.26.0] - 2026-06-22

### Added
- **Box-drawing commit graph in the Git Log panel.** Commit history is now drawn with proper pseudographics (`● │ ├ ╮ ╯`) laid out from each commit's parents, with every lane coloured so a branch can be followed by colour. Set `[git_log] unicode_graph = false` to fall back to git's native ASCII graph.
- **Database connection recovery dialog.** When a database connection or query fails fatally, the viewer now offers **Reconnect** or **Close** instead of leaving only a status-bar error; `Esc` dismisses it and keeps the last results visible.
- **Remote session recovery dialog.** When an SFTP/FTP/SMB operation fails because the session dropped (idle timeout, network loss), the file manager offers **Reconnect**, **Open home (local)**, or **Close** instead of a dead-end error.
- **Custom-language keyword highlighting from config.** Define a lightweight per-line highlighter for file types without a tree-sitter grammar directly in `config.toml` (`[[highlight.custom_languages]]`) — keywords, types, and line comments, with no rebuild required.
- **`Ctrl+R` re-runs the search in the inline find bar**, re-matching the current query against the latest content (file-manager directory, terminal scrollback, or editor buffer) without retyping it.
- **Find bar seeds from the selection.** Opening the editor find/replace bar with a single-line selection pre-fills the search field with the selected text.

### Fixed
- A dropped SFTP session no longer triggers an endless stream of "connection error" pop-ups; the file manager stops retrying a dead session.
- Switching the interface language now updates the top-level menu bar too, which previously stayed in the original language until restart.
- `Ctrl+C` now copies the buffer selection while the find bar is open — clicking or dragging in the buffer moves focus there first.

## [0.25.1] - 2026-06-20

### Changed
- **Terminal search is now an inline find bar.** `Ctrl+F` in the terminal opens a find bar docked at the top of the panel — matching the editor and file manager — with `[Aa]` case and `[.*]` regex toggles, `◄ Prev` / `Next ►` navigation, and an inline match counter. Terminal search is now regex-capable (previously literal only), and `Tab` moves focus between the bar and the terminal grid.
- Reduced per-frame allocations on the terminal, file-manager, and text-rendering paths, lowering CPU use on redraw.

### Fixed
- The editor's inline git-blame annotation now stays on the cursor's line when lines have been deleted relative to HEAD; previously the deletion markers pushed it above the cursor.

## [0.25.0] - 2026-06-17

### Added
- **Inline search and replace bars.** Editor find/replace and file-manager name/content search now dock inside their panels instead of opening floating modals, with live results, mouseable controls, `Esc` close behavior, and `Tab`/`Shift+Tab` focus movement between the form and results.
- **Regex & case toggles in search and replace.** The editor's search (`Ctrl+F`) and replace (`Ctrl+H`), file-manager name search, and file-manager content search now have `[.*] Regex` and `[Aa] Case` toggles. With regex on, replacement supports `$1` / `${name}` capture groups.
- **Project-wide find & replace** in the file manager's content search. Compose a replacement in the new `Repl:` field, preview the change as `-old/+new`, choose affected files with per-file checkboxes or **Select all**, and apply the replacement after confirmation.

### Changed
- **Search results are easier to scan and navigate.** File-manager content results are grouped by file with collapsible headers, match counts, a capped `+ N more` overflow row, folder/file navigation, and click targets for collapse and selection.
- **BREAKING (search behavior):** file-manager content search is now **literal by default** — the query is matched verbatim. Enable `[.*] Regex` for pattern search. Previously the query was always a regular expression.
- Installing from source now uses `cargo install --git` in the documented installer path, avoiding the obsolete crates.io package.

### Fixed
- Toggling panels from stacked to side-by-side no longer opens the separated panel at the minimum width; repeated split/merge toggles now preserve stable widths.
- Editor replace-current failures are now shown in the status bar instead of being silently discarded.
- File-manager name matching now applies the case toggle consistently in both name search and content search masks.

## [0.24.1] - 2026-06-12

### Changed
- Cancelling a background operation in the Operations panel now asks for confirmation first — via `Esc`, `Delete`/`Backspace`, or the card's popup menu — so a reflexive `Esc` no longer aborts a running transfer.

### Fixed
- Entering a **directory symlink on a remote SFTP filesystem** now navigates into it instead of showing an endless "synchronization". The link was misread as a file, which kicked off a recursive download of its target tree. Symlinks are now resolved on entry (directory → navigate into it, file → open it), the SFTP transfer walk is guarded against symlink cycles, and symlinks render with a distinct marker instead of being drawn bold like executables.
- **Held-key auto-repeat on Kitty-protocol terminals.** termide enables the Kitty keyboard protocol's `REPORT_EVENT_TYPES`, so a held key streams `Repeat` events; these were discarded, so held keys did nothing. `Repeat` is now treated like `Press`, restoring auto-repeat. (Thanks @olegpro171, #26.)

## [0.24.0] - 2026-06-07

### Added
- **Database viewer (read-only).** Browse **SQLite**, **PostgreSQL** and **MySQL/MariaDB** tables from a bookmark whose path is a database URL (`sqlite:///…`, `postgres://…`, `mysql://…`). The panel connects in the background and shows rows in a 2D grid with a cell cursor, sliding-window pagination, single-column server-side sort (ascending → descending → unsorted), type-aware per-column filtering (combined with `AND`), a full-row detail dialog (copy as TSV / JSON / INSERT), and cell/row copy. When the URL omits a database (PostgreSQL/MySQL) a selector lets you pick one (the first is auto-selected); the panel is restored across sessions. Queries run on a background runtime so the UI never blocks; everything is strictly read-only (`SELECT`/catalog queries only). Action keys are configurable under `[database.keybindings]` and shown in Help; the mouse can open the selectors, sort by clicking a column header, and move the cursor by clicking a cell. See [Database Viewer](doc/en/database.md).
- **Android / Termux support.** Releases now include a statically-linked `aarch64-unknown-linux-musl` binary that runs in Termux; see the installation docs.

### Fixed
- The Operations panel no longer offers **Pause** for script/command operations (it was never actually implementable); **Cancel** still stops them by killing the process. Pause/Resume remain for file transfers.

## [0.23.11] - 2026-06-05

### Added
- **Multiple Git Status panels.** Opening Git Status (`Alt+G` / Tools menu) now always creates a new panel instead of focusing the existing one, so several repositories can be watched side by side — each panel tracks its own repo via the dropdown.

### Security
- The SSH askpass helper now hands the passphrase to ssh via a raw stdout write rather than a `print!` macro. Behaviour is unchanged (ssh reads it over a pipe it owns — never a terminal or log); this just keeps static analysis from mistaking the askpass contract for cleartext logging.

## [0.23.10] - 2026-06-05

### Added
- **Git Status/Log now find nested repositories.** Opening termide in a directory that isn't a repo itself but contains git projects (or sits inside a whole-home/whole-disk repo) now lists those nested projects, discovered asynchronously up to two levels deep — alongside the usual submodule discovery.

### Changed
- The repository dropdown is sorted by name (case-insensitive) instead of full path, so the list reads alphabetically.

### Fixed
- The Git Status/Log panels no longer keep showing a repository's branch, files, or commits after it disappears (e.g. its `.git` was deleted) — the panel state is cleared, and it reloads when the selected repository changes.
- Navigating no longer briefly flashes "no repositories" while the repo list is re-scanned.

## [0.23.9] - 2026-06-03

### Fixed
- **SSH/credential prompts no longer corrupt the interface.** Opening a repo auto-fetches, and push/pull/fetch ran with the terminal attached, so when ssh needed an SSH key passphrase it drew the prompt straight over the TUI. Network git operations now run non-interactively (detached stdin, `GIT_TERMINAL_PROMPT=0`, ssh `BatchMode`), so a key already in ssh-agent just works and a missing one fails cleanly. A failed auto-fetch reports on the status line instead of popping a modal.

### Added
- **Enter an SSH key passphrase in a modal for git push/pull/fetch.** When an operation needs a passphrase that isn't in ssh-agent, termide now asks for it in a masked modal and retries (via a private, short-lived askpass handoff) instead of failing. The passphrase is cached in memory for the session so repeated operations don't re-prompt; it is never written to the config or persisted.

## [0.23.8] - 2026-06-03

### Fixed
- **Crash when opening a dropdown on a short or narrow terminal.** Theme/menu/language/git-selector popups sized themselves from their item count without clamping to the terminal, so a list taller or wider than the screen rendered past the buffer edge and panicked (e.g. opening Options → Themes on a 24-row terminal, or a git branch/stash selector on a small window). Popups are now clamped to the visible area and scroll instead.

## [0.23.7] - 2026-06-02

### Added
- **Open files from the command line / use termide as `$EDITOR`.** `termide path/to/file ...` now opens the given files (creating them if absent), so termide works as the editor for `git commit`, `crontab -e`, `visudo`, and similar tools that previously failed with "unexpected argument". When launched with file arguments termide starts in a lightweight editor mode: it shows only those files, does not restore or save the project session (so editing a commit message can't clobber it), and closing the last panel quits — returning control to the launching tool like nano or vim.

## [0.23.6] - 2026-06-02

### Fixed
- **"Import class" no longer deletes code or loses unsaved edits.** A command-based quick-fix's edit is computed by the language server against the document it tracks — the editor buffer — but it was being applied to the file on disk and the editor reloaded from there. With unsaved changes in the buffer (e.g. a just-typed `Order::where()`), disk and buffer diverged: the reload discarded the unsaved text and the edit landed on the wrong lines. Server-driven edits to an open file now go through its buffer, preserving unsaved work and landing where the server intended; the server is also synced before and after so repeated runs don't duplicate the import.

## [0.23.5] - 2026-06-02

### Fixed
- **"Import class" no longer mangles the file or duplicates the import.** The command-based quick-fix added in 0.23.4 could garble text around the insertion point — servers such as phpactor send the import as two edits at the same position, which the edit-application code mis-ordered — and running it a second time added a duplicate `use` line because the server was never told the file had changed. Edits are now applied by absolute document offset (every other line is preserved verbatim), and the language server is resynced after each applied edit.

## [0.23.4] - 2026-06-02

### Fixed
- **Command-based quick-fixes now apply.** Actions a language server performs through a command rather than an inline edit — such as phpactor's "Import class" — showed up in the `Alt+Enter` popup but did nothing when chosen. They now run via `workspace/executeCommand`, and the edit the server pushes back is applied (adding the `use` statement and reloading any affected editors). This completes the code-action support started in 0.23.2–0.23.3.
- The code-action shortcut (`Alt+Enter`) is now listed in the help panel alongside the other LSP shortcuts, and the documented manual-completion shortcut was corrected to `Ctrl+J` / `Ctrl+Space`.

## [0.23.3] - 2026-06-01

### Fixed
- **Code actions from servers that fill in the edit lazily now work.** Quick-fixes that a language server returns without an inline edit (resolving it only when chosen) previously never appeared in the `Alt+Enter` popup; they are now listed and resolved on accept, so more servers' actions (e.g. phpactor "Import class") apply.

## [0.23.2] - 2026-06-01

### Added
- **LSP code actions** — press `Alt+Enter` on a line to request quick-fixes (e.g. "Import class" for PHP) and pick one from a popup; the chosen edit is applied across files with open editors reloaded. (`Ctrl+.` stays bound to toggle-comment, so the default is `Alt+Enter`.)

### Changed
- Auto-completion now triggers on the characters the language server actually advertises (so PHP's `->` opens the popup), falling back to the built-in set only when the server reports none.

### Fixed
- **Completion no longer duplicates the typed prefix.** Accepting a suggestion now applies the server's edit verbatim instead of a word-boundary heuristic, so `$va`→`$var` (not `$$var`) and `Ord`→`Order` (not `OrdOrder`). Imports that accompany a completion (`use` statements) are applied too.

## [0.23.1] - 2026-05-31

### Added
- The version string (`termide --version` and the help panel header) now includes the git commit it was built from, e.g. `0.23.1 (50b81b1)`, so builds that share a version number can be told apart.

### Fixed
- **PHP syntax highlighting** — `.php` files are now highlighted instead of shown as plain text, including mixed HTML/PHP templates (the HTML, the `<?php … ?>` code, and the tags are all coloured). The PHP grammar had been silently disabled in the shipped binary: different crates pulled incompatible tree-sitter-php versions, whose clashing `tree_sitter_php` symbols collided at link time onto an ABI the runtime rejected. All crates are now pinned to the same grammar version.
- **JSX syntax highlighting** — `.jsx` files are now highlighted; the language was listed as supported but never actually loaded.
- **Multi-line constructs** — block comments and strings that span several lines now stay coloured to their end across every language, instead of losing highlighting after the first line.

### Changed
- The editor now highlights the whole buffer in one context-aware pass (files up to 1 MB) rather than line by line, which is what makes template languages and multi-line tokens colour correctly. Larger files fall back to the previous per-line highlighting.
- A syntax grammar that fails to load is now logged instead of being dropped silently, so missing highlighting is diagnosable.

### Security
- Bumped `russh` to 0.61.1 (CVE-2026-46702): the SFTP client now bounds post-decompression SSH packet size, closing a remote resource-exhaustion vector a malicious server could trigger when compression is negotiated.
- Refreshed the dependency lock off the yanked `aes` 0.9.0 onto 0.9.1 (no API change).

## [0.23.0] - 2026-05-23

### Added
- **Remote filesystems** — pure-Rust SFTP / FTP / FTPS via russh + russh-sftp + rustls. Browse, open, copy, rename and move remote files in the same FileManager as local paths. Bookmarks accept `sftp://user@host:port/path`, `ftp://`, `ftps://` URLs; `Auto` auth chains SSH agent → `~/.ssh/config` (`IdentityFile`, `User`, `Port`, `Hostname` aliases) → default keys → password. Non-ASCII paths round-trip through URL encoding intact. See [`doc/en/vfs.md`](doc/en/vfs.md).
- **Static musl Linux binary** — `termide-0.23.0-x86_64-unknown-linux-musl.tar.gz` published with every release. Runs on Alpine, distroless containers and any glibc-free Linux. The Nix flake also exposes the same recipe as `#termide-static`.
- **Operations panel** —
  - Per-card popup menu (Pause / Resume / Cancel) on the bracketed type icon `[↑]`/`[↓]`/`[⧉]` (mouse) plus `Space` / `Esc` / `Delete` keyboard equivalents.
  - Cancel-cleanup modal for interrupted remote uploads — "Delete partial upload 'filename'?" defaults to delete and is batch-safe (only the in-flight file).
  - `⏸` indicator next to the icon while an operation is paused.
  - Help panel now lists Esc alongside Delete/Backspace.
  - See [`doc/en/operations.md`](doc/en/operations.md).
- **`--diagnostics` CLI** — pre-flight check (config parse, XDG dirs, git availability) that runs before terminal init and exits 0/1 for scripts.
- **Journal panel: level pills** — clickable `[TRACE] [DEBUG] [INFO] [WARN] [ERROR]` in the header row, also togglable via `Alt+1..5`.
- **Unsaved buffer recovery** — orphaned buffers from a crashed session were already restored as editor panels; now each one is announced in the Journal so users see why the extra tabs appeared.
- **FileManager — cursor-level actions** — `Ctrl+N`, `D`/`F7` and `Ctrl+V` now land at the cursor's tree level (the same subdir the cursor is inside), not always at the panel root. Documented in `doc/{en,ru,zh}/file-manager.md`.
- **Editor** — `F8` deletes the current line (or every line touched by the active selection) outside vim mode; read-only buffers ignore it.
- **Config** — layered global + per-project override loading; `<project>/.termide/config.toml` overlays `~/.config/termide/config.toml`. Both files save only diffs against their baseline.
- **Architecture docs** — `doc/en/architecture.md` gained an "Async Pipelines" table and a dedicated VFS section.

### Changed
- **Massive startup / interaction perf work.** Opening a session whose FileManagers root at a tracked home directory used to freeze the UI for seconds. Each of the following moved off the main thread, all polling through the existing `tick()` pattern:
  - Initial directory read.
  - Subtree expand (local: spawn worker, placeholder `…` row; matches the existing remote pattern).
  - Git status / git log panel refresh (5–6 `git` calls per refresh).
  - Git submodule discovery (`RepoManager` — only the top-level repo is found sync; submodules fold in via `poll`).
  - File-search git status walk.
  - Session restore — every panel in a group is built on its own worker thread, then joined in saved order.
  - Watcher repository registration — `WalkBuilder` traversal moved to a worker; `inotify_add_watch` calls are chunked across ticks (`INSTALL_CHUNK = 256`) so a 5000-directory repo doesn't spike a single tick.
- **SFTP transfers are pause-correct.** The actor now serves only atomic open / read-chunk / write-chunk / close commands; the chunk loop lives on a sync worker and polls pause/cancel between dispatches. A paused upload actually stops the byte stream, and other panels' `list_dir` requests still go through unblocked.
- **Same-host SFTP / FTP renames stay on the server** — `mv` within one connection no longer downloads and re-uploads.
- **Wide-view directory size** — default per-walk budget lowered from 1000 ms → 100 ms; `Space` on a directory also publishes its exact size into the shared cache so the column picks it up on the next redraw.
- **Config / session load failures route to the Journal** instead of stderr-before-raw-mode where the message scrolled away.
- **Editor** — cursor and current-line highlight hidden when the panel is unfocused; the visual state now matches the FileManager.
- **Modal block** — an empty title no longer punches a 1-cell gap through the top border.
- **Async tree-expand for remote FileManager panels** with `…` placeholder rows; duplicate-on-repeat-expand fixed in the same pass.
- **Inline blame annotation** in wrapped editor lines anchors to the last wrap-row instead of the cursor's row.

### Fixed
- Several SFTP cancel-edge cases: hanging actor on cancel, file handles left open, stale receivers wedging the russh-sftp request-id space — pause / cancel / reconnect are clean now (the cached `ConnectOptions` enables seamless auto-reconnect after a cancelled transfer).
- Remote panel rename routed through local `fs::*` (created a local dir + leftover file); now goes through the VFS path.
- Newly-created file/dir cursor placement: matches by full path, so an entry nested inside an expanded subdir is found correctly.
- Repeated expand on a remote directory used to duplicate children.
- Paste from clipboard always landed at the panel root regardless of cursor position.
- Editor → Commands: editing a project command's hotkey now invalidates the in-memory hotkey table so the rebind takes effect immediately.
- Panel terminal: live output no longer drags the user's scrollback position toward the tail.

### Removed
- **`--features vendored-openssl` build flag** — the workspace is pure-Rust (rustls + russh + russh-sftp), no OpenSSL footprint. The flag was a no-op already; removed from `release.yml`.

### CI / DX
- New `.github/workflows/ci.yml` runs fmt / check / clippy / test on every PR and push to main (release.yml stays release-only).
- `deny.toml` + `cargo-deny check` step covers advisories, licenses, bans and sources.
- Pre-commit hook documented in `CONTRIBUTING.md`.

[0.30.0]: https://github.com/termide/termide/releases/tag/0.30.0
[0.29.7]: https://github.com/termide/termide/releases/tag/0.29.7
[0.29.6]: https://github.com/termide/termide/releases/tag/0.29.6
[0.29.5]: https://github.com/termide/termide/releases/tag/0.29.5
[0.29.4]: https://github.com/termide/termide/releases/tag/0.29.4
[0.29.3]: https://github.com/termide/termide/releases/tag/0.29.3
[0.29.2]: https://github.com/termide/termide/releases/tag/0.29.2
[0.29.1]: https://github.com/termide/termide/releases/tag/0.29.1
[0.29.0]: https://github.com/termide/termide/releases/tag/0.29.0
[0.28.0]: https://github.com/termide/termide/releases/tag/0.28.0
[0.27.0]: https://github.com/termide/termide/releases/tag/0.27.0
[0.26.0]: https://github.com/termide/termide/releases/tag/0.26.0
[0.25.1]: https://github.com/termide/termide/releases/tag/0.25.1
[0.25.0]: https://github.com/termide/termide/releases/tag/0.25.0
[0.24.1]: https://github.com/termide/termide/releases/tag/0.24.1
[0.24.0]: https://github.com/termide/termide/releases/tag/0.24.0
[0.23.11]: https://github.com/termide/termide/releases/tag/0.23.11
[0.23.10]: https://github.com/termide/termide/releases/tag/0.23.10
[0.23.9]: https://github.com/termide/termide/releases/tag/0.23.9
[0.23.8]: https://github.com/termide/termide/releases/tag/0.23.8
[0.23.7]: https://github.com/termide/termide/releases/tag/0.23.7
[0.23.6]: https://github.com/termide/termide/releases/tag/0.23.6
[0.23.5]: https://github.com/termide/termide/releases/tag/0.23.5
[0.23.4]: https://github.com/termide/termide/releases/tag/0.23.4
[0.23.3]: https://github.com/termide/termide/releases/tag/0.23.3
[0.23.2]: https://github.com/termide/termide/releases/tag/0.23.2
[0.23.1]: https://github.com/termide/termide/releases/tag/0.23.1
[0.23.0]: https://github.com/termide/termide/releases/tag/0.23.0

## [0.22.1] - 2026-05-10

### Added
- **Config**: Layered global + per-project override loading. `<project>/.termide/config.toml` overlays the user's global `~/.config/termide/config.toml`, which in turn overlays built-in defaults. Both files now save **only** fields that differ from their baseline (defaults for global, defaults+global for the project file), so config files stay small and a future release-changed default no longer gets silently masked by the user's saved-as-default value.
- **Settings**: New footer button "Create / Remove project override" — single visual control to start writing a per-project diff or delete it (with confirmation). State derived from the existence of the project file; no separate flag.
- **Editor**: `F8` deletes the current line (or every line touched by the active selection) outside vim mode. Read-only buffers ignore the binding; clipboard is intentionally untouched.

### Changed
- **VFS**: Provider dispatch deduplicated via a closure-based `dispatch_remote` helper (no behavioural change; ~70 LOC removed from `crates/vfs/src/lib.rs`).
- **Cleanup**: Three unused public helpers removed (`is_supported`, `is_language_supported`, `count_files_under`); `panel-terminal` test code re-formatted to silence two `clippy --all-targets` lints.

### Fixed
- **Editor**: Inline blame annotation is now anchored to the last wrap-row of the cursor's logical line in word-wrap mode. Earlier it tried to follow the cursor's exact wrap-row, which on long lines is the row most full of code and pushed the annotation off the right edge — effectively invisible.
- **Panel terminal**: While a background program writes new output, the user's scrollback position no longer drifts toward the live tail. `scroll_up` now bumps `scroll_offset` (capped at scrollback length) when a line goes into the scrollback, so the visible window stays on the same content. Tail-following users (offset == 0) keep seeing the latest output as before.
- **Editor → Commands**: Editing a project command's hotkey through the modal now invalidates the in-memory hotkey table, so the rebind takes effect immediately and survives a restart.

### Security
- **openssl** bumped to `0.10.79` (transitive via `native-tls → suppaftp → termide-vfs`), closing GHSA-xv59-967r-8726 / CVE-2026-44662 (heap overflow in AES key-wrap-with-padding) and GHSA-xp3w-r5p5-63rr / CVE-2026-42327 (UB in `X509Ref::ocsp_responders` on non-UTF-8 OCSP URLs). Termide does not exercise either code path directly.

[0.22.1]: https://github.com/termide/termide/releases/tag/0.22.1

## [0.22.0] - 2026-04-30

### Added
- **Layout**: Unified accordion + split layout model with three-mode header drag and live vertical-divider resize (#18)
- **Layout**: Split-mode borders and `Alt+Shift+=` / `Alt+Shift+-` step resize for the focused panel

### Changed
- **Hotkeys**: Single end-to-end canonicalization at the matcher boundary — Cyrillic→Latin, shifted-glyph undo, Caps-Lock strip on letters, and VTE-only legacy quirks (`Ctrl+7→Ctrl+/`, `Ctrl+4→Ctrl+\`); inline conflict warnings in the keybinding picker; startup warnings for chords that require Kitty proto
- **Hotkeys defaults**: Tighter punctuation defaults — `panel_grow_vertical`/`panel_shrink_vertical` → `Alt+Shift+=`/`Alt+Shift+-`; `open_sessions` → `Alt+\`; `*.switch_directory` → `Ctrl+\`; `editor.toggle_comment` → `["Ctrl+/", "Ctrl+."]`; `editor.replace_all` → `["Ctrl+Alt+R", "Alt+R"]`; `editor.trigger_completion` → `["Ctrl+J", "Ctrl+Space"]`
- **Layout**: Accordion and split modes share one layout model; resize, drag, and keyboard-resize behaviour now identical in both
- **VFS**: `VfsManager` provider dispatch deduplicated via a closure-based `dispatch_remote` helper; semantics preserved (read-guard scope, cache invalidation)
- **Cleanup**: Dead helpers pruned across `i18n`/`highlight`/`panel-git-status`; two `clippy --all-targets` lints (test-only) silenced; visibility tightened on tree helpers in `panel-git-status`

### Fixed
- **Commands**: Editing a command via the modal now invalidates the cached hotkey table, so the rebind takes effect immediately and survives a restart
- **Commands**: Project-local `commands.toml` is honoured after a session switch — `commands_registry` and `hotkey_table` are reset on `project_root` change in `switch_to_session` / `create_new_session` / `move_session_to`
- **Commands**: Refined command-config editing flow and local-definition handling
- **Mouse**: Wheel events route to the panel under the cursor instead of the active panel
- **Operations panel**: Status icons normalised to match the rest of the UI
- **File ops**: Symlink destination handling unified across copy paths
- **Panel terminal**: Input passthrough compatibility with more shells / TUIs

### Documentation
- Hotkeys reference (`doc/{en,ru,zh}/keybindings.md`) refreshed; new panel-resize step documented; drag-overlay copy updated
- Shared project skills generalised so non-Anthropic agents can run them

[0.22.0]: https://github.com/termide/termide/releases/tag/0.22.0

## [0.21.0] - 2026-04-27

### Added
- **Menu**: Battery percentage and AC-charging indicator next to the clock
- **Modal**: Mouse-wheel scrolling in list modals
- **Editor**: Shift+click to extend text selection (with Alt+click fallback)
- **Editor**: Click the Tab indicator in the status bar to override `tab_size` per editor
- **File Manager**: Wide-view directory size computation with a per-frame time budget
- **File Manager**: Directory symlinks included in wide-view size walks
- **File Manager**: Directory-size cache shared across all FM panels and preserved across navigation
- **File Manager**: Symlink target shown in the properties modal; nested-entry status bar arrow fixed

### Changed
- **Performance (input)**: Drain Release/Repeat key events without generating idle ticks; fewer hotkey-table rebuilds and lower idle poll latency
- **Performance (system-monitor)**: Cache mount/process/network lookups; battery readings cached instead of rereading `/sys` every frame; removed duplicated `disk_space` module
- **Performance (file-manager)**: Async directory reload for watcher-triggered updates
- **Performance (editor)**: Wrap points precomputed once per physical line; per-render diagnostics-by-line map built once
- **Performance (highlight)**: Syntax fallback returns `Cow<str>` segments to skip `String` allocations
- **Performance (core)**: `Panel::prepare_render` borrows `Arc<Config>` instead of cloning
- **Performance (app)**: LSP diagnostics fan-out folded into a single panel loop
- **Performance (misc)**: Cache foreground-command lookup, menu layout and hunk regex; consolidate per-frame panel iterations
- **Observability**: Swallowed filesystem and Git errors are now logged instead of silently discarded
- **i18n**: Trivial string accessors generated via macro; `normalize_lang` made internal
- **Workspace**: `scripts` renamed to `commands` across the codebase; ~1.7K LOC of dead code pruned, several public APIs tightened to `pub(crate)`

### Fixed
- **Hotkeys**: Letter bindings honour Caps Lock state via the Kitty keyboard protocol
- **Terminal**: Encode Ctrl/Shift/Alt modifiers for arrow, Home and End keys (#17)
- **Terminal**: Keep the PTY screen alive on very small terminal sizes
- **Modal**: Coalesced mouse-wheel events routed into the active modal
- **Modal**: Tab-size modal no longer shows a stray prompt row
- **Settings**: Removed the non-functional `[X]` close button from the modal title
- **Editor**: Smart-indent triggers gated behind a recognized syntax
- **File Manager**: Disconnected async-reload channels handled gracefully (no more panic)
- **System Monitor**: Add Windows fallback for `get_disk_space_info_cached` so the indicators code path compiles on Windows targets

### Security
- **deps**: Bump `openssl` 0.10.76 → 0.10.78 to address GHSA-pqf5-4pqq-29f5 (CVE-2026-41676), GHSA-8c75-8mhr-p7r9 (CVE-2026-41678), GHSA-ghm9-cr32-g9qj (CVE-2026-41681), GHSA-hppc-g8h3-xhp3 and GHSA-xmgf-hq76-4vx2 — buffer overflow / out-of-bounds advisories in `Deriver::derive`, `aes::unwrap_key`, `MdCtxRef::digest_final` and PSK/cookie/PEM callbacks. Reached transitively via `suppaftp` → `native-tls`.
- **deps**: Bump `rand` 0.8.5 → 0.8.6 to address GHSA-cq8v-f236-94qc (Stacked Borrows soundness issue triggered by custom loggers calling `thread_rng()` under trace-level logging).

## [0.20.1] - 2026-04-21

### Added
- **Panels**: Context menu on `[≡]` button with Close / Split / Merge / Move actions (closes #16)
- **Panels**: Hotkey for panel action context menu (`Alt+K` / `Shift+F10`)
- **Panels**: Drag-and-drop panels by their top border

### Changed
- **Architecture**: Deduplicated drag overlay and menu action dispatch
- **Architecture**: Deduplicated layout-op error handling and navigation bookkeeping

### Fixed
- **Bookmarks**: Suppress xdg-open output to prevent TUI corruption

## [0.20.0] - 2026-04-19

### Added
- **LSP**: Rename symbol (default `F4`) — full WorkspaceEdit flow with prompt modal, guards for unsaved/no-identifier cases, i18n feedback on applied edits across 15 locales
- **Settings**: Redesigned settings modal with sidebar layout, functional groupings with separators, expandable Keybindings group, checkbox `[✓]/[✗]` style, native language names, Tab/Shift+Tab zone cycling
- **InfoModal**: Scrollable content for long script reports — scrollbar on right border, Up/Down/PageUp/PageDown/Home/End + mouse wheel
- **Panels**: `Ctrl+C` copy support across all panels; VTE terminal keyboard handling fix
- **Git**: Stash dropdown menu from git status button (replaces separate stash panel)
- **Git**: `F2` rename stash message in dropdown menu
- **Git**: Stage all / Unstage all / Revert all / Log buttons in git status panel
- **Help**: Help generator reads configurable keybindings instead of hardcoded values
- **i18n**: Translated 46 missing settings/permission keys, added English runtime fallback, `lsp_rename_*` keys across 15 locales

### Changed
- **Architecture**: Decomposed `modal_handler.rs` (1694 → 659 LOC, -61%) into 6 focused submodules (git/bookmark/search/path/progress/script)
- **Architecture**: Decomposed `mouse_handler.rs` (1531 → 530 LOC, -65%) into 3 submodules (indicators/submenu/layout)
- **Architecture**: Added `AppState` facade getters (`is_menu_open`, `is_resource_modal_open`, `has_pending_action`, `active_modal`) and migrated 13 call sites
- **Architecture**: Consolidated 5 scattered batch-operation fields into `BatchOperationState`; activated `app-core` traits (`StateManager`, `ModalManager`, `PanelProvider`, `LayoutController`)
- **Architecture**: Save-and-close flow deduplicated via `queue_remote_editor_upload()` / `force_save_active_editor()` helpers
- **Config**: Migrated all panel hotkeys from hardcoded matchers to config-driven `HotkeyTable`
- **Hotkeys**: `rename_symbol` default set to `F4` to avoid conflict with `save = [F2, Ctrl+S]`
- **Cleanup**: Removed empty `app-event` crate; replaced `eprintln!` with `log` macros; dropped debug logging remnants

### Fixed
- **Security**: Updated `rand` 0.9.2 → 0.9.4 (advisory RUSTSEC)
- **App**: Closed 3 async-upload TODOs — remote editor saves now reliably queue uploads
- **Settings**: UTF-8-safe string truncation in labels (no more panics on multibyte characters)
- **Scripts**: `direnv` JSON integration, `setsid` for process groups, journal prepare_render fix
- **Git**: Directory color uses majority status instead of worst-wins
- **Git**: Stash drop message, `Delete` key handling, and button click offset
- **Git**: Stash dropdown polish and cleanup
- **UI**: Toggle behavior for disk indicator, stash dropdown, terminal submenu, bookmark/script groups
- **UI**: Centred `rwx` headers over permission checkboxes in file properties modal
- **Image**: Prevent double `Escape` firing when closing image viewer

### Removed
- **Crates**: Empty `app-event` crate

[0.21.0]: https://github.com/termide/termide/releases/tag/0.21.0
[0.20.1]: https://github.com/termide/termide/releases/tag/0.20.1
[0.20.0]: https://github.com/termide/termide/releases/tag/0.20.0

## [0.19.0] - 2026-04-14

### Added
- **Scripts**: Form-based script creation (ScriptCreateModal) with name, group, type (Terminal/Background/Report), and project scope
- **Scripts**: F2 rename and Delete with confirmation for scripts and bookmarks in menu
- **Scripts**: Type icons in menu and operation cards (terminal, background, report)
- **Hotkeys**: Config-based `HotkeyTable` system replacing hardcoded key matching — all hotkeys now configurable via TOML
- **Hotkeys**: Cyrillic keyboard normalization for all keys (ЙЦУКЕН → QWERTY mapping including punctuation)
- **Panels**: Escape requests panel close with confirmation dialog
- **Errors**: All errors now shown as InfoModal dialogs instead of transient status bar messages
- **File Manager**: Interactive permissions editor in file info modal
- **Menu**: Disk usage indicator, calendar grid in menu navigation
- **Menu**: Project-local `.termide/` support for bookmarks and scripts
- **Sessions**: Delete session via Delete key in sessions modal

### Changed
- **Hotkeys**: `open_external` unified across FM and Git Log panels — default changed to `O / Alt+Enter` for VTE terminal compatibility
- **Hotkeys**: Removed dead "Universal" hotkeys section from help panel and config (-435 LOC)
- **Operations**: Redesigned operation cards with border titles, icons, and elapsed timer
- **Operations**: Script name shown in card border title instead of generic "Script"
- **Layout**: Width distribution uses largest-remainder algorithm (fixes rounding errors)
- **Refactor**: Removed legacy HotkeyKind/Hotkey/HotkeyProcessor semantic layer
- **Refactor**: Editor blame converted from hotkey toggle to config setting
- **Logging**: Silent `let _ = fs::*` operations replaced with proper error logging

### Fixed
- **SSH**: Prevent blank screen on SSH — skip `supports_keyboard_enhancement()` detection, add panic handler for terminal state recovery, guard against 0×0 terminal size
- **SSH/Terminal**: Add bounds checks to prevent buffer index panics during terminal resize
- **SFTP**: Fix overwrite conflict for local-to-remote copy — use upload request instead of remote-to-remote, resolve destination as file or directory via VFS stat
- **Scripts**: Sanitize filenames in script create/rename (replace invalid chars with `-`)
- **Scripts**: Fix submenu executing wrong script with mixed project/global sources
- **Scripts**: Properly kill scripts on cancel, support parallel report scripts
- **Keyboard**: Restore lost keys from 0.18.2 (PageUp/PageDown/Enter in Outline, Diagnostics, Git panels)
- **Keyboard**: Fix editor F2/F4 binding conflicts with global hotkeys
- **File Operations**: Preserve permissions on copy, use `fs::rename` for same-filesystem move
- **i18n**: Remove duplicate keys, fix unlocalized help panel strings

## [0.18.2] - 2026-04-02

### Added
- **Layout**: Adaptive default layout — 1/2/3 panel groups based on terminal width (<100, 100-139, 140-199, 200+)
- **Directory Picker**: Tree-view navigation with expand/collapse (Right/Left), cursor matching file manager style
- **Hotkey**: `Alt+N` for creating new session (configurable)
- **Theme**: Norton Commander theme auto-selected on Linux VT (16-color terminals)
- **File Manager**: Single-file copy shows full path with filename for inline rename

### Fixed
- **Help Panel**: Opens in wide group instead of narrow sidebar
- **Command Palette**: Category and keybinding columns right-aligned consistently
- **Git**: Directory replacing deleted symlink now shows correct status (Added, not Deleted)
- **Directory Picker**: Long paths truncated left with ellipsis

### Changed
- **Layout**: Auto-width groups now receive remaining space (not average of fixed groups)
- **Documentation**: Updated theme count to 38, added missing themes to tables, Ctrl+Shift+P hotkey

## [0.18.1] - 2026-03-27

### Fixed
- **File Manager**: Canonicalize `current_path` at all write points (new, navigate, GoHomeDir) to fix symlink/bind-mount watcher mismatch — root cause of repeated auto-refresh failures
- **Git**: Skip diff coloring for gitignored files (added `git check-ignore` check)
- **Git**: Count local commits as ahead when remote refs are missing (empty remote after clone)
- **Watcher**: Canonicalize repo root from git events; detect MERGE_HEAD, FETCH_HEAD, REBASE_HEAD, CHERRY_PICK_HEAD
- **Terminal**: Strip spurious newlines from soft-wrapped lines on copy (track per-line `wrapped` flag)
- **Modal**: Use high-contrast fg/bg inversion for buttons in all remaining modals (info, info_action, editable_select, tree_search)
- **Terminal**: Add debug_assert for buffer/wrapped-flag length sync

## [0.18.0] - 2026-03-26

### Added
- **Git Stash Panel**: Dedicated panel for stash management (Pop, Apply, Drop, Diff via context menu); accessible from Tools menu and git-status Stash button; session persistence
- **Git Blame**: Inline blame annotation in editor (Alt+B) showing author, age, commit hash, and summary; enabled by default for git repos; async loading
- **Command Palette**: Quick access to all commands via Ctrl+Shift+P
- **LSP Find References**: Open references panel with Shift+F12 showing all symbol usages across project
- **LSP Rename Symbol**: Rename symbol under cursor with F2 via LSP WorkspaceEdit
- **Themes**: 4 new themes — blue-sky (light), pinky-pie (light), green-backs (light), billiard (dark)
- **Git Diff**: Adaptive diff colors and arrow key navigation

### Changed
- **Git Stash**: Extracted from inline ViewMode in GitStatusPanel into standalone `panel-git-stash` crate with SelectModal context menu
- **Panels**: Git Log, Git Stash, and Git Diff panels are now singletons (reuse existing instead of creating duplicates)
- **Editor**: Opening an already-open file focuses existing tab instead of creating duplicate
- **Modal Buttons**: Use high-contrast fg/bg inversion for reliable readability across all themes
- **Terminal**: F-key escape sequences replaced with lookup table
- **SFTP**: Magic number polling intervals replaced with named constant

### Fixed
- **InputModal**: Left/Right arrows now navigate between OK/Cancel buttons (were intercepted by text input handler)
- **Git**: Lines outside git repo no longer incorrectly highlighted
- **Git Blame**: Annotation rendered on correct line (was off by one)
- **Git Blame**: Age formatter shows months range (avoids "0 years ago")
- **Hotkeys**: Resolved terminal/tmux conflicts, added missing bindings
- **Config**: `switch_directory` hotkey now configurable in file_manager.keybindings

### Refactored
- **PanelExt**: Reduced deprecated downcasts and fixed code duplication
- **Documentation**: Updated hotkey references, added Git Blame docs, Find References and Rename Symbol docs in all 3 languages

## [0.17.4] - 2026-03-24

### Added
- **Git Diff**: File filter dropdown — click the `[filter ▼]` widget to show only Added, Modified, or Deleted files

### Fixed
- **Git**: Subdirectories inside untracked directories now highlighted green (previously only top-level untracked dir was highlighted)
- **File Manager / Git Status**: Actions on deleted files (move, copy, rename) now ignored to prevent errors
- **Editor**: All lines shown as Added (green) for untracked files, matching git status behavior

### Performance
- **Core**: `Panel::prepare_render()` now accepts `Arc<Config>` instead of `&Config`, eliminating per-frame allocations
- **Editor**: Pre-allocated syntax style vectors in line rendering

## [0.17.3] - 2026-03-23

### Added
- **Session Switcher**: Filter input field in the session switching modal — typing filters sessions by path (case-insensitive substring match); backspace removes last character; navigation (↑↓/Enter/Esc) works on filtered results
- **Git Log**: Repo and branch selector dropdowns — click `[repo ▼]` or `[branch ▼]` widgets to open inline dropdown lists for switching repositories and branches directly from the git log panel

### Fixed
- **Git Log**: Clicking an open selector now toggles it closed (instead of reopening); clicking one selector while another is open now switches immediately in one click
- **Git Log**: Branch dropdown aligned with its selector position; branch selector placed immediately after repo selector
- **File Manager**: Bare Cyrillic hotkeys now translated to Latin (e.g., pressing `щ` on ЙЦУКЕН layout acts as `o`)
- **File Manager**: `o` key added as fallback for open-with-external-viewer (in addition to `Ctrl+Enter`)
- **Git Status**: Modifiers cleared when rendering dropdown items to prevent strikethrough style bleeding from previous render
- **Git**: Repository paths canonicalized to deduplicate symlinked repos (prevents same repo appearing twice in repo selector)
- **Editor**: Render cache invalidated after file reload from disk — ensures updated content is displayed immediately

### Changed
- **Assets**: Theme screenshots refreshed, 15 new theme previews added
- **Refactor**: Magic submenu index numbers replaced with named constants (`SESSIONS_SUBMENU_SWITCH`, `TOOLS_SUBMENU_GIT_LOG`, etc.) across all menu action handlers

[0.17.4]: https://github.com/termide/termide/releases/tag/0.17.4
[0.17.3]: https://github.com/termide/termide/releases/tag/0.17.3

## [0.17.2] - 2026-03-22

### Added
- **Menu**: Keyboard navigation over resource indicators — Right/Left arrows now extend beyond the 5 menu items to the 4 right-side indicators (network ↓/↑, CPU, RAM, clock); Enter opens the corresponding modal and closes the menu; indicators highlight with the standard selected style when focused
- **System Monitor**: Network activity modal — clicking the ↓/↑ network indicator opens a modal showing top processes by connections; displays listening TCP ports and established connection count per process, sorted by connections descending; works cross-platform without elevated privileges (Linux: `/proc/net/tcp`+`/proc/<pid>/fd`; macOS: `lsof`; Windows: `netstat`+`tasklist`)

### Changed
- **Layout**: New panels inserted immediately after the currently active panel (instead of appending to the end of the group)
- **Git Status**: Panel now auto-registers with the filesystem watcher independently — no longer requires a file manager panel to be open in the same repository for auto-refresh to work
- **File Manager**: Read-only `R` attribute rendered in `disabled` color (less visual noise)
- **Theme**: Terminal `disabled` color changed from `[200,200,200]` to `[120,120,120]` to be visually distinct from `fg [204,204,204]`

### Fixed
- **App**: Log UTF-16 decode errors in WSL shell detection instead of silently dropping them

## [0.17.1] - 2026-03-21

### Fixed
- **Windows**: Session files now save correctly — drive letter prefix (`C:\`) is stripped via `Path::components()` to prevent sessions from being written to the project root
- **Windows**: Triangle symbols `▶` (U+25B6) replaced with WGL4-compatible `►` (U+25BA) in all UI panels — fixes square/tofu rendering in default Windows console fonts

### Changed
- **Refactor**: `panel-file-manager/src/lib.rs` split into focused modules — `SelectionState`→`selection.rs`, `NavigationState`→`navigation.rs`, git tracking→`git_status.rs`, file-open logic→`operations.rs`; file reduced from 2694→2143 LOC
- **Refactor**: LSP server mutex guards hardened against thread-panic lock poisoning (`unwrap()` → `unwrap_or_else(|e| e.into_inner())`)
- **Refactor**: Eliminated 29 redundant string allocations (`to_string_lossy().to_string()` → `into_owned()`) across multiple crates

## [0.17.0] - 2026-03-20

### Added
- **UI / Editor / Terminal**: Hex color preview popup on `Ctrl+click` — clicking on a `#rgb` or `#rrggbb` value shows a color swatch while the button is held; works in both the editor and terminal panels
- **Theme**: 9 new built-in themes: `ayu-dark`, `catppuccin-macchiato`, `everforest`, `github-dark`, `gruvbox`, `kanagawa`, `material-ocean`, `rosepine`, `tokyonight`

### Fixed
- **Theme**: Menu bar items and editor cursor line now use `accented_fg` on `accented_bg` surfaces — fixes low-contrast rendering in `windows-98`, `dos-navigator`, and similar themes
- **Theme**: Disabled color contrast improved in classic retro themes (`norton-commander`, `volkov-commander`, `far-manager`, `windows-95`); `github-light` error color corrected to GitHub red
- **UI**: Indic script cursor desync fixed via unicode-width fork — cursor no longer drifts when editing text containing Devanagari, Bengali, or other complex scripts
- **File Manager**: Right arrow key now only expands directories in tree view; no longer also triggers directory entry
- **App**: Fixed double-nesting when copying a directory with OverwriteAll conflict mode selected

### Changed
- **Refactor**: Removed leaky pub exports, dead methods, and simplified regex statics across multiple crates (no behavior change)

## [0.16.4] - 2026-03-19

### Fixed
- **Git Status**: Pull button was silently truncated in narrow panels — buttons now wrap to the next line instead of being cut off
- **Git Status**: Button order changed to Pull → Push → Diff → Commit so the most critical sync actions appear first and are always visible
- **Git**: Files inside untracked directories now correctly show as Added in file manager git status
- **App**: `git fetch` errors are now displayed in the status bar instead of being silently swallowed
- **CI**: AUR PKGBUILD is now synced from the repository before version substitution

### Changed
- **Git Status / App**: Git panels (git-status, git-log) now sync their repository list when the user navigates to a new directory, so the panel reflects the current repo without a manual refresh
- **Refactor**: `ThemeColors` now derives `Copy` — eliminates heap allocations on every render frame
- **Refactor**: Parallel `unstaged_*` / `staged_*` tree fields in `GitStatusPanel` consolidated into a single `FileTree` struct, removing 8 redundant fields
- **Refactor**: Duplicate header rendering code in git-status panel extracted into reusable helpers (×4 → ×2 call sites)

## [0.16.3] - 2026-03-17

### Fixed
- **App**: Disk space in status bar is now cached per tick instead of calling `statvfs` on every render — eliminates potential blocking on NFS mounts under high input rate
- **App**: Resource modal auto-refresh interval unified — CPU, RAM and Disk modals all use `resource_monitor_interval` config (was hardcoded 3 s for process modals); default interval changed from 1 s to 2 s

### Changed
- **App**: Disk modal now auto-refreshes on tick like CPU/RAM modals
- **Refactor**: Preserve original error types in VFS/file-ops paths; remove dead code; optimize rendering hot path

## [0.16.2] - 2026-03-16

### Added
- **Terminal**: Shell picker submenu under Windows > Terminal — lists all available shells, marks default with ●, saves selection to config (#12)
- **Docs**: Document shell picker feature (en, ru, zh)

### Fixed
- **Terminal**: Deduplicate shells in picker by canonical path + basename — eliminates duplicates on NixOS and merged-usr distros while keeping sh/bash as separate entries
- **Windows**: Coalesce pasted text into bracketed paste events (#13)
- **Git**: Unpushed commits indicator was showing total project commits instead of ahead count
- **App**: Clear cached shells when closing menu by clicking outside it
- **UI**: Move Terminal to top of Windows submenu for faster access

## [0.16.1] - 2026-03-16

### Added
- **UI**: Calendar modal on clock click — monthly grid with day navigation (arrows, PgUp/PgDn for months, Home to jump to today)
- **UI**: Colorized panel titles and improved status bar styling
- **Git Log**: Open commit in browser with `o` / `Shift+Enter`
- **VFS**: FTP/FTPS and SMB connection support via address bar input

### Changed
- **Refactor**: Deduplicate grapheme utilities into shared `termide-ui` crate
- **Refactor**: Clean up menu bar rendering, remove `TERMIDE_LANG` env variable
- **Performance**: Fix render allocations and SMB error handling
- **Docs**: Sync documentation with recent feature changes

## [0.16.0] - 2026-03-16

### Added
- **Windows**: Native Windows 11/10 support via ConPTY (no WSL required)
- **Windows**: Native Win32 APIs for disk space and process detection
- **Windows**: Git Bash as default shell on Windows
- **Windows**: Windows MSVC build target in CI release workflow
- **Theme**: New `terminal` theme — classic black background inheriting terminal colors
- **Network**: Real-time network throughput monitor (download/upload) in header bar
- **Security**: Symlink validation in scripts loader — prevents directory traversal
- **Security**: 30-second timeout for background git operations (push/pull/fetch)
- **i18n**: `git_operation_timed_out` translation in all 15 locales

### Fixed
- **SSH**: Ghost divider line and drag coalescing for smooth SSH resize
- **File Manager**: Open source files in editor even when executable bit is set
- **Docs**: Sync theme count (24→25), language count (15+→21), remove duplicate doc link
- **Docs**: Fix deb package description language count (19→21)
- **Code**: Cleanup formatting and dead code from PRs #9, #10, #11
- **Build**: Gate executable permission variables behind `#[cfg(unix)]`

### Changed
- **Performance**: Replace PowerShell subprocess calls with native Win32 APIs on Windows
- **Docs**: Add native Windows installation section to all 3 language docs
- **Docs**: Update platform list to include native Windows support

## [0.15.4] - 2026-03-15

### Added
- **Git Status**: Trigger background `git fetch` on Ctrl+R refresh
- **App**: Bell notification for git push/pull completion and terminal exit
- **Clipboard**: OSC 52 clipboard fallback for SSH/headless sessions

### Fixed
- **Terminal**: Prevent panic on UTF-8 search (Cyrillic, emoji) — advance by match length instead of 1 byte
- **File Manager**: Use full path when entering nested directory in tree view

### Changed
- **Performance**: Skip mouse handler processing and simplify OSC 52 logic
- **Performance**: Skip idle timer reset and forced redraw on mouse hover
- **Performance**: Replace `.repeat()` padding with static `PAD` slice in file manager rendering
- **Performance**: Cache menu layout in `MenuLayout` struct to avoid repeated allocations
- **Refactor**: Improve VFS error logging in batch handler
- **Refactor**: Remove dead `find_visible_by_path` method

## [0.15.3] - 2026-03-13

### Added
- **Git Status**: Single-click directory icon to expand/collapse tree nodes

### Fixed
- **Modal**: Correct quit confirm title and button layout
- **Modal**: Adjust checkbox indent and spacing in InputModal
- **i18n**: Add `modal_confirm_title` key — ConfirmModal no longer shows "Yes" as title
- **i18n**: Localize hardcoded "Confirm" string in file manager paste confirmation
- **Docs**: Fix syntax highlighting language count in README (19→21)
- **Docs**: Update CONTRIBUTING.md with current i18n architecture (15 languages, TOML-based)

### Changed
- **Refactor**: Replace SelectModal with ChoiceModal for editor close dialogs

## [0.15.2] - 2026-03-13

### Added
- **File Manager**: Tree view with expandable/collapsible directories (`→`/`←` or `l`/`h` in vim mode)
- **File Manager**: In-tree incremental search (`/`) — filter files as you type with auto-expanding matches
- **File Manager**: Cascading selection — selecting a directory with `Insert` selects all files within it
- **File Manager**: Nested git status — directories show aggregated status of their children
- **Search Modal**: Unified search modal with file glob and content search modes from file manager (`Ctrl+F` / `Ctrl+Shift+F`)
- **Search Modal**: Tree-based result display with expandable file groups for content search

### Fixed
- **Search Modal**: Tab/Shift+Tab now trigger initial search in non-Text modes (matching F3/Shift+F3 behavior)
- **Git**: Handle empty original content for new/untracked files in diff cache

### Changed
- **Refactor**: Deduplicated nested submenu navigation in menu actions
- **Refactor**: Unified git-status file selection and tree building helpers
- **Refactor**: Extracted VFS URL parsing and source name helpers in batch handler
- **Performance**: Cached line boundary calculations in git-status panel loops

## [0.15.1] - 2026-03-11

### Added
- **Terminal**: Text search with `Ctrl+F` — search across scrollback buffer and visible screen with match highlighting, navigation, and auto-scroll
- **Core**: `Searchable` trait for unified search across Editor, Journal, and Terminal panels
- **Search Modal**: Button focus area with keyboard navigation (Down/Up to switch, Left/Right between buttons)

### Fixed
- **Terminal**: Default search keybinding changed from `Ctrl+Shift+F` to `Ctrl+F` — host terminals (GNOME Terminal, etc.) intercept `Ctrl+Shift+F`
- **Journal**: Auto-scroll suppressed during active search to keep viewport on current match

## [0.15.0] - 2026-03-10

### Added
- **File Manager**: Symlink creation from copy modal and follow-symlink navigation
- **UI**: Emoji icons for panel types in title bars
- **File Manager**: Font modifier styling — ITALIC for symlinks, BOLD for executables
- **File Manager**: Grouped sorting — directories → executables → regular files

### Changed
- **Editor**: Git gutter uses background-colored line numbers with auto-contrast instead of foreground coloring
- **Refactor**: Reduced coupling, tightened visibility (`pub(crate)`), extracted panel factory
- **Performance**: Cached SFTP file name allocations, reduced per-frame config cloning
- **Docs**: Updated README and docs — CLI options, Ctrl+/ comment toggle, package managers

### Fixed
- **Git**: Inline diff detection for consecutive modified lines (Del…Del Ins…Ins blocks now paired correctly)
- **Git**: Symlink path resolution — `canonicalize()` before `strip_prefix()` for diff loading
- **Git Status**: Directory label format in tree view
- **UI**: Tilde expansion for paths in copy/move/symlink/save-as modals
- **File Ops**: Prevent symlink deletion from destroying target data
- **File Manager**: Prevent ".." from being selectable
- **UI**: Double spacing in collapsed panel headers

## [0.14.3] - 2026-03-08

### Fixed
- **Resource Modals**: Normalize CPU % by core count (0–100% of total capacity instead of per-core)
- **Resource Modals**: Filter out threads (VfsLoader, GC-marker) and kernel threads from process lists
- **Resource Modals**: Add spacing between count and CPU columns to prevent overlap at high values
- **Resource Modals**: Always show process count (was hidden when count=1)
- **Resource Modals**: Remove colon separator in Segments modal rows
- **Resource Modals**: Auto-refresh CPU/RAM modal content every 3 seconds
- **SSH**: Validate port range (1–65535) instead of digits-only check

### Changed
- **Disk Modal**: Redesigned with free%, free, total columns and colored free values
- **Disk Modal**: Added column headers with i18n support (15 languages)
- **Performance**: Zero-allocation case-insensitive sort in file manager (was allocating on every comparison)
- **Performance**: Terminal keybindings cloned only when config changes (was cloned every frame)
- **Code Quality**: Synced ConflictResolution variants across core/modal/file-ops
- **Code Quality**: Added `#[must_use]` to 11 pure getters in BookmarksConfig
- **Security**: FTP password zeroed in memory on provider drop

## [0.14.2] - 2026-03-06

### Added
- **Editor**: Toggle comment with Ctrl+/ (line/block comment support)
- **Keyboard**: Ctrl+/ added to help panel shortcuts

### Fixed
- **Keyboard**: Normalize Ctrl+/ for legacy terminals (Ctrl+_ mapping)
- **App**: Require double-click on title bar to open directory picker (prevents accidental opens)

## [0.14.1] - 2026-03-04

### Added
- **File Manager**: F3 opens files in read-only mode (view mode)
- **File Manager**: Directory picker on title click for quick navigation
- **File Manager**: Keyboard shortcuts for rename (R/F2), view (V/F3), edit (E/F4), new file (F/Ctrl+N)
- **Git Status**: Keyboard shortcuts for revert, view, edit
- **Layout**: Improved accordion panel insertion and removal behavior
- **Git Status**: Auto-fetch on init to show correct pull button

### Changed
- **I18n**: `init()` and `init_with_language()` return `Result` instead of panicking
- **Codebase**: Added `must_use` attributes, fixed unsafe unwrap

### Fixed
- **Terminal**: Resize alternate screen buffer on window resize
- **Git**: Canonicalize paths before strip_prefix for symlink repos
- **File Manager**: Deleted files appearing in wrong directories
- **Keyboard**: Fixed incorrect and missing keyboard shortcuts in documentation

## [0.14.0] - 2026-02-25

### Added
- **UI**: Replace home directory prefix with `~` in terminal title, FileManager panel titles, sessions modal, and directory switcher
- **UI**: Update terminal window title when switching or creating sessions
- **Editor**: Ctrl+Up/Down for paragraph/symbol navigation

### Changed
- **UI**: Deduplicate dropdown hit-test logic, fix swallowed errors in menu rendering
- **Panel Operations**: Auto-close operations panel when it becomes empty

## [0.13.0] - 2026-02-24

### Added
- **Editor**: Auto-closing brackets and quotes with context-aware logic (don't close apostrophes mid-word)
- **Editor**: Ctrl+Left/Right word navigation and Ctrl+Shift+Left/Right word selection
- **Editor**: Split-bracket indent on Enter between matching pairs (`{|}` → three lines with proper indentation)
- **Editor**: `auto_indent` and `auto_close_brackets` configuration options

### Changed
- **VFS**: Deduplicate SFTP operations via `spawn_op`/`spawn_op2` helpers (-224 LOC)
- **I18n**: Replace unsafe pointer cast in `t()` with safe `Box::leak` approach
- **I18n**: Use fallback instead of guard-checked `expect` in pluralization
- **Editor**: Extract word boundary logic from vim motions into shared `word_boundary` module

## [0.12.6] - 2026-02-23

### Added
- **CLI**: `--log-level`, `--no-lsp`, `--config` command-line arguments
- **CLI**: Set terminal window/tab title to "Termide: <cwd>" on startup
- **Logger**: TRACE log level and trace user input events

### Changed
- **Git Status**: Remove flat view mode, always use tree view
- **ProgressModal**: Deduplicate 8 constructors via shared base + struct update syntax (-166 LOC)
- **API**: Return `&[T]` instead of `&Vec<T>` in `PanelGroup::panels()` and `TerminalScreen::get_line_by_absolute()`
- **Constants**: Centralize `MEGABYTE` in `termide-config`, remove duplicates from `panel-editor` and `modal`
- **Codebase**: Remove unused `_buffer` parameter from `build_diagnostic_maps`
- **Codebase**: Remove redundant clones, deduplicate constructors, fix unwrap

### Fixed
- **Editor**: Invalidate wrap cache on selection delete
- **Journal**: Account for trailing empty line in auto-scroll check
- **Journal**: Bind auto-scroll to cursor position instead of key codes
- **Terminal**: Update cursor position on arrow key movement

## [0.12.5] - 2026-02-18

### Added
- **Git Status**: Auto-switch between tree and flat view based on panel width (>= 35 columns)

### Changed
- **Codebase**: Extract `TREE_VIEW_MIN_WIDTH` and `MAX_RECURSION_DEPTH` shared constants
- **Codebase**: Consolidate `SpeedTracker` into `file-ops` crate, re-export from `state`
- **Terminal**: Deduplicate constructor code via `set_env`/`spawn_reader`/`build` helpers
- **Git Status**: Optimize tree prefix computation from O(n²) to O(n) reverse scan
- **Clipboard**: Graceful fallback on headless systems instead of panic

### Fixed
- **Editor**: Correct cursor positioning with wide characters at wrap boundary and in no-wrap mode
- **Session**: Prevent duplicate unsaved buffer files on auto-save

## [0.12.4] - 2026-02-17

### Added
- **Outline**: YAML and XML regex fallback for outline panel when tree-sitter is unavailable

### Changed
- **Editor**: Extract viewport/scrolling logic into dedicated `editor_viewport.rs` module (-572 LOC from core.rs)
- **Editor**: Extract generic `poll_receiver` helper to deduplicate LSP polling methods
- **Codebase**: Replace magic numbers with named constants (`PROGRESS_THROTTLE_FILES`, `EXECUTABLE_MASK`)
- **Codebase**: Preserve error context in VFS lock/channel/FTP operations instead of discarding
- **Codebase**: Replace `is_none() + unwrap()` pattern with `is_none_or` and double `.all()` iteration with single-pass check

### Fixed
- **Git**: Show local commit count as ahead when no remote/upstream is configured
- **Git Status**: Re-discover git repository on refresh after external `git init`
- **Session**: Restore non-empty orphaned unsaved buffers instead of deleting them
- **Editor**: Invalidate word-wrap cache on undo/redo, replace, and vim edits

## [0.12.3] - 2026-02-09

### Added
- **Status Bar**: Display LF/CRLF line ending indicator before encoding (UTF-8) in editor status bar

### Changed
- **Codebase**: Deduplicate `LineEnding` enum — single definition in buffer crate root, reused internally

### Fixed
- **Buffer**: Normalize CRLF line endings to LF on file load, preserving original type for save
- **Editor**: Normalize line endings on paste for VTE-based terminals
- **Terminal**: Add Alt+Enter as fallback for newline input on VTE terminals
- **Codebase**: Reduce duplication and improve safety across VFS and rendering modules

## [0.12.2] - 2026-02-08

### Added
- **i18n**: Complete Chinese (zh) localization — translated all remaining English UI strings
- **i18n**: Translated git action labels (stage, unstage, commit, etc.) across all locales
- **Documentation**: Added full Chinese documentation set (doc/zh/) and README.zh.md

### Changed
- **Documentation**: Updated English and Russian docs with new keybindings, menu items, panel types, LSP/Vim sections, and modernized config example

### Fixed
- **Outline Panel**: CJK headings no longer truncated to first character — use display width instead of character index for positioning

## [0.12.1] - 2026-02-08

### Added
- **File Manager**: Toggle hidden files visibility with `.` key

### Changed
- **InfoModal**: Colored segments, multiline support and truncation
- **Codebase**: Rename Welcome remnants to Help across codebase

### Fixed
- **Layout**: Refresh stale panels on next/prev switch in group — fixes Outline going empty after panel switching
- **File Manager**: Treat directory symlinks as directories
- **App**: Enable search in vim normal mode and JournalPanel
- **Outline**: Repopulate outline after expanding collapsed panel

## [0.12.0] - 2026-02-07

### Added
- **Outline Panel**: Structural code navigation using tree-sitter queries with regex fallback for markdown/HTML; tree-drawing prefixes, cursor sync, and keyboard/mouse navigation
- **Global Hotkeys**: Keyboard shortcuts for Outline, Diagnostics, and Git Log panels
- **File Manager Edit Button**: Replaced Git Status button with Edit in file info modal

### Changed
- **Code Quality**: Eliminated unsafe unwraps across app and git crates, deduplicated batch operations
- **Modal Handlers**: Deduplicated modal handlers, added path traversal guard and RwLock recovery
- **Panel Index Cleanup**: Removed obsolete panel_index field, fixed related clippy warnings

### Fixed
- **Outline Sync**: Outline panel now syncs on panel navigation and debounces live edits
- **Outline Resync on Close**: Outline panel rebinds to another editor (or clears) when tracked editor is closed

## [0.11.3] - 2026-02-06

### Added
- **4 New Themes**: Matrix (digital rain), Terminator (Skynet HUD), Pip-Boy (Fallout CRT), Manuscript (medieval parchment)
- **Adaptive Default Layout**: Width-dependent session layout — wide terminals (>= 160 cols) get 3-group layout, normal terminals get 2-group layout with sidebar accordion
- **GitStatus in Default Sidebar**: New sessions automatically include GitStatus panel in the sidebar accordion when a git repository is detected
- **Diagnostic Row Caching**: Editor caches diagnostic row counts for faster viewport scrolling with LSP diagnostics

### Changed
- **State Module Split**: Refactored monolithic `crates/state/src/lib.rs` into submodules: `batch`, `layout`, `operations`, `pending_action`, `ui`
- **Dead Code Removal**: Removed unused functions across 7 crates (`clipboard::has_text`, `git::check_git_available`, `logger::get_entries`, `editor::cleanup_temp_file`, `theme::all_themes`, `theme::builtin_theme_names`, `system_monitor::cpu_usage_float`)
- **Removed text-search Crate**: Deleted unused `termide-text-search` crate from workspace
- **Documentation Update**: Updated README, architecture docs, and developer guides (EN+RU) to reflect current workspace structure, 24 themes, 15 languages, all panel types

### Fixed
- **Security**: Updated `time` crate 0.3.45 → 0.3.47 to fix stack exhaustion DoS vulnerability (GHSA)
- **Editor Diagnostics**: Reverted diagnostic row deduplication in viewport scroll methods that caused incorrect cursor positioning
- **Watcher Registration**: Fixed watchers not being registered on session switch; optimized `.git/objects` watch exclusion
- **Terminal Link Highlight**: Fixed Ctrl+click link highlight offset for non-ASCII content in terminal panel
- **File Manager Git Root**: Preserved `git_root` on internal navigation, fixed post-commit refresh losing git context
- **File Manager Redraw**: Fixed missing redraw after async git status update completed

## [0.11.2] - 2026-02-04

### Fixed
- **UTF-8 Panic**: Fixed byte-index panic when resizing panels with Cyrillic/Unicode text — now truncates by display width, not byte offset
- **Editor Word-Wrap Mouse**: Fixed cursor mispositioning on mouse click in word-wrap mode when git deletion markers are present
- **Editor Word-Wrap Scroll**: Fixed viewport failing to scroll past lines with deletion markers or diagnostics in word-wrap mode
- **Editor Visual Cursor**: Fixed cursor unable to reach end of last visual row during page navigation in word-wrap mode
- **Editor Inline Diff Click**: Fixed mouse click offset in no-wrap mode when inline diff deleted text shifts visual positions
- **Git Status Stale Panel**: Collapsed git-status panel now marks itself stale and refreshes on expand (MarkStale/RefreshIfStale)
- **Git Status Title**: Collapsed git-status panel title now updates branch/file counts on git/filesystem events
- **Git Diff Toggle**: Mouse click on file header in git-diff panel now correctly toggles collapse
- **Operations Panel Focus**: Opening the operations panel no longer steals focus from the active editor
- **CodeQL Security**: Broke taint chain for cleartext-logging alerts in VFS types

## [0.11.1] - 2026-02-01

### Added
- **109 New Tests**: Added tests across 8 crates covering critical gaps (layout, config, buffer, clipboard, core, git, i18n, session)

### Changed
- **Stale-on-Collapse Optimization**: Collapsed panels skip tick/watcher/git/LSP background work; refresh once when expanded again
- **Expanded-Aware Iterators**: Added `iter_all_panels_with_expanded_state_mut()` and `iter_expanded_panels_mut()` to LayoutManager
- **LSP Polling Scoped to Expanded Editors**: Loading status updates only run for visible editor panels

### Fixed
- **CI/Security**: Vendored OpenSSL for cross-platform builds, fixed macOS statvfs types, redacted credentials from logs
- **SFTP Stale Bug**: Remote panels are never marked stale by local fs/git events (prevents broken reconnections)
- **VFS Spinner Hang**: FileManager tick always drains VFS and git-status receivers even when collapsed, preventing stuck spinners
- **VFS Error Draining**: Fixed early return in FileManager tick that prevented VFS error results from being consumed

## [0.11.0] - 2026-02-01

### Added
- **VFS with SFTP Support**: Remote file operations via sftp:// protocol — browse, open, edit, upload, download remote files
- **Unified File Operations System**: OperationManager with pause/cancel support for copy, move, delete, upload, download
- **Operations Panel**: Dedicated panel showing active file operations with progress cards and speed tracking
- **Conflict Resolution**: End-to-end conflict handling — overwrite, skip, rename, overwrite-all, skip-all
- **Byte Progress Bar**: Single-file upload/download progress with byte-level granularity
- **Background Operations Indicator**: Status bar indicator for running file operations
- **Ctrl+C Copy in Terminal**: Copy selected text with Ctrl+C when selection is active
- **Auto-scroll During Selection**: Continuous auto-scroll when dragging mouse beyond editor/terminal viewport
- **Word Wrap Caching**: Cached word wrap functions for faster cursor movement in large files
- **Text Selection in Modals**: Full text selection support in all input fields
- **Word Wrap in Journal**: JournalPanel now supports word-wrapped log entries
- **Version Header in Help**: Help panel displays current version
- **Mouse Scroll Coalescing**: Batched scroll events reduce render cycles during fast scrolling

### Changed
- **i18n Cleanup**: Removed 98 dead translation keys, wired 30 new keys for previously hardcoded UI strings
- **OperationManager Migration**: Migrated local copy, delete, batch upload/download, and directory copy to unified system
- **Logging Migration**: Switched to standard `log` crate macros throughout the codebase
- **Module Decomposition**: Split monolithic `app/mod.rs` into focused submodules (watcher, session, background_ops, etc.)
- **SuggestionInput Component**: Extracted reusable dropdown input widget from bookmark modal
- **Zero-alloc Rendering**: Reduced allocations in rendering hot paths with static buffers
- **Adaptive Tick Rate**: Event loop slows from 24 FPS to 5 FPS after 500ms idle, reducing CPU to near-zero
- **Conditional System Monitor Redraw**: Only redraws status bar when CPU% or memory MB actually changes
- **Watcher Registration**: Split from per-tick polling; registration runs only on panel add/navigate

### Fixed
- **Operations Panel Tracking**: Fixed batch and remote operation tracking in operations panel
- **Conflict Reuse**: Fixed conflict resolution reuse and batch progress tracking
- **Duplicate Downloads**: Prevented duplicate downloads when copying from remote
- **Editor Upload Flow**: Fixed close-after-save and file manager refresh for remote saves
- **Session Panel Widths**: Adapt panel widths to current terminal size on session restore
- **Terminal Duplicate Prompts**: Prevented duplicate prompts during sync_output transitions
- **Editable Select Padding**: Fixed extra empty lines and padding in dropdown
- **VFS Path Sync**: Fixed local directory navigation path synchronization
- **Git Session Restore**: Preserved repository list when restoring session with submodule
- **Unicode Search Highlighting**: Corrected Unicode handling in editor search
- **Spinner CPU Usage**: Throttled spinner redraws to reduce idle CPU
- **Bookmark Navigation**: Fixed dropdown keyboard navigation and mouse click handling

## [0.10.1] - 2026-01-23

### Changed
- **LSP Performance**: Reduced lock contention and reorganized response handling
- **Editor Refactoring**: Extracted mouse handling to separate module
- **Modal Cleanup**: Removed unused panel_index field from SelectOption
- **Theme Colors**: Updated theme color usage in modals and dropdowns

### Fixed
- **Terminal Sync Artifacts**: Defer cache invalidation during sync_output batches to prevent partial frame rendering
- **Terminal Render Clearing**: Clear render area before drawing to prevent visual artifacts
- **Modal Width Stability**: Fixed editable select width during dropdown toggle
- **Terminal Cache**: Added cache invalidation for all buffer-modifying operations

## [0.10.0] - 2026-01-23

### Added
- **Vim Mode**: Full vim keybinding support for Editor panel with Cyrillic keyboard layout support
- **Directory Switcher**: Quick directory navigation modal with Ctrl+P, recent directories, and fuzzy search
- **Bookmark Add Modal**: Smart group input with dropdown suggestions for organizing bookmarks
- **Modal Paste Support**: Paste text directly into modal input fields with control character filtering

### Fixed
- **Terminal Visual Artifacts**: Fixed race condition in sync_output cache invalidation
- **Terminal Batch Rendering**: Force cache invalidation on ED (clear screen) commands
- **Buffer Invariant**: Added ensure_buffer_size() to prevent IL/DL edge cases

### Documentation
- Added documentation for vim mode, directory switcher, and bookmarks features

## [0.9.1] - 2026-01-22

### Added
- **Linux TTY Support**: Native terminal colors for Linux console/framebuffer (TERM=linux)
- **Remote Branch Display**: Git Status panel shows remote branches not available locally
- **DECSTBM Scroll Regions**: Proper CSI scroll region support for terminal applications

### Changed
- **Terminal Refactoring**: Extracted utility modules (clipboard, disk_space, link_detection, shell_utils)
- **Editor Refactoring**: Decomposed core.rs into focused modules (LSP, movement, search, text)
- **Git Refactoring**: Split monolithic lib.rs into command, commits, files, operations modules
- **Performance**: Cached regex patterns for link detection, reduced panel code duplication
- **DRY Improvements**: Extracted helpers for file/terminal opening across panels

### Fixed
- **Synchronized Output**: Fixed cache invalidation when exiting sync_output mode (CSI ? 2026 l)
- **CI Release Notes**: Fixed extraction of release notes from CHANGELOG.md

### Performance
- **Terminal**: Reduced SSH input latency and htop rendering overhead

## [0.9.0] - 2026-01-20

### Added
- **LSP Integration**: Full Language Server Protocol support with completion, diagnostics, hover, and go-to-definition
- **Git Diff Panel**: GitHub-style diff viewer with commit diff viewing from Git Log panel
- **Save As Modal**: New dialog with executable checkbox for setting file permissions (Ctrl+Shift+S)
- **Report Scripts**: Scripts with `.report.` suffix run in background and show output in modal dialog
- **Runtime Language Switching**: Change UI language on the fly with 15 language support
- **Dynamic Help Panel**: Replaced static WelcomePanel with context-aware help
- **Git Status Enhancements**: Init button when no repository, left-ellipsis path truncation, enhanced file properties
- **Terminal Features**: File path detection, multi-line link highlighting, bracketed paste support
- **Editor Features**: Disk space info in status bar, improved PageUp/PageDown behavior
- **UI Improvements**: Smart title truncation with Unicode ellipsis, unified animated spinners

### Changed
- **Menu Renamed**: "Tools" → "Windows", "Actions" → "Scripts" for better UX
- **Keybindings**: Ctrl+Shift+S now opens Save As (was Force Save)
- **Submenu Renamed**: "Manage actions" → "Manage scripts"
- **Git Diff Style**: Unified file headers with termide design system
- **Refactoring**: Extensive code cleanup with Command Pattern, state extraction, and helper consolidation

### Fixed
- **i18n**: Format keys moved to correct section, warnings redirected to journal
- **Git**: Submodule detection by parsing .gitmodules
- **Copy/Move Modals**: Removed duplicate text

### Documentation
- **LSP Docs**: Added comprehensive LSP documentation with configuration examples
- **Scripts Docs**: Updated for new menu names and .report. suffix feature
- **Editor Docs**: Added Ctrl+Shift+S Save As keybinding

## [0.8.9] - 2026-01-15

### Added
- **Terminal URL detection**: Ctrl+hover highlights URLs (cyan + underline), copies to clipboard, Ctrl+click opens in browser
- **ImagePanel reuse**: Browsing images reuses existing panel instead of creating new ones
- **Git async operations**: Push/Pull run in background with spinner indicator and result modal

### Fixed
- **Modal UX**: InfoModal closes only on Enter, Escape, or button click (not any key press)
- **Modal display**: Git operation results show actual output without "Error:"/"Status:" labels
- **Unicode click detection**: Fixed button click detection for Unicode text using grapheme width
- **Git TUI corruption**: Stdout/stderr piped to prevent git output from corrupting terminal display

### Changed
- **Git spinner location**: Moved from status bar to GitStatusPanel for better visibility during panel switches
- **UI cleanup**: Consolidated duplicate code and removed dead code
- **Menu structure**: Restructured menu and fixed log viewer truncation

## [0.8.8] - 2026-01-13

### Security
- **lru vulnerability**: Fixed GHSA-rhfx-m35p-ff5j (IterMut Stacked Borrows violation) by updating to lru 0.16.3

### Added
- **Configurable keybindings**: Full keybinding customization via config.toml for all panels
- **Shared abstractions**: New ClickTracker, Viewport, SelectionStyle utilities for DRY code

### Changed
- **Dependencies**: Updated ratatui 0.29→0.30, ratatui-image 5→10
- **Performance**: 50-500x speedup in hot paths (grapheme iteration, git diff markers, LRU eviction, gitignore checks)
- **Refactoring**: Integrated ClickTracker into GitStatusPanel and FileManager (~40 LOC saved)

## [0.8.7] - 2026-01-12

### Added
- **Install script**: Nix installation method with `nix profile install` for NixOS users
- **Install script**: Nix shown as "(recommended for NixOS)" on NixOS systems

### Fixed
- **Install script**: Works correctly when piped via `curl | sh` (reads from /dev/tty)
- **Install script**: Fixed download URLs (removed incorrect `v` prefix from version)
- **Install script**: Fixed ANSI escape codes appearing literally in success message
- **Install script**: Added `--refresh` flag to ensure latest version is installed via Nix

### Changed
- **Build**: Enabled LTO and strip for release builds (-14% binary size: 29→25 MiB)
- **Packaging**: Removed obsolete help/themes install steps (files are embedded in binary)
- **Nix**: Track Cargo.lock for reproducible flake builds

## [0.8.6] - 2026-01-11

### Added
- **i18n**: 25 missing translation keys for Git panel and preferences in 7 languages (de, es, fr, hi, pt, th, zh)

### Fixed
- **Theme dropdown**: Mouse clicks now work correctly for all items (not just first 12)
- **Terminal paste**: Removed explicit flush preventing React/Ink TUI app overflow errors (e.g., Claude Code)

### Changed
- **README**: Added "Why Termide?" comparison table and quick navigation links
- **README**: Fixed theme screenshot paths

## [0.8.5] - 2026-01-07

### Added
- **Universal install script**: New `install.sh` for easy cross-platform installation

### Fixed
- **Config hot-reload**: Editor now applies settings (theme, word_wrap, tab_size) when saving config.toml
- **UTF-8 paths**: Git Status panel correctly handles non-ASCII file paths in truncation

### Changed
- **Git repo discovery**: Repositories now discovered from panel paths instead of project root
- **Performance**: O(n²) → O(n log n) optimization in nested paths removal algorithm
- **Performance**: Reduced allocations in search replace using `take()` instead of `clone()`
- **Code quality**: Extracted helper methods in GitStatusPanel (git operations, rendering, navigation, mouse handling)
- **Code quality**: Removed unused `SearchDirection` and `Action::Group` from buffer module

## [0.8.4] - 2026-01-06

### Added
- **CI/CD automation**: Automatic AUR and Homebrew updates on release via GitHub Actions
- **AUR packages published**: `termide` (source) and `termide-bin` (binary) now available on AUR

### Fixed
- **Terminal text selection**: Selection now uses absolute buffer coordinates
- **Selection persistence**: Selection follows text when scrolling through scrollback
- **Ctrl+Shift+C**: Keyboard shortcut for copying terminal selection
- **Selection cleanup**: Selection cleared on keyboard input
- **Trailing whitespace**: Preserved when copying selected text

## [0.8.3] - 2026-01-01

### Fixed
- CI: Use Ubuntu 22.04 for Linux builds to ensure glibc compatibility with Debian 12

## [0.8.2] - 2026-01-01

### Added
- **Inline diff visualization**: Character-level diff highlighting for modified lines in editor (deleted text in red, inserted in green)
- **Git gutter markers**: Visual indicators in editor line numbers (`+` for added, `~` for modified lines)
- **Revert button**: Quick revert action for individual files in Git Status panel

### Fixed
- Git commands now properly detect repository when editing files in subdirectories
- Inline diff line mapping correctly tracks modified lines when other lines are added/deleted above
- Debian package (.deb) now includes binary in `/usr/bin/`
- README.md download links corrected for .deb and .rpm packages

## [0.8.1] - 2025-12-28

### Added
- **Alt+G hotkey**: Quick access to open/focus Git Status panel
- **Git Status navigation**: Spatial navigation with Up/Down between sections, Left/Right within rows
- **Git Status sticky headers**: Staged/Unstaged headers stay visible when scrolled
- **CommitModal improvements**: PageUp/PageDown support, mouse scroll in textarea
- **Terminal Shift+Enter**: Insert newline for multi-line input

### Fixed
- Git Status panel: PageDown now scrolls fully to show all files
- Terminal: Shift+Enter sends newline instead of CSI u escape sequence
- Editor: Mouse scroll no longer jumps back to cursor position
- CommitModal: Textarea border now uses correct accent color

### Documentation
- Added Shift+Enter shortcut to terminal documentation (EN/RU)
- Added Git panel menu item and Alt+G shortcut to UI docs (EN/RU)
- Updated help files for all 9 languages with Git panel shortcuts

## [0.8.0] - 2025-12-27

### Added
- **Git Status Panel**: Full git status panel with staged/unstaged files, commit/push/pull actions
- **Git Log Panel**: View commit history with navigation
- **Sessions Menu**: New/switch/change-root session actions via Ctrl+S menu
- **CommitModal**: Multi-line textarea for entering commit messages with Commit/Cancel buttons
- **TextArea component**: Multi-line text input with 2D cursor, selection, undo/redo, clipboard support
- **Input field improvements**: Text selection, undo/redo (Ctrl+Z/Y), clipboard support in modal input fields

### Fixed
- Modal input fields: UTF-8 handling, clipboard operations, text selection
- Collapsed panel titles: now show truncated title instead of empty string
- Git Status panel title: properly displays repo name, branch, and status indicators

### Changed
- Git Status panel: spinner icon during refresh, status numbers moved to panel title
- InlineSelector component: improved styling and interaction

## [0.7.0] - 2025-12-18

### Added
- **ImagePanel**: Native image preview using terminal graphics protocols (Kitty, Sixel, iTerm2)
- **Panel resize**: Drag-and-drop panel border resizing with mouse
- **F3 key**: View file without executing (executables open in editor)
- **Shift+Enter**: Force open file with system application (xdg-open)
- **Execute on Enter**: Run executable files directly in terminal
- Smart file type detection: raster images → ImagePanel, vector/video/binary → xdg-open

### Fixed
- Sessions list: cursor now positions on current session
- Editor: off-by-one error in smart word wrap
- SaveAs dialog: now uses file manager's working directory

### Changed
- Split `min_panel_width` config into separate parameters for finer control
- Binary file detection extracted to shared utility (`core::util::is_binary_file`)

### Documentation
- Updated file manager docs with new keyboard shortcuts (F3, Shift+Enter)
- Updated help screens for all 9 languages

## [0.6.1] - 2025-12-16

### Added
- Live theme preview: theme changes on cursor navigation in theme selection menu
- Theme restored on cancel (Esc), saved on confirm (Enter)

### Fixed
- Menu toggle on repeated click (Preferences dropdown now closes on second click)
- Nested submenu toggle (Themes menu closes on repeated click)
- i18n: pluralization for time_*_ago functions (fixed "{plural}" appearing in session list)

### Performance
- Git status: optimized from 6 to 2 git process spawns per call (66% reduction)
- RenamePattern::apply(): reduced allocations using Vec<&str> instead of Vec<String>

### Refactoring
- Extracted CursorNavigation trait for modal cursor navigation (DRY, -70 LOC)
- Extracted git_command helpers to reduce duplication
- DRY improvements in system-monitor and status_bar
- Removed dead code across multiple crates (~300 LOC)

## [0.6.0] - 2025-12-16

### Added
- File search modal (Ctrl+Shift+P) with async glob pattern matching
- Content search modal (Ctrl+Shift+F) with regex support for searching text in files
- Theme selection UI with nested dropdown menu in Preferences
  - Color preview for each theme showing bg/fg and accent colors
  - Immediate theme application and config persistence
- Theme refactoring: `all_theme_names()` and `get_by_name()` API for theme system

### Fixed
- Syntax highlighting fallback to theme foreground color for light themes
- Session modal: current session now highlighted with accent color and selectable
- Session modal and file search UX improvements

### Documentation
- Added file search (Ctrl+Shift+P) and content search (Ctrl+Shift+F) shortcuts
- Updated theme documentation with new menu-based selection method

## [0.5.4] - 2025-12-15

### Added
- Session switching modal (Alt+M → Sessions) to switch between open termide sessions
- Static loading indicator for file watcher initialization (replaced animated Braille spinner)

### Fixed
- Word wrap cursor positioning unified calculation
- Mouse selection offset with word wrap enabled
- Disk space indicator formatting (removed space before unit: "411/467GB")

### Performance
- File watcher now uses `ignore` crate to skip .gitignored directories

### Documentation
- Updated project structure in README and architecture docs to reflect workspace crates
- Updated i18n section to show all 9 supported languages
- Added Ctrl+D (duplicate line) to editor help files

## [0.5.3] - 2025-12-15

### Fixed
- Git status color flickering on directory reload (preserve cache during refresh)
- `.git` directory date not updating on commit when viewing repo root
- Single mouse click copying character to clipboard in terminal (now only drag selection copies)
- File manager git status update timing and CPU format display in menu bar

### Changed
- Unified git and filesystem watchers into single `UnifiedWatcher` with separate debounce intervals (300ms files, 1000ms git)

### Performance
- Optimized rendering and reduced memory allocations

## [0.5.2] - 2025-12-14

### Fixed
- Terminal scroll not working during user input wait (scroll events now bypass modal check)
- i18n placeholders showing '{}' instead of values (all 9 language files updated with named placeholders)

### Changed
- Removed duplicate `/i18n/` folder from project root (was unused copy)
- Moved `/help/` files to `crates/panel-misc/help/` for better code organization

## [0.5.1] - 2025-12-13

### Changed
- Terminal panel performance optimizations
  - Use `has_pending_output()` in event loop for efficient redraw triggering
  - Pre-allocate spans Vec for reduced allocations
  - Use O(1) VecDeque methods for row 0 operations
- Remove crates.io publishing (distribution via GitHub Releases, deb/rpm only)

### Fixed
- Git status display in file info modal now shows actual change count
- File manager cursor resets to position 0 when entering subdirectory
- Version consistency across modal, panel-editor, ui-render crates

## [0.5.0] - 2025-12-13

### Added
- Editor Tab key insertion and block indent/unindent (Tab/Shift+Tab)
- External file change detection with reload/close dialog
- Log viewer panel with Editor-based rendering (cursor, selection support)
- Mouse scroll based on cursor position, not panel focus
- Recursive file watching for git repositories

### Changed
- **Major architecture refactoring**: extracted 31 workspace crates from monolithic src/
  - Modular crate structure: app, app-core, app-event, app-modal, app-panel, etc.
  - Improved build times with incremental compilation
  - Better code organization and separation of concerns
- Type-safe panel communication architecture
  - `PanelCommand` enum replacing unsafe `dyn Any` downcasting
  - `CommandResult` enum for type-safe command responses
  - `handle_command()` method on Panel trait
- Modal dialog code consolidation
  - Shared frame rendering with [X] close button
  - Shared input field rendering with cursor
  - Reduced code duplication in search/replace modals
- Config restructured to nested TOML sections
- Async git diff computation to prevent UI freeze
- Gitignore-aware filesystem updates

### Fixed
- File manager cursor position preserved after file deletion
- Copy/paste operations no longer cause unwanted scroll
- Local timezone display for file modification times
- File sizes rounded to whole units and right-aligned
- Git diff deduplication to prevent UI freeze
- FS watcher feedback loops and deleted files display

### Performance
- Async git diff and gitignore-aware FS updates
- Cache `find_repo_root()` and throttle spinner
- Conditional redraw to reduce idle CPU usage
- Memory optimization: removed redundant clones

### Tests
- PanelCommand and CommandResult unit tests (7 tests in core)
- Editor handle_command integration tests (9 tests)
- FileManager handle_command integration tests (8 tests)
- Modal base module tests (4 tests)
- Large file handling tests (7 tests)
  - 10K+ line file loading and navigation
  - Scroll performance benchmark (50K lines in <100ms)

### Code Quality
- Zero TODO/FIXME comments in production code
- All 5 unsafe blocks documented with SAFETY comments
- Replaced 21+ critical `unwrap()` calls with `expect()` + context messages
- Fixed error swallowing in Editor `handle_key()` - errors now shown to user
- Removed dead code: unused `RequestDirSize` event and `PanelProvider` trait methods
- Optimized `get_selected_text()` - no longer copies entire buffer for large selections

## [0.4.0] - 2025-12-07

### Added
- Double-click word selection in editor
  - Select word between nearest delimiters with double-click
  - Proper handling of alphanumeric word boundaries
- Smart word wrapping with word boundary detection
  - Breaks lines at word boundaries when possible
  - Falls back to hard break for words wider than viewport
- Visual line navigation for word-wrapped text
  - Cursor Up/Down moves through visual lines, not buffer lines
  - Preserves preferred column across visual line movements
- Proper Unicode rendering for CJK and combining characters
  - Chinese/Japanese/Korean characters display with correct 2-column width
  - Hindi and other scripts with combining characters render correctly
  - Uses grapheme clusters for proper text segmentation
- Localization for 7 new languages
  - German (de), Spanish (es), French (fr), Hindi (hi)
  - Japanese (ja), Korean (ko), Portuguese (pt), Thai (th), Chinese (zh)
- Panel reordering hotkeys
  - Alt+[ and Alt+] to reorder panels within current group
  - Alt+PageUp/PageDown context-aware (reorder or switch)
- Kitty keyboard protocol support for proper Alt+Cyrillic handling

### Changed
- Major editor architecture decomposition
  - Extracted cursor movement to dedicated modules (physical, visual)
  - Separated rendering into focused modules (line, wrap, cursor, highlights)
  - Created RenderContext for shared rendering state
  - Keyboard handling with Command Pattern
- Translations migrated from Rust code to TOML files
  - Easier to add/update translations
  - Cleaner separation of concerns
- Terminal VT100 parser extracted to dedicated module
- Extensive code cleanup and DRY refactoring
  - Extracted TextInputHandler for modal inputs
  - Created path_utils module for path resolution
  - Added panel downcast helpers (PanelExt trait)

### Fixed
- Cursor Up/Down navigation with word wrap
- Git status tracking in subdirectories
- Editor navigation and viewport issues with word wrap
- App initialization with correct terminal size

### Performance
- Critical hot path optimizations (100-270x faster)
  - Vec pre-allocation when size is known
  - Eliminated unnecessary string allocations
  - Optimized terminal character shift with copy_within

## [0.3.0] - 2025-12-04

### Added
- Release management Claude Code skill for automated release workflow
  - Pre-release quality checks (fmt, clippy, test, build)
  - Multi-source change analysis (uncommitted, commits, file states)
  - Interactive version selection with validation
  - Automated version updates across 12+ files
  - Auto-generated CHANGELOG entries from git history
  - Post-update quality verification
  - Conventional commit generation and git tag creation
- XDG Base Directory Specification support
  - Config: `~/.config/termide/` (or `$XDG_CONFIG_HOME/termide/`)
  - Data: `~/.local/share/termide/` (or `$XDG_DATA_HOME/termide/`)
  - Cache: `~/.cache/termide/` (or `$XDG_CACHE_HOME/termide/`)
  - Proper cross-platform paths (Linux, macOS, Windows)
- Automatic session persistence with configurable retention
  - Sessions save automatically on focus loss (debounced)
  - Auto-cleanup of sessions older than configured retention period (default: 30 days)
  - Per-project session storage
  - Unsaved buffer persistence across sessions
- Comprehensive project documentation
  - CHANGELOG.md with full version history (0.1.0 to 0.2.0)
  - CONTRIBUTING.md with development guidelines
  - Updated issue templates
  - Revised security policy
  - Contributor Covenant Code of Conduct

### Changed
- **BREAKING**: FileManager is now a regular closable panel
  - Removed special fixed left panel handling
  - FileManager can be closed, resized, and moved between groups
  - Default initialization with 2 FileManager panels (50/50 layout)
  - Simplified architecture (-350 lines of code)
  - All panels are now first-class citizens with identical capabilities
  - Existing sessions will load with default layout

## [0.2.0] - 2025-12-04

### Added
- Comprehensive logging system with configurable levels (debug, info, warn, error)
- Real-time git diff visualization in editor line numbers
  - Display uncommitted changes with color-coded line numbers
  - Show deletion markers with count on horizontal lines
  - In-memory diff computation with debounced updates (300ms)
  - Localized deletion marker text (English/Russian)
- Configurable word wrap option in editor (enabled by default)
- Per-project session storage with automatic unsaved buffer persistence
- Automatic cleanup of old sessions (configurable retention period, default 30 days)
- New configuration options:
  - `word_wrap` - Enable/disable word wrap in editor
  - `min_log_level` - Minimum logging level (debug, info, warn, error)
  - `session_retention_days` - Session cleanup retention period
  - `show_git_diff` - Toggle git diff visualization
  - `fm_extended_view_width` - Minimum width for file manager extended view

### Changed
- Rewrite clipboard system using arboard library
  - Support both CLIPBOARD and PRIMARY selections on Linux
  - More reliable cross-platform clipboard operations
- Improve cursor rendering across all panels
  - Use inverse colors instead of theme selection colors
  - Better visual contrast and cursor visibility
  - Handle reverse attribute correctly in terminal panels
- Improve config auto-completion with hash-based detection
  - Automatically detect ALL missing config keys
  - No manual maintenance of required_keys array
  - Correctly handle optional fields
  - Normalize config file format

### Fixed
- Word wrap rendering bug causing single-line display
- Cursor going off-screen with git diff deletion markers
- Viewport calculations now account for virtual lines (deletion markers)
- Empty line rendering in word wrap mode
- Modified flag after undo/redo operations
- File manager navigation now remembers directory when going up
- Old API tests marked as ignored to fix CI

## [0.1.5] - 2025-12-02

### Fixed
- Package build issues for .deb and .rpm on ARM64 architecture
  - Removed aarch64 from package build matrices to avoid cross-compilation issues
  - Binary tarballs still support all platforms including ARM64

### Added
- Local package build testing script (`scripts/test-packages.sh`)

## [0.1.4] - 2025-12-02

### Added
- Package manager distribution support:
  - Debian/Ubuntu packages (.deb)
  - Fedora/RHEL/CentOS packages (.rpm)
  - Arch Linux AUR packages (source and binary variants)
  - Homebrew formula for macOS/Linux
- Enhanced Nix Flake support:
  - Add `packages.default` output with `rustPlatform.buildRustPackage`
  - Add `apps.default` for `nix run` support
  - Add `overlays.default` for nixpkgs integration
  - Install help files and themes in postInstall phase
- Automatic config file completion for new configuration keys
- Comprehensive installation documentation for all package managers

### Changed
- Reorganize README installation section with collapsible details blocks
- Use emoji icons for better visual navigation in documentation
- Update GitHub Actions workflow to build .deb and .rpm packages automatically

### Fixed
- GitHub Actions workflow dependencies (crates.io publication now requires all builds to succeed)
- Binary paths in cargo-deb and cargo-generate-rpm for cross-compilation
- Fail-fast strategy in build matrices to see all failures

## [0.1.3] - 2025-12-02

### Added
- **Accordion panel system** - Major architectural improvement
  - Smart panel stacking based on terminal width
  - Vertical accordion layout within horizontal groups
  - One expanded panel per group, others collapse to title bar
  - Configurable minimum panel width threshold (80 characters)
- New navigation hotkeys:
  - `Alt+Up/Down` - Navigate panels within group
  - `Alt+PgUp/PgDn` - Move panel to previous/next group
  - `Alt+Home/End` - Move panel to first/last group
  - `Alt+Plus/Minus` - Increase/decrease active group width
  - `Alt+Backspace` - Toggle panel stacking (merge/unstack)
- Developer documentation (`doc/en/architecture.md`, `doc/en/developer-guide.md`)

### Changed
- Complete panel layout system redesign
  - New `LayoutManager` for centralized panel group management
  - New `PanelGroup` for vertical panel stacking
  - Separate panel rendering logic
- Panel width management improvements
  - Fix redistribute after group deletion (8 locations)
  - Add zero-sum balance correction for resize operations
  - Fix auto-stacking calculation to use average width
  - Add proportional width redistribution across all groups

### Removed
- **BREAKING**: Removed `LayoutMode` (SimplePanel/MultiPanel) in favor of dynamic groups
- **BREAKING**: Changed panel navigation model from flat to hierarchical (groups + panels)

## [0.1.2] - 2025-11-29

### Added
- Duplicate line/selection feature (`Ctrl+D`)
- Replace operation feedback ("Replaced N occurrence(s)" message)
- File size validation before opening in editor (100 MB limit)
- Configurable tab size support (reads from `config.toml`)
- Crates.io publishing in release workflow

### Changed
- Migrate to semantic versioning tags without 'v' prefix (e.g., `0.1.2` instead of `v0.1.2`)
- Update license in Cargo.toml from dual (MIT OR Apache-2.0) to MIT only
- Improve error handling across the application
  - Replace panic with graceful error handling in theme parsing
  - Falls back to hardcoded default theme on parse errors
  - Better mutex error handling in terminal (22 `.lock().unwrap()` replaced with `.expect()`)
- Add clear error messages for oversized files

### Fixed
- Application crashes from invalid theme files
- Editor tab size now respects user configuration

## [0.1.1] - 2025-11-25

### Added
- Interactive search modal (`Ctrl+F`) with live preview and match counter
- Interactive replace modal (`Ctrl+H`) with dual input fields
- Tab/Shift+Tab navigation in search mode
- State preservation for search/replace queries
- `[X]` close button on editor panels
- Arrow key navigation between fields in replace modal

### Fixed
- Replace operation skipping matches on same line
- Inconsistent cursor positioning (now always at end of match with selection)
- Prev/Next navigation buttons resetting search state
- Escape key behavior (closes search first, then panel)
- Enter key in replace modal (now replaces instead of deleting)

### Changed
- Update match positions after replacement operations
- Standardize cursor positioning across all search/replace operations

## [0.1.0] - 2025-11-25

### Added
- Initial Termide release with complete feature set
- Terminal-based IDE with syntax highlighting for 15+ programming languages
  - Rust, Python, JavaScript, TypeScript, Go, C/C++, Java, Ruby, PHP
  - Haskell, Nix, HTML, CSS, JSON, TOML, YAML, Bash, Markdown
- Smart file manager with intuitive TUI interface
  - File type icons with attributes column
  - Symlink and executable file detection
  - Advanced keyboard and mouse selection controls
  - Recursive git status for directories
- Integrated virtual terminal with full PTY support
  - Ctrl+Shift+V paste with bracketed paste mode
  - 24 FPS rendering
  - Scrollback buffer and ANSI color support
- Multi-panel layout system
- Git integration
  - Background git status monitoring with file watching
  - Automatic updates on repository changes
  - Color-coded status indicators
  - Dimmed styling for gitignored files
  - Support for repository subdirectories
- 12 built-in themes
  - Dark: Default, Midnight, Dracula, OneDark, Monokai, Nord, Solarized Dark
  - Light: Atom One Light, Ayu Light, GitHub Light, Material Lighter, Solarized Light
  - Custom theme support from config directory
- System resource monitoring
  - Real-time CPU and RAM usage
  - Color-coded alerts
- Multi-language support (English, Russian)
  - Full Cyrillic keyboard layout support
  - Case-preserving hotkey translation
- Mouse support for all panels and UI elements
- Clipboard system for cut/copy/paste operations
- Batch file operations (copy, move, delete)
- Quit confirmation for unsaved changes and running processes
- Robust error handling and file size limits
- Automatic directory refresh on filesystem changes
- Cross-platform support (Linux, macOS, Windows via WSL)
- Multi-architecture builds (x86_64, ARM64)

### Technical
- Built with Rust using ratatui TUI framework
- Crossterm for cross-platform terminal manipulation
- Portable-pty for PTY implementation
- Tree-sitter for syntax highlighting
- Ropey for text buffer management
- Sysinfo for system resource monitoring
- Pre-commit hooks for code quality
- Comprehensive test suite
