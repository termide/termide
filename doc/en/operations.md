# Operations Panel

The Operations panel surfaces every background file-system operation
(copy, move, upload, download, delete, batch transfer) and every
background command. Each operation gets its own card with a progress
bar, source/destination, transferred bytes and elapsed time.

## Opening and closing

The panel opens automatically when the first background operation
starts. It can also be opened from the application menu.

Operations keep running when you switch to another project, and the
panel goes along with you: it is shown in the project you switch to,
not left behind in the one you left. A command's card names the
project it runs in when that is not the current one.

Several files copied or moved together share one card. They go on one
after another whatever you open meanwhile; when one meets a taken name
while a dialog is open, the question appears once that dialog is closed.
Another copy of several files started in the meantime waits for the first
to end, and the status bar says so. Uploads of files from this machine
whose names are free on the server do not wait: two of them run side by
side, each to its end.

Two operations run at a time; a further one waits its turn, its card
already shown, and can be cancelled while it waits. It then runs on the
connection it was started on, whichever servers you opened meanwhile.

It takes only the rows its cards need and leaves the rest of the column
to the panels next to it, growing and shrinking as operations start and
finish; with nothing to show it is a header and a one-line notice. It
never claims more than half of the column — beyond that the cards
scroll. Resizing it by hand (`Alt+Shift+=` / `Alt+Shift+-`, or dragging
its border) switches it to an ordinary fixed height until it is closed.

Closing follows the standard panel rules (`Alt+W`, `Alt+X`, `F10`, or `Esc`
when nothing is selected). With an operation highlighted, `Esc`
cancels that operation instead of closing the panel — see the
keybindings below.

When a file operation, or a git push or pull, finishes, termide rings
the terminal bell. `bell_on_operation_complete = false` under
`[general]` (**General → Bell on operation complete** in the settings)
silences it; it is on by default.

## Keybindings

| Shortcut                       | Action                                            |
|--------------------------------|---------------------------------------------------|
| `↑` / `↓` (or `k` / `j`)       | Move the cursor between operations                |
| `Home` / `End` (or `g` / `G`)  | Jump to the first / last operation                |
| `Enter`                        | Show the output of the selected background command |
| `Space`                        | Pause or resume the selected operation            |
| `Esc` / `Delete` / `F8`        | Cancel the selected operation (asks to confirm)   |
| Mouse wheel                    | Scroll the cards when they do not all fit         |

`k` / `j` and `g` / `G` work with `vim_mode` on only.

Cancelling an operation always asks for confirmation first,
regardless of which key (or the popup menu) triggers it. `Esc` only
cancels when an operation is highlighted; with no selection it falls
through to the application's default close-panel-on-Esc.

## Per-operation popup menu

Clicking the bracketed type icon (`[↑]`, `[↓]`, `[⧉]`, `[➜]`, …) in
an operation card's border opens a popup menu scoped to that
operation:

- **Show output** — same as `Enter`; background commands only.
- **Pause** / **Resume** — same effect as `Space`. Toggles the paused
  state of the operation. A command cannot be paused: its menu has no
  **Pause**, and `Space` on its card does nothing.
- **Cancel** — same as `Esc` / `Delete`; asks for confirmation first.

While an operation is paused a small `⏸` indicator appears between
the bracketed type icon and the label (for example
`[↑] ⏸ Copy (upload) 23%`).

## Output of a background command

A click on the card of a command with `mode = "background"`, or `Enter`
on it, opens its output in a terminal panel: live, in color, with the
scrollback. What you type there goes to the command, `Ctrl+C` included.
Closing the panel does not stop the command, so nothing is asked, and
the next click shows the output again. To stop the command, cancel it
on its card.

The card of a command that succeeded disappears as before. One that
failed stays, with `✗`, its exit code and how long it ran, and still
shows its output; `Esc` / `Delete` or **Close** in its menu takes it off
the panel without asking. An output panel that is open when the command
ends stays open with the last output until you close it.

Quitting termide stops the background commands still running; the quit
question names them. Closing a project does not stop them.

## Cancel cleanup

Cancelling an operation that has already moved bytes does **not**
silently leave junk behind:

### Remote upload

A cancelled upload asks nothing. The file under way was being written
beside its target under a hidden name; Termide removes it, and a file it
would have replaced stays as it was. Files of a folder that had already
arrived stay on the server. The exceptions are in
[Transferring files](vfs.md#transferring-files).

### Local / remote batch

For a batch operation that has already produced files at the
destination, the modal offers two paths:

- **Delete copied** — removes everything the batch wrote so far.
- **Keep copied** — leaves the partial set in place.

The list of paths to clean up is built from the batch's tracked
destinations, so only files that came from this cancelled batch are
affected; pre-existing files at the destination stay untouched.
