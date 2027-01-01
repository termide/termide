# Termide

[![GitHub Release](https://img.shields.io/github/v/release/termide/termide)](https://github.com/termide/termide/releases)
[![CI](https://github.com/termide/termide/actions/workflows/ci.yml/badge.svg)](https://github.com/termide/termide/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](https://opensource.org/licenses/MIT)

**English** | [中文](README.zh.md) | [Русский](README.ru.md)

An all-in-one terminal workspace for your workstation and your servers: code editor with LSP, dual-pane file manager with SFTP/FTP, terminal, git, database viewer and a coding agent — one zero-config static binary written in Rust.

**[Website](https://termide.github.io)** | **[Documentation](doc/en/README.md)** | **[Releases](https://github.com/termide/termide/releases)** | **[Screenshots](https://termide.github.io/#screenshots)** | **[Telegram](https://t.me/termide_news)** | **[Code signing policy](doc/en/code-signing.md)**

<p align="center"><img src="https://termide.github.io/assets/screenshots/tour.gif" alt="Termide — editor, file manager, terminal and viewers in one TUI" width="900"></p>

## Why Termide?

Terminal editors cover the code; everything around it — files on remote hosts, databases, git, long-running shells, a coding agent — usually takes plugins or separate tools. Termide ships all of it in one binary that works out of the box on a laptop, a server, or a phone. It does not try to replace those tools; it covers the part you reach for every day, in one place:

| Task | Usually | In Termide |
|------|---------|------------|
| Keep work alive after SSH drops | tmux, screen | Detached instances |
| Move files between hosts | mc, ranger, scp | Dual-pane file manager with SFTP / FTP |
| Edit code and configs | vim, nano | Editor with LSP |
| Review and commit | lazygit, tig | Git status, log and diff panels |
| See what is hogging the machine | htop, ss | Resource monitor |
| Look into a database | sqlite3, psql | Database viewer |
| Ask a model to change code | aider, Claude Code | Agent panel, or those agents inside it |

Editor, LSP, terminal, git and project layouts are a given among terminal editors; this table lists what the others lack or leave to plugins:

| Feature | Termide | Fresh | Vim/Neovim | Helix | Micro |
|---------|:-------:|:-----:|:----------:|:-----:|:-----:|
| Built-in Coding Agent (local or hosted models) | ✓ | ✗ | plugin | ✗ | ✗ |
| MCP Servers | ✓ | ✗ | plugin | ✗ | ✗ |
| Dual-pane File Manager | ✓ | tree only | plugin | ✗ | ✗ |
| Background File Operations | ✓ | ✗ | plugin | ✗ | ✗ |
| Password Vault | ✓ | ✗ | plugin | ✗ | ✗ |
| Database Viewer | ✓ | ✗ | plugin | ✗ | ✗ |
| Hex / Binary Viewer & Editor | ✓ | ✗ | plugin | ✗ | plugin |
| Diagram Viewer (Mermaid) | ✓ | ✗ | plugin | ✗ | ✗ |
| HTML Preview | ✓ | ✗ | plugin | ✗ | ✗ |
| Image Viewer | ✓ | ✗ | plugin | ✗ | ✗ |
| Resource Monitor | ✓ | ✗ | ✗ | ✗ | ✗ |

**Termide = Editor + File Manager + Terminal + Git + Agent in one TUI application.**

## Principles

- **Self-contained** - One static binary with no runtime dependencies: SSH and TLS are Rust libraries, with no OpenSSL or libssh2, so the same file runs on Alpine, in a distroless container or in Termux. Tools you already have — git, language servers, a browser for the agent's web search — are picked up when present.
- **At home on a desktop and on a server** - Native graphics and the system clipboard on a workstation; over SSH, `termide --detached` keeps editors, shells and jobs alive across disconnects ([Detached Instances](doc/en/detached-instances.md)), and the file manager reaches other hosts over SFTP / FTP.
- **Your data stays yours** - No telemetry, no update checks: termide connects only to the servers, databases and model endpoints you point it at. The agent stays off until you configure a model, and with a local one your code never leaves the machine.
- **Secrets are guarded** - Connection passwords live in an encrypted vault under a master password (Argon2, X25519 and XChaCha20-Poly1305), never in bookmarks, layouts or logs ([Password Vault](doc/en/passwords.md)); an agent connection's API key comes from an environment variable or the same vault.
- **Nothing hidden from you** - Every prompt the agent's model sees — the system prompt, service prompts, tool descriptions — is a plain file you can read and override, and `/prompt` shows the assembled result ([The system prompt](doc/en/agent.md#the-system-prompt)). Settings, keybindings, themes and commands are TOML.

## Features

| | |
|:---:|:---:|
| <img src="https://termide.github.io/assets/screenshots/agent.png" alt="Coding agent at work" width="440"> | <img src="https://termide.github.io/assets/screenshots/file-manager.png" alt="File manager with nested git status" width="440"> |
| Coding agent at work | File manager with nested git status |
| <img src="https://termide.github.io/assets/screenshots/db.png" alt="Database viewer" width="440"> | <img src="https://termide.github.io/assets/screenshots/git.png" alt="Git log with the commit graph" width="440"> |
| Database viewer | Git log with the commit graph |

### Code

- **Editor** - Syntax highlighting for 23 languages, LSP completion, hover, go to definition, references, rename and diagnostics; toggle comment, auto-indent, auto-close brackets; optional Vim mode
- **Outline and diagnostics** - Structural navigation synced with the cursor (`Alt+O`) and an LSP diagnostics panel (`Alt+I`)
- **Debugger** - Breakpoints in the gutter (`Ctrl+F8`), `F5` to run to them; a debug panel with the call stack, variables and stepping over DAP (lldb-dap, GDB, debugpy, Delve), or lldb, gdb, Delve and pdb in a terminal
- **Search and replace** - Live preview, match counter, regex
- **Docs next to the code** - Rendered Markdown, HTML (a text-mode browser that saves pages as Markdown) and Mermaid diagrams drawn as text; `Ctrl+E` switches to the source
- **Hex editor** - Hex/ASCII view with a byte cursor, selection and search; overwrite editing with a `.bak` backup
- **Images** - Native graphics in Kitty, WezTerm, iTerm2, Ghostty and foot

### Coding agent

- **Bring your own model** - Any OpenAI- or Anthropic-compatible endpoint: llama.cpp, Ollama, vLLM, omlx on your machine, or a hosted provider
- **You set how much it may do** - Approve every change, or let auto mode edit the project while a reviewer model judges the rest; `/undo` and checkpoints take edits back
- **Plan mode and subagents** - The agent settles open decisions with you before it writes a plan; subagents work in parallel
- **Tools** - Read, edit, shell, web search and fetch, `recall` over earlier sessions, git history and project files, the debugger, and MCP servers
- **Other agents in the same panel** - Claude Code, Codex and Gemini CLI over the Agent Client Protocol
- **Extend it in files** - Skills, prompt templates, command scripts, hooks and project instructions
- **Headless** - `termide --prompt "..." --output json` runs the same agent in scripts and CI

### Files and data

- **Dual-pane file manager** - Tree with nested git status, glob and regex search, batch operations; zip, tar and ISO archives open like folders and `P` packs the selection; files copy and paste to and from other apps through the system clipboard
- **Remote filesystems** - SFTP, FTP, FTPS, SMB and NFSv3 in pure Rust, with copying between local and remote panels
- **Background operations** - Copy, move, upload and download with progress, pause, resume and cancel
- **Database viewer** - SQLite, PostgreSQL and MySQL from a bookmark URL: server-side sort, per-column filters, cell editing, rows as TSV, JSON or INSERT
- **CSV and TSV tables** - Delimited files as a sortable table with the delimiter and header guessed; read from disk in windows, so a file of any size opens at once
- **Password vault** - Passwords of remote hosts, databases and git, SSH key passphrases and agent API keys in an encrypted vault under a master password
- **Bookmarks and directory switcher** - Saved locations and quick switching with `Ctrl+\`

### Servers and ops

- **Detached instances** - `termide --detached` keeps editors, shells and jobs running after the terminal closes; `--attach` brings them back at any size (Unix)
- **Integrated terminal** - Full PTY with VT100 escape sequences and mouse tracking
- **Resource monitor** - CPU, RAM, network and disk in the menu and status bars; a click shows top processes and listening ports
- **Your `$EDITOR`** - `EDITOR=termide` for `git commit`, `crontab -e` and `visudo`
- **One static binary** - Linux x86_64 and ARM64 (glibc or musl), macOS, native Windows and Android Termux

### Workspace

- **Git** - Status, log with a coloured commit graph, diff, staging, stash, blame, branches and their worktrees
- **Projects** - Panel layouts restored per project; projects you switch away from keep running in the background, as buttons in the menu bar; the last run's set reopens at launch around the directory you start in
- **Multi-panel layout** - Stacked panel groups with adjustable heights, a fullscreen toggle (`Alt+F11`) and auto-stacking in narrow terminals
- **Custom commands** - Global or per-project commands with hotkeys, parameter forms and terminal, background or report modes
- **Plugins** - Programs in the global plugins directory, run beside each open project over JSON-RPC: they hear files opened and saved, add commands, status bar items and agent tools; each project switches them within the mode you set
- **Safe with any repository** - A project's files can tighten things, never name what termide runs: its MCP servers, hooks and commands wait for your approval, and its config cannot pick programs, send keys elsewhere or loosen the agent
- **Command palette and Open prompt** - `Ctrl+P` runs any command by fuzzy name; `Ctrl+G` opens a file, a folder or a URL with path suggestions
- **Settings** - A full-screen settings modal (`Alt+P`) with in-place keybinding capture

### Look and feel

- **44 built-in themes** - Dark, light, retro and cinematic; write your own in TOML
- **15 UI languages** - Bengali, Chinese, English, French, German, Hindi, Indonesian, Japanese, Korean, Portuguese, Russian, Spanish, Thai, Turkish, Vietnamese
- **Keyboard and mouse** - Full mouse support; hotkeys work on a Cyrillic layout; `O` or `Alt+Enter` opens a file in its system application

## FAQ

**Do I have to use the AI agent?** No. No provider or model is set by default, so the agent does nothing and sends nothing until you configure one. Everything else works without it.

**Does Termide phone home?** No telemetry, no account and no update checks. It goes online only when you ask: a remote location, a web page, `git push` or `pull`, or a model for the agent.

**Does it replace tmux?** For keeping work alive over SSH, yes: `termide --detached` keeps the whole workspace running and `--attach` brings it back. It does not manage arbitrary sessions and windows the way tmux does, and runs fine inside tmux.

**Which terminals does it need?** Any modern terminal with true colour. Images are drawn natively in Kitty, WezTerm, iTerm2, Ghostty and foot; `Alt` hotkeys on macOS work in terminals with the Kitty keyboard protocol.

**Does it run on Windows?** Yes, natively through ConPTY in Windows Terminal, or in WSL. Detached instances are Unix-only.

## Installation

Linux and macOS — the script detects your system and offers the methods that fit it (package, Homebrew, binary, Nix or Cargo):

```bash
curl -fsSL https://raw.githubusercontent.com/termide/termide/main/install.sh | sh
```

Or with a package manager:

```bash
brew tap termide/termide && brew install termide   # macOS / Linux
yay -S termide-bin                                 # Arch Linux (AUR)
nix run github:termide/termide#termide-bin         # Nix, without installing
winget install Termide.Termide                     # Windows
```

On a server, copy the [static musl binary](#portable-static-binary) and run it — nothing else needs installing.

**Supported Platforms:** Linux (x86_64, ARM64), macOS (Intel, Apple Silicon), Windows (x86_64)

### Choose Your Installation Method

<details>
<summary><b>📦 Pre-built Binaries</b></summary>

Download the latest release for your platform from [GitHub Releases](https://github.com/termide/termide/releases):

```bash
# Linux x86_64 (also works in WSL)
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-unknown-linux-gnu.tar.gz
tar xzf termide-0.54.0-x86_64-unknown-linux-gnu.tar.gz
./termide

# Linux x86_64 (static musl — Alpine, distroless containers, any glibc-free system)
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-unknown-linux-musl.tar.gz
tar xzf termide-0.54.0-x86_64-unknown-linux-musl.tar.gz
./termide

# macOS Intel (x86_64)
curl -LO https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-apple-darwin.tar.gz
tar xzf termide-0.54.0-x86_64-apple-darwin.tar.gz
./termide

# macOS Apple Silicon (ARM64)
curl -LO https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-aarch64-apple-darwin.tar.gz
tar xzf termide-0.54.0-aarch64-apple-darwin.tar.gz
./termide

# Linux ARM64 (Raspberry Pi, ARM servers)
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-aarch64-unknown-linux-gnu.tar.gz
tar xzf termide-0.54.0-aarch64-unknown-linux-gnu.tar.gz
./termide

# Linux ARM64 (static musl — Android/Termux, Alpine ARM, any glibc-free ARM64)
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-aarch64-unknown-linux-musl.tar.gz
tar xzf termide-0.54.0-aarch64-unknown-linux-musl.tar.gz
./termide

# Windows x86_64 (one-line installer, or download .zip from Releases)
irm https://raw.githubusercontent.com/termide/termide/main/install.ps1 | iex
```

</details>

<details>
<summary><b>🪟 Windows</b></summary>

Termide runs natively on Windows 10+ via ConPTY. Use **Windows Terminal** for
the best experience.

**WinGet:**

```powershell
winget install Termide.Termide
```

**One-line installer** (PowerShell 5.1+, no admin rights needed):

```powershell
irm https://raw.githubusercontent.com/termide/termide/main/install.ps1 | iex
```

Installs to `%LOCALAPPDATA%\Programs\termide` and adds it to PATH.
On ARM64 Windows 11, the x64 build runs under emulation.

**Manual:** download `termide-0.54.0-x86_64-pc-windows-msvc.zip` from [GitHub Releases](https://github.com/termide/termide/releases), extract and run `termide.exe`.

Windows binaries are not signed yet: signing through SignPath Foundation is being set up, and the notes of each release say whether its binaries are signed. See the [Code signing policy](doc/en/code-signing.md).

Configuration, project layouts and logs live under `%APPDATA%\termide\`.

Alternatively, in **WSL/WSL2** use the Linux x86_64 build as on any Linux.

</details>

<details>
<summary><b>🐧 Debian/Ubuntu (.deb)</b></summary>

Download and install the `.deb` package from [GitHub Releases](https://github.com/termide/termide/releases):

```bash
# x86_64 only (ARM64 use tar.gz above)
wget https://github.com/termide/termide/releases/download/0.54.0/termide_0.54.0-1_amd64.deb
sudo apt install ./termide_0.54.0-1_amd64.deb
```

</details>

<details>
<summary><b>🎩 Fedora/RHEL/CentOS (.rpm)</b></summary>

Download and install the `.rpm` package from [GitHub Releases](https://github.com/termide/termide/releases):

```bash
# x86_64 only (ARM64 use tar.gz above)
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-1.x86_64.rpm
sudo rpm -i termide-0.54.0-1.x86_64.rpm
```

</details>

<details>
<summary><b>🐧 Arch Linux (AUR)</b></summary>

Install from the AUR using your favorite AUR helper:

```bash
# Build from source
yay -S termide

# Or install pre-built binary
yay -S termide-bin
```

Or manually:

```bash
git clone https://aur.archlinux.org/termide.git
cd termide
makepkg -si
```

</details>

<details>
<summary><b>🍺 Homebrew (macOS/Linux)</b></summary>

Install via Homebrew tap:

```bash
brew tap termide/termide
brew install termide
```

</details>

<details>
<summary><b>❄️ NixOS/Nix (Flakes)</b></summary>

Install using Nix flakes:

```bash
# Run without installing
nix run github:termide/termide#termide-bin

# Install to user profile
nix profile install github:termide/termide#termide-bin

# Or build the current main from source (takes long)
nix profile install github:termide/termide

# Or add to NixOS configuration.nix
{
  nixpkgs.overlays = [
    (import (builtins.fetchTarball "https://github.com/termide/termide/archive/main.tar.gz")).overlays.default
  ];
  environment.systemPackages = [ pkgs.termide-bin ];
}
```

</details>

<details>
<summary><b>🤖 Android (Termux)</b></summary>

Inside [Termux](https://termux.dev), use the **static ARM64 musl** build (the
glibc `aarch64-unknown-linux-gnu` build won't run on Android's Bionic libc):

```bash
pkg install git openssh   # tools termide shells out to (plus any LSP servers)
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-aarch64-unknown-linux-musl.tar.gz
tar xzf termide-0.54.0-aarch64-unknown-linux-musl.tar.gz
./termide
```

Notes: the system clipboard isn't available on Android (no X11/Wayland), and the
resource monitor may show partial data due to Android's restricted `/proc`. The
editor, file manager, git, and the integrated terminal work normally.

</details>

<details>
<summary><b>🔨 Build from Source (Cargo)</b></summary>

Build from source using Cargo:

```bash
# Clone the repository
git clone https://github.com/termide/termide.git
cd termide

# Build and run
cargo run --release
```

</details>

<details>
<summary><b>🔨 Build from Source (Nix)</b></summary>

Build from source using Nix (for development):

```bash
# Clone the repository
git clone https://github.com/termide/termide.git
cd termide

# Enter development environment (includes Rust toolchain and all dependencies)
nix develop

# Build the project
cargo build --release

# Run
./target/release/termide
```

</details>

<a id="portable-static-binary"></a>
<details>
<summary><b>📦 Portable static binary (Alpine / any Linux)</b></summary>

A fully static musl build is published with every release. It links
no shared libraries and runs on any Linux distribution, including
Alpine and minimal containers. SSH and TLS are Rust libraries
(rustls + russh + russh-sftp — no OpenSSL, no libssh2), and the little C
there is, such as SQLite, is compiled in, so this is
the same code, just compiled against musl.

The easiest way is to grab the pre-built tarball from the release:

```bash
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-unknown-linux-musl.tar.gz
tar xzf termide-0.54.0-x86_64-unknown-linux-musl.tar.gz
./termide

# Verify it's fully static — no shared libraries
ldd ./termide   # → "not a dynamic executable"
```

If you'd rather build it yourself (e.g. for a different musl variant),
the flake exposes the same recipe as a derivation:

```bash
nix build github:termide/termide#termide-static
./result/bin/termide
```

Either binary can be copied anywhere — into a container, a stripped
Alpine image, an embedded box — and it will work without needing
musl-dev or glibc installed.

</details>

## Command-Line Options

```
termide [OPTIONS] [FILE]...

Arguments:
  [FILE]...            File(s) or directories to open. With a path, Termide
                       starts in a clean view (no project layout restored or
                       saved). Text opens in the editor, so it works as
                       $EDITOR for git, crontab, visudo, etc.; images, SQLite
                       files, other binaries and directories open in their
                       viewer, the hex editor or a file manager.

Options:
  --log-level <LEVEL>  Set log level (trace, debug, info, warn, error)
  --no-lsp             Disable LSP language servers
  -r, --restore        Start in the last run's project instead of this directory
  --no-restore         Start with this directory's project alone this time
  --config <PATH>      Use this file in place of the global config.toml
  --diagnostics        Run pre-flight diagnostics and exit (no UI)
  -d, --detached       Start a detached instance that survives the terminal
                       closing, and attach to it (Unix only)
  --no-attach          With --detached: only start the instance, print its id
  --attach [<ID>]      Attach to a detached instance, most recent if omitted
  -f, --force          With --attach: take the instance over from a client
                       already attached to it, detaching that client
  --kill <ID>          End a detached instance with every shell and job in it
                       and exit; unsaved changes in it are kept for next time
  --list-instances     List detached instances and exit
  --completions <SHELL>
                       Print a completion script (bash, zsh, fish) and exit
  --install-completions [<SHELL>]
                       Install the completion script for $SHELL, or the named one
  --prompt <PROMPT>    Run one agent task without the UI, print the answer to
                       stdout and exit; `-` reads the prompt from stdin
  --recall <QUERY>     Search the project's earlier agent sessions, git
                       history and code as the agent's recall tool does,
                       print the results and exit; exits 1 when nothing is found
  --agent <NAME>       With --prompt: the agent definition to use
  --output <FORMAT>    With --prompt: text (default), json or stream-json;
                       with --recall: text or json
  -h, --help           Print help
  -V, --version        Print version
```

The options from `--detached` to `--install-completions` exist on Unix only.

Use as your editor:

```sh
export EDITOR=termide   # git commit, crontab -e, visudo, ...
```

## Usage

### Quick Start

After launching Termide, you'll see a width-adaptive layout:
- **Under 100 cols:** one File Manager panel
- **100–139 cols:** File Manager + a 40-column stack of a second File Manager and Git Status
- **140–199 cols:** File Manager + a 40-column File Manager + a 40-column stack of Git Status and Outline
- **200 cols and wider:** two File Managers sharing the width + a 40-column stack of Git Status and Outline
- Git Status appears only inside a git repository
- Menu bar at the top, status bar at the bottom

Stacked panels share a column with adjustable per-panel heights. `Alt+F11` toggles a "fullscreen current panel" preset (one panel takes the full column height, the rest collapse to their title row); `Alt+Shift+=` / `Alt+Shift+-` grow / shrink the focused panel by 1 line.

Use `Alt+←/→` to switch between panel groups, `Alt+↑/↓` to navigate within a group, `Alt+M` to open the menu.

### Documentation

For detailed documentation, see:
- **English**: [doc/en/README.md](doc/en/README.md)
- **Russian**: [doc/ru/README.md](doc/ru/README.md)
- **Chinese**: [doc/zh/README.md](doc/zh/README.md)

### Keyboard Shortcuts

All shortcuts are customizable in `config.toml` (see [Configuration](#configuration)). The essentials:

- **Navigate:** `Alt+M` menu · `Alt+H` help · `Alt+Q` quit · `Ctrl+P` command palette
- **Panels:** `Alt+←/→` and `Alt+↑/↓` move between/within groups · `Alt+K` panel action menu
- **Projects:** `Alt+1-9` switch to an open project · `Alt+\` project switcher · `Alt+N` new project
- **Open:** `Alt+F` Files · `Alt+T` Terminal · `Alt+E` Editor · `Alt+G` Git · `Alt+P` Settings
- **Files & viewers:** `F3` preview (markdown / diagram / hex / image) · `Ctrl+E` toggle preview ↔ source · `Ctrl+F` find · `Ctrl+R` reload from disk · `Ctrl+S` save

📖 Each panel's keys are on its page: [file manager](doc/en/file-manager.md), [editor](doc/en/editor.md), [terminal](doc/en/terminal.md), [git panels and window-wide keys](doc/en/ui.md), [markdown](doc/en/markdown.md) and [HTML](doc/en/html.md) viewers, [agent](doc/en/agent.md); remapping and terminal compatibility: [doc/en/keybindings.md](doc/en/keybindings.md).

## Configuration

Termide follows the [XDG Base Directory Specification](https://specifications.freedesktop.org/basedir-spec/basedir-spec-latest.html) for file organization.

**Configuration file location:**
- Linux/BSD: `~/.config/termide/config.toml` (or `$XDG_CONFIG_HOME/termide/config.toml`)
- macOS: `~/Library/Application Support/termide/config.toml`
- Windows: `%APPDATA%\termide\config.toml`

A project can override most of it in `<project>/.termide/config.toml`; what
termide starts, where it writes or sends a key, and the agent's permissions
stay global ([Settings Modal](doc/en/ui.md#settings-modal)). A setting
with a wrong type or value is ignored on its own and reported in the Journal;
the rest of the file still applies. Since the next save from Settings rewrites
the file without the ignored setting, the file as it was is first copied to
`config.toml.bak` next to it. `termide --diagnostics` lists the same problems.

**Project data location:**
- Linux/BSD: `~/.local/share/termide/projects/` (or `$XDG_DATA_HOME/termide/projects/`)
- macOS: `~/Library/Application Support/termide/projects/`
- Windows: `%APPDATA%\termide\projects\`

**Log file location:** each run writes its own `logs/<date>-<time>.log`
into the project's directory under the project data location above; logs older
than 24 hours are removed. `logging.file_path` replaces this with one fixed file.

**Bookmarks location:**
- Linux/BSD: `~/.config/termide/bookmarks.toml` (or `$XDG_CONFIG_HOME/termide/bookmarks.toml`)
- macOS: `~/Library/Application Support/termide/bookmarks.toml`
- Windows: `%APPDATA%\termide\bookmarks.toml`

### Example Configuration

```toml
[general]
theme = "windows-xp"
language = "auto"  # auto, bn, de, en, es, fr, hi, id, ja, ko, pt, ru, th, tr, vi, zh
vim_mode = false
bell_on_operation_complete = true
icon_mode = "auto"  # auto, emoji, unicode
always_detachable = false  # keep the instance alive across terminal closes (Unix)
restore_projects = true  # reopen the last run's projects at launch
resource_monitor_interval = 2000

[editor]
tab_size = 4
show_git_diff = true
word_wrap = true
auto_indent = true
auto_close_brackets = true

[file_manager]
extended_view_width = 50

[lsp]
enabled = true
auto_completion = true

[logging]
min_level = "info"
```

### Themes

44 built-in themes — dark, light, retro (Norton Commander, FAR Manager, Windows 95) and cinematic (Matrix, Pip-Boy) — switch from the menu or with `theme` in `config.toml`. The full list is in [Themes](doc/en/themes.md).

| | | |
|:---:|:---:|:---:|
| ![Windows XP](https://termide.github.io/assets/themes/windows-xp.png) | ![Dracula](https://termide.github.io/assets/themes/dracula.png) | ![Ayu Light](https://termide.github.io/assets/themes/ayu-light.png) |
| Windows XP (default) | Dracula | Ayu Light |
| ![Monokai](https://termide.github.io/assets/themes/monokai.png) | ![Nord](https://termide.github.io/assets/themes/nord.png) | ![Material Lighter](https://termide.github.io/assets/themes/material-lighter.png) |
| Monokai | Nord | Material Lighter |

### Custom Themes

You can create custom themes by placing TOML files in the themes directory:
- Linux: `~/.config/termide/themes/`
- macOS: `~/Library/Application Support/termide/themes/`
- Windows: `%APPDATA%\termide\themes\`

User themes take priority over built-in themes with the same name. See `crates/theme/themes/` directory in the repository for theme file format examples.

### Custom Commands

Shell commands you run often go into `commands.toml` — the global one in the
configuration directory, or `<project>/.termide/commands.toml` for a project —
and appear in the **Commands** menu:

```toml
[test]
name = "Run tests"
command = "cargo nextest run"
group = "cargo"
key = "Ctrl+Shift+T"

[clippy]
command = "cargo clippy --workspace -- -D warnings"
mode = "report"  # terminal (default), background, or report
```

`Commands → Add command...` creates one through a form. See
[Custom Commands](doc/en/actions.md) for modes, parameters and hotkeys.
A command from a project's file runs once you have seen what it runs.

### Plugins

A plugin is a directory in `plugins/` beside the global `config.toml`, with a
`plugin.toml` naming the program termide runs beside each open project:

```toml
# plugins/save-count/plugin.toml
command = "./run.py"
```

The global `config.toml` sets each plugin's mode — `on` (the default),
`opt-in` or `off` — and a project's `.termide/config.toml` may only switch it
within that mode (`[plugins.<name>] enabled = true | false`). The protocol,
JSON-RPC on the plugin's stdin and stdout, is in [Plugins](doc/en/plugins.md).

## Development

The codebase is a Cargo workspace of modular crates; `rust-toolchain.toml` pins the toolchain. Building, testing, the Nix shell and the pre-commit hook are in the **[Developer Guide](doc/en/developer-guide.md)**; the crate layout, panel system and event flow in **[Architecture](doc/en/architecture.md)**.

## Community

- **[Telegram channel — @termide_news](https://t.me/termide_news)** — news and release announcements
- **[Telegram group — @termide_talks](https://t.me/termide_talks)** — chat with users and developers
- **[GitHub Discussions](https://github.com/termide/termide/discussions)** — questions, ideas and show-and-tell
- **[GitHub Issues](https://github.com/termide/termide/issues)** — bug reports and feature requests

## Contributing

Issues and pull requests are welcome. Run `git config core.hooksPath .githooks` once per clone: the pre-commit hook runs the same `fmt`, `clippy` and test checks as CI.

## License

This project is licensed under the MIT License.

## Acknowledgments

Built with:
- [ratatui](https://github.com/ratatui/ratatui) - Terminal UI framework
- [crossterm](https://github.com/crossterm-rs/crossterm) - Cross-platform terminal manipulation
- [portable-pty](https://github.com/wez/wezterm/tree/main/pty) - PTY implementation
- [tree-sitter](https://github.com/tree-sitter/tree-sitter) - Syntax highlighting
- [ropey](https://github.com/cessen/ropey) - Text buffer
- [sysinfo](https://github.com/GuillaumeGomez/sysinfo) - System resource monitoring
- [russh](https://github.com/Eugeny/russh) and [russh-sftp](https://github.com/AspectUnk/russh-sftp) - SSH and SFTP in pure Rust
- [suppaftp](https://github.com/veeso/suppaftp) - FTP / FTPS
- [rustls](https://github.com/rustls/rustls) - TLS without OpenSSL
- [SQLx](https://github.com/launchbadge/sqlx) - SQLite, PostgreSQL and MySQL access
- [RustCrypto](https://github.com/RustCrypto) - Argon2 and XChaCha20-Poly1305 for the password vault
- [x25519-dalek](https://github.com/dalek-cryptography/curve25519-dalek) - X25519 key exchange for the password vault
- [nucleo](https://github.com/helix-editor/nucleo) - Fuzzy matching
- [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark) and [html5ever](https://github.com/servo/html5ever) - Markdown and HTML parsing
