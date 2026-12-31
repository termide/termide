# Terminal

The terminal panel provides a full-featured terminal emulator with pseudoterminal (PTY) support, ensuring compatibility with most console applications such as `bash`, `fish`, `htop`, and `mc`.

## Key Features

- **Interactive Shell**: Launches the default system shell (`fish`, `zsh`, `bash`, etc.) for command execution
- **Compatibility**: Supports `xterm-256color` and most standard ANSI control sequences, ensuring correct display of colors and text styles
- **Wide and combining characters**: CJK text, emoji and emoji sequences (skin tones, ZWJ) take the two columns the host terminal gives them, and combining accents attach to the character before them instead of taking a cell. Whether a variation selector widens a symbol (`⏱️`) is probed from the host terminal at startup, because terminals differ on it. Full-screen applications and coding agents such as `pi` keep their layout, erase the right rows, and place the cursor where they expect
- **Modern TUI Compatibility**: Responds to common terminal capability queries and supports negotiated keyboard/focus reporting used by applications such as `vim`, `neovim`, `yazi`, `htop`, and `lazygit`
- **Synchronized output**: A program that brackets a redraw in synchronized-output marks (`CSI ? 2026 h` … `l`) is shown only once the frame is complete, without flicker. An update that is never closed — the program died mid-frame, or a file containing the mark was printed with `cat` — stops holding the panel back after one second
- **Resizing**: Making the panel shorter moves its top lines into the scrollback once the blank lines below the cursor are used up, so the prompt you are typing at stays in view. Making it taller brings those lines back from the scrollback, keeping the content at the bottom; blank lines are added below only once the scrollback is used up. While a full-screen program uses the alternate screen, the scrollback is left alone
- **Scrollback**: A terminal keeps the last 10,000 lines that left the top of its screen, each up to its last visible character. Set `scrollback_lines` under `[terminal]` (`Alt+P` → Terminal) for more or fewer, up to 1,000,000, `0` for none; terminals opened after the change take it
- **Process Management**: When closing a terminal panel with running processes, the application will request confirmation before terminating them. Closing hangs up the shell as closing a terminal window does, so the jobs it started in the background (`sleep 999 &`) end with it
- **Bell**: A bell rung by the program reaches your terminal (bells less than 0.1 s apart ring once), and the header of a terminal panel that is not focused shows 🔔 in place of its icon until you focus it. In a project open in the background it marks the project with 🔔 on its menu bar button and in the `Projects` menu
- **Panel Title**: Shows `user@host/<directory> (<foreground command>)`. The directory is read from the running shell, so it follows a `cd` inside the panel; a panel started with a fixed command (for example an SSH session) is titled with that command instead
- **Live Working Directory**: The directory the panel reports to the rest of the application also follows a `cd` inside the shell — the directory switcher, opening a new panel "here", and the repository list of the git panels all use the directory you are actually working in. On Windows, see [Working directory on Windows](#working-directory-on-windows)
- **Layout Restore**: A restored terminal opens in the directory the shell was last working in, not the one the panel was originally created in. If that directory no longer exists, the nearest existing parent is used

## Interaction

| Shortcut               | Action                                     |
|------------------------|--------------------------------------------|
| `Ctrl+\`               | Open directory switcher                    |
| `Ctrl+F`               | Open text search in scrollback (a full-screen program such as `less` or `vim` gets the key instead) |
| `Esc`                  | Sent to the program, the shell at its prompt too (vi mode needs it); close the panel with `Alt+W`. Once the program has ended, `Esc` closes the panel |
| `Ctrl+C`               | Copy selection to clipboard **if text is selected**, otherwise sent to the shell as `SIGINT` |
| `Ctrl+V`               | Paste text from clipboard                  |
| `Shift+Enter`          | Insert newline (multi-line input)          |
| `Shift+PageUp`         | Scroll output history up                   |
| `Shift+PageDown`       | Scroll output history down                 |
| `Shift+Home`           | Go to beginning of output history          |
| `Shift+End`            | Go to current line (end of history)        |
| `Ctrl+Shift+Up`        | Previous command's prompt (see [Shell Integration](#shell-integration)) |
| `Ctrl+Shift+Down`      | Next command's prompt                      |

**Keyboard Layout Support:**

Termide supports Cyrillic keyboard layouts for common shortcuts. When using a Russian/Cyrillic layout, paste (`Ctrl+V`) works without switching to a Latin layout — pressing it with the Cyrillic letter on the same physical key is recognized automatically. The same goes for the control chords sent to the program: `Ctrl+С` interrupts it as `Ctrl+C` does, `Ctrl+В` sends end-of-file as `Ctrl+D` does.

All other key combinations are passed directly to the application running in the terminal.

When an application inside the terminal requests modern keyboard reporting, Termide switches from legacy xterm-style key encoding to the negotiated compatibility mode. This helps applications distinguish ambiguous combinations such as `Ctrl+I` vs `Tab`, `Ctrl+M` vs `Enter`, and modified `Esc`/`Backspace`.

**Modified arrow keys and Home/End** are encoded as the standard xterm CSI
`1;{mod}{final}` escape sequence (`{mod}` is the xterm modifier parameter:
`2` = Shift, `3` = Alt, `5` = Ctrl, `6` = Ctrl+Shift, and so on; `{final}`
is `A`/`B`/`C`/`D`/`H`/`F`). In practice this means `Ctrl+Left` / `Ctrl+Right`
trigger `backward-word` / `forward-word` in bash/zsh readline, `Shift+Home` /
`Shift+End` select to line boundaries where the shell supports it, and so on.
Plain arrows keep their existing path, including application-cursor-mode
substitution (`\x1bOA` vs `\x1b[A`). `Alt+Left` / `Alt+Right` remain bound
globally to previous/next panel group and therefore aren't forwarded.

The global `Alt+F` (new file manager) and `Alt+B` (add bookmark) are taken
before the terminal too, so readline's `forward-word` and `backward-word`
are reached with `Ctrl+Right` / `Ctrl+Left` instead, or rebind those keys
under `[general.keybindings]`. `Alt+D` detaches a
[detached instance](detached-instances.md); outside one it has nothing to do and goes
to the shell, as readline's `kill-word`.

The other global `Alt+<letter>` keys are taken first as well, among them
readline's `Alt+T` (transpose words), `Alt+C` (capitalize), `Alt+L`
(downcase) and `Alt+N` / `Alt+P` (history search); rebind them under
`[general.keybindings]` to give them to the shell. `Ctrl+P` opens the
command palette at a shell prompt, where `Up` recalls the previous command;
while a full-screen program — vim, less, fzf — has the screen, it goes to
that program.

A shell with no binding for such a sequence echoes its last letter: bash 5
and zsh print `A` for `Shift+Up`, `D` for `Shift+Left`, and so on. Any
xterm-compatible terminal behaves the same. Bind the keys in `~/.inputrc`
for bash, for example:

```
"\e[1;2A": previous-history
"\e[1;2B": next-history
"\e[1;2C": forward-char
"\e[1;2D": backward-char
```

## Text Search

Press `Ctrl+F` to open an inline find bar docked at the bottom of the panel (the
same UX as the editor and file manager), with a titled top border (`─ Search ─`)
that separates it from the grid above. The search
works across the entire scrollback buffer and the visible screen:

- **Live preview**: matches are highlighted as you type; the bar shows a match
  counter (e.g. "3 of 12")
- **Toggles**: `[Aa]` case sensitivity and `[.*]` regular-expression matching
  (click, or focus the button row and press `Enter` / `Space`)
- **Navigation**: the `◄ Prev` / `Next ►` buttons, `Enter`, or `F3` /
  `Shift+F3` step between matches; the viewport scrolls to the current match
- **Focus**: `Tab` switches focus between the bar and the terminal grid, so you
  can scroll the grid while the bar stays open
- **Refresh**: `Ctrl+R` re-runs the query against the current scrollback
- **Close**: `Escape`

The search keybinding defaults to `Ctrl+F` (instead of `Ctrl+Shift+F`) because most host terminals intercept `Ctrl+Shift+F` for their own search. While a full-screen program has the alternate screen up, the key goes to it — page-down in `less` and `vim` — since the scrollback the bar searches is not what the program shows; at the shell's screen readline's `forward-char` is on `Right`.

## Shell Integration

A terminal starts bash, zsh and fish so that they mark each prompt and each
command they run (the `OSC 133` escape sequences other terminals use too).
They still read your own startup files as they would anyway — `~/.bashrc`;
zsh's `.zshenv`, `.zprofile`, `.zshrc` and `.zlogin` from your `ZDOTDIR`;
fish's configuration — and nothing else of yours changes: only the marks are
added (fish 4 marks its commands itself). Other shells start as they are, and
any shell that prints these marks itself gets the same features. With the
marks:

- **`Ctrl+Shift+Up` / `Ctrl+Shift+Down`** scroll the prompt of the command
  above or below the top of the view to the top; past the last prompt, the
  view goes back to the live screen. While a full-screen program has the
  alternate screen up, the keys go to it. They are `prev_prompt` and
  `next_prompt` under `[terminal.keybindings]`
- **A failed command** — one that ended with a non-zero exit code — is
  marked on the panel's left border, in the theme's error colour, along the
  rows of its prompt and output
- **Copy command output** in the panel's `[≡]` menu copies the output of the
  last command, without its prompt; `copy_command_output` under
  `[terminal.keybindings]` has no key by default
- **Send to agent** and `@term` take the last command — see below

A command at a prompt in a shell without the marks (one started inside the
terminal, a remote one over SSH) is not marked, and the commands of a
cleared screen are forgotten with it. Turn it off with
`shell_integration = false` under `[terminal]` (`Alt+P` → Terminal); the
terminals opened after the change start their shells as they are.

## Sending to the Agent

The panel's `[≡]` menu (`Alt+K`) offers **Send to agent**: the terminal's
selection; without one, the last command the shell marked — its prompt line
and its output, at most the last 1,000 lines of it — with its exit code, or
that it still runs; without marks, its last 200 lines (screen and scrollback,
the blank lines below the prompt left out). The text goes into the prompt of
the agent panel you last used, or of a new one, under a
`[#1 terminal …, 80 lines]` placeholder, and that panel takes focus.
`send_to_agent` under `[terminal.keybindings]` has no key by default. From the
agent's side, `@term` takes the same text; see the [agent](agent.md) page.

## Shell Selection

You can choose which shell to launch via the **Windows > Terminal** submenu. The submenu lists all shells detected on your system:

- **Linux/macOS**: shells from `/etc/shells`, plus common paths (`/usr/bin/fish`, `/usr/bin/zsh`, `/bin/bash`, `/bin/sh`) and NixOS-specific paths
- **Windows**: Git Bash, PowerShell Core (`pwsh`), Windows PowerShell, Command Prompt (`cmd`), and WSL distributions

The currently configured default shell is marked with **●**. Selecting a shell opens a new terminal with that shell and saves it as the default for future terminals.

You can also set the default shell in `config.toml`:

```toml
[terminal]
default_shell = "/usr/bin/fish"
```

The coding agent runs its commands in this shell too when it is bash, zsh or fish, and in bash otherwise.

### Working directory on Windows

Windows has no call that tells one program where another is working, so the
terminal learns the shell's directory in one of two ways:

- **From the shell process** — Command Prompt and Git Bash keep it up to date,
  so a `cd` (including a drive change such as `D:` or `cd /d D:\work`) is
  followed with no setup
- **From the shell itself** — PowerShell's `Set-Location` does not update the
  process, so PowerShell has to announce each directory with the
  `OSC 9;9` or `OSC 7` escape sequence. Windows Terminal asks for the same
  setup, so a profile prepared for it already works here. Otherwise add this
  to your `$PROFILE`:

```powershell
function prompt {
  $loc = $executionContext.SessionState.Path.CurrentLocation
  $out = ""
  if ($loc.Provider.Name -eq "FileSystem") {
    $out += "$([char]27)]9;9;`"$($loc.ProviderPath)`"$([char]27)\"
  }
  $out += "PS $loc$('>' * ($nestedPromptLevel + 1)) "
  return $out
}
```

With oh-my-posh, set `"pwd": "osc99"` in its configuration instead.

When the shell announces a directory, the announcement wins over the process.

## Mouse Support

- **Text Selection**: In the normal shell/scrollback view, click and drag with the left mouse button to select text, then `Ctrl+C` copies it. When the application inside the terminal enables xterm mouse tracking (e.g. an editor or agent), the mouse belongs to that application (it draws its own selection); hold `Alt+drag` for a local Termide selection instead, which `Ctrl+C` then copies
- **Double-click**: Select the word under the cursor; **triple-click**: select the whole line
- **Scroll Wheel**: Scroll through terminal output history until the application inside the terminal enables mouse tracking. After that, the wheel is passed through to the application
- **Ctrl+hover on a URL/path**: Highlight it — whole, across the rows it wraps over — and copy it to the clipboard. A path counts when it exists: absolute, `./`, `../` or `~/`; a `:line:col` after it is not part of it
- **Ctrl+Click on URL/path**: Follow it inside termide, as a viewer link opens (see [HTML preview](html.md)): a web address in the built-in viewer, a directory or a server address (`smb://`, `sftp://`, `ftps://`, `nfs://`) in the file manager, a file where **Open…** would open it
- **Ctrl+Alt+Click on URL/path**: Open it outside — a web address in the browser, a file in its system application
- **Ctrl+Click on hex color**: Show color preview popup (e.g. `#ff0000`, `#abc`) — visible while button is held, disappears on release
- **Application Interaction**: If a console application (e.g., `htop` or `mc`) enables xterm mouse tracking, Termide gives it priority for click, drag, move, and wheel events inside the terminal content area

## Application Compatibility Notes

- **Keyboard negotiation**: Termide answers the common keyboard capability queries used by modern TUI applications and supports negotiated `CSI u` / `modifyOtherKeys` compatibility modes when requested by the application
- **Focus reporting**: If an application enables xterm focus events (`?1004`), Termide forwards host terminal focus gain/loss as `CSI I` / `CSI O`
- **Terminal identity**: The inner PTY keeps the regular `xterm-256color` baseline and adds compatibility through runtime negotiation rather than by pretending to be a different terminal
