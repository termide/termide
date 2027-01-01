# 安装指南

本指南介绍在您的系统上安装 Termide 的不同方法。

## 快速安装（Linux/macOS）

该脚本会检测您的系统并提供适合的安装方式：二进制文件、`.deb` 或 `.rpm` 软件包、Homebrew、Nix 或 Cargo。

```bash
curl -fsSL https://raw.githubusercontent.com/termide/termide/main/install.sh | sh
```

当系统的 glibc 低于 2.34 时，它会改用静态 musl 构建；每个下载都会与发布中旁边的 `.sha256` 文件核对，缺少该文件或不匹配时不安装任何内容。只有在安装目录需要时才使用 `sudo`。可通过环境变量改变其行为：

- `TERMIDE_VERSION` — 安装指定版本而不是最新版本。二进制文件、软件包、Nix 和 Cargo 都遵循它；Homebrew 始终安装 tap 中的当前版本。
- `TERMIDE_INSTALL_DIR` — 将二进制文件安装到 `/usr/local/bin`（Termux 下为 `$PREFIX/bin`）以外的位置。

## 下载预编译二进制文件（推荐）

最简单的入门方式是下载适合您平台的预编译二进制文件。

### 第 1 步：下载

访问 [GitHub Releases](https://github.com/termide/termide/releases) 页面，下载适合您平台的最新版本：

**Linux x86_64**（也适用于 WSL/WSL2；需要 glibc 2.34 或更新版本——RHEL 9、Debian 12、Ubuntu 22.04 及以后；更旧的系统请使用静态 musl 构建）：
```bash
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-unknown-linux-gnu.tar.gz
```

**Linux x86_64 — 静态 musl**（Alpine、distroless 容器、任何没有 glibc
的系统）：
```bash
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-unknown-linux-musl.tar.gz
```

**Linux ARM64**（树莓派、ARM 服务器）：
```bash
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-aarch64-unknown-linux-gnu.tar.gz
```

**Linux ARM64 — 静态 musl**（Android/Termux、Alpine ARM、任何无 glibc 的 ARM64 系统）：
```bash
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-aarch64-unknown-linux-musl.tar.gz
```

**macOS Intel (x86_64)**：
```bash
curl -LO https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-apple-darwin.tar.gz
```

**macOS Apple Silicon (M1/M2/M3)**：
```bash
curl -LO https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-aarch64-apple-darwin.tar.gz
```

### 第 2 步：解压

```bash
tar xzf termide-*.tar.gz
```

### 第 3 步：运行

```bash
./termide
```

### 第 4 步：全局安装（可选）

要将 Termide 安装到系统中，请将二进制文件移动到 PATH 中的目录：

```bash
# Linux
sudo mv termide /usr/local/bin/

# macOS
sudo mv termide /usr/local/bin/
```

现在您可以在终端的任何位置运行 `termide`。

## 便携静态二进制文件（Alpine / 容器）

每个版本都会发布完全静态的 **musl** 构建：它不链接任何共享库，可在任意 Linux
发行版上运行，包括 Alpine 和精简容器。SSH 和 TLS 使用 Rust 库（rustls + russh +
russh-sftp —— 无 OpenSSL、无 libssh2），少量 C 代码（如 SQLite）已编译在内，因此这与普通构建是相同的代码，只是针对
musl 编译。

```bash
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-unknown-linux-musl.tar.gz
tar xzf termide-0.54.0-x86_64-unknown-linux-musl.tar.gz
./termide

# 验证完全静态 —— 无共享库
ldd ./termide   # → "not a dynamic executable"
```

如需自行构建，flake 暴露了相同的派生；它针对运行所在机器的架构（x86_64 或 ARM64）构建：

```bash
nix build github:termide/termide#termide-static
./result/bin/termide
```

该二进制文件可拷贝到容器或精简的 Alpine 镜像中，无需安装 `musl-dev` 或 `glibc`
即可运行。（ARM64 musl 构建也是 [Android / Termux](#android-termux) 所使用的。）

## 通过包管理器安装

与 gnu 构建一样，这些软件包需要 glibc 2.34 或更新版本；发布中每个包旁边都有对应的 `.sha256` 文件。

### Debian/Ubuntu (.deb)

```bash
wget https://github.com/termide/termide/releases/download/0.54.0/termide_0.54.0-1_amd64.deb
sudo apt install ./termide_0.54.0-1_amd64.deb
```

### Fedora/RHEL/CentOS (.rpm)

```bash
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-1.x86_64.rpm
sudo rpm -i termide-0.54.0-1.x86_64.rpm
```

### Arch Linux (AUR)

```bash
# 从源码构建
yay -S termide

# 或安装预编译二进制文件
yay -S termide-bin
```

### Homebrew (macOS/Linux)

```bash
brew tap termide/termide
brew install termide
```

### NixOS/Nix (Flakes)

```bash
# 无需安装直接运行
nix run github:termide/termide#termide-bin

# 安装到用户配置文件
nix profile install github:termide/termide#termide-bin

# 或从源码构建当前 main（耗时较长）
nix profile install github:termide/termide
```

`termide-bin` 是最新发布版的二进制文件：Linux 上为静态 musl 构建，macOS 上为常规构建，无需编译。

## 从源码构建

### 前置条件

- **Rust**：`rust-toolchain.toml` 中固定的版本
- **Git**

### 使用 Cargo

```bash
# 克隆仓库
git clone https://github.com/termide/termide.git
cd termide

# 以 release 模式构建
cargo build --release

# 二进制文件位于 target/release/termide
./target/release/termide

# 可选：安装到 ~/.cargo/bin
cargo install --path .

# 或者无需克隆，直接从仓库安装：
CFLAGS=-fno-strict-aliasing cargo install --git https://github.com/termide/termide --locked
```

`CFLAGS` 传入仓库 `.cargo/config.toml` 为语法高亮语法设置的 C 编译标志；
从 git 安装时 cargo 不读取该文件。缺少它，GCC 会把某些语法的扫描器编译成
向已释放内存写入的代码。

> **注意：** Termide **未**发布到 crates.io。`cargo install termide` 会拉取一个
> 过时且不相关的早期版本——请始终从源码构建（上面的克隆方式）或使用
> `cargo install --git …`。

### 使用 Nix（配合 Flakes）

```bash
# 克隆仓库
git clone https://github.com/termide/termide.git
cd termide

# 进入开发 shell
nix develop

# 使用 cargo 构建
cargo build --release

# 或直接使用 Nix 构建
nix build
```

## Shell 补全

`termide --completions <shell>` 会为 bash、zsh 或 fish 打印补全脚本。加载后，它可以
补全 `--` 选项、`--log-level` 和 `--completions` 接受的值、`--config` 之后的路径，
以及——在有多个可分离实例的服务器上最实用的部分——`--attach` 之后的实例 ID，这些
ID 在按下 Tab 的那一刻从 `termide --list-instances` 读取。

最快的方式是让 termide 自行放置文件：

```bash
termide --install-completions          # 用于 $SHELL 中的 shell
termide --install-completions fish     # 或指定一个
```

bash 和 fish 会自行扫描每用户目录——`~/.local/share/bash-completion/completions/`
（需安装 `bash-completion` 包）和 `~/.config/fish/completions/`——因此对它们而言这
就是全部安装步骤。zsh 没有这样的目录：脚本会写入 `~/.zfunc/_termide`，termide 会
打印需要在 `compinit` 之前加入 `~/.zshrc`（或加入 `~/.zshenv`）的那一行。如果这些
文件中没有任何地方运行 `compinit`，它也会指出：那是 zsh 中开启补全的开关，没有它
任何命令都不会补全。termide 从不自行编辑 rc 文件。

```zsh
fpath=(~/.zfunc $fpath)
```

脚本也可以打印出来手动放置，dotfiles 仓库或没有 `bash-completion` 的 shell 需要
这样做：

```bash
# bash：写入 ~/.bashrc
eval "$(termide --completions bash)"

# zsh：放入 $fpath 中的某个目录，然后 compinit
termide --completions zsh > ~/.zfunc/_termide

# fish
termide --completions fish > ~/.config/fish/completions/termide.fish
```

同样的三个文件也位于仓库的 `completions/` 目录和发布 tarball 中。`.deb`、`.rpm`、
AUR 和 Nix 包会将它们安装到系统范围，因此使用包安装时无需在 shell rc 文件中添加任何
内容。

## 平台特定说明

### Linux

预编译二进制文件无需额外依赖。

从源码构建时，可能需要安装开发包：
```bash
# Debian/Ubuntu
sudo apt-get install build-essential

# Fedora/RHEL
sudo dnf install gcc
```

### macOS

首次运行时，macOS 可能会因为应用程序未签名而阻止运行。要允许运行：
1. 右键点击 `termide` 并选择"打开"
2. 在安全对话框中点击"打开"

或者，移除隔离属性：
```bash
xattr -d com.apple.quarantine termide
```

### Windows（原生）

Termide 通过 ConPTY 在 Windows 10+ 上原生运行。建议使用 Windows Terminal 以获得最佳体验。

**WinGet：**

```powershell
winget install Termide.Termide     # 安装
winget upgrade Termide.Termide     # 更新
winget uninstall Termide.Termide   # 卸载
```

新版本发布后，需经 Microsoft 接受才会出现在 WinGet 中，因此会稍有延迟。如果之前用下面的一行安装脚本装过 Termide，请先[卸载那个副本](#windows原生)，否则两者都会在 PATH 中。

**一行安装**（PowerShell 5.1+，无需管理员权限）：

```powershell
irm https://raw.githubusercontent.com/termide/termide/main/install.ps1 | iex
```

脚本下载最新版本，安装到 `%LOCALAPPDATA%\Programs\termide` 并添加到用户 PATH。可通过环境变量配置：

- `TERMIDE_VERSION` — 安装指定版本而非最新版。
- `TERMIDE_INSTALL_DIR` — 安装到其他位置。

在 ARM64 Windows 11 上安装 x64 版本，通过模拟运行。ARM64 Windows 10 不支持（无 x64 模拟）。

安装程序会按发布中与压缩包一同发布的 `.sha256` 文件验证下载内容；该文件缺失或不匹配时不安装任何内容。

**手动安装：**

1. 从 [GitHub Releases](https://github.com/termide/termide/releases) 下载 `.zip` 压缩包：
   - `termide-VERSION-x86_64-pc-windows-msvc.zip`
2. 解压压缩包
3. 在 Windows Terminal 中运行 `termide.exe`

**配置路径：**
- 配置文件: `%APPDATA%\termide\config.toml`
- 项目数据: `%APPDATA%\termide\projects\`
- 日志文件: `%APPDATA%\termide\projects\<名称>-<哈希>\logs\*.log`

**卸载：**

通过 WinGet 安装的 Termide 用 `winget uninstall Termide.Termide` 卸载。
要删除一行安装脚本安装的 Termide 并将其从 PATH 中移除，请在 PowerShell 中运行以下命令；如果安装时设置过
`TERMIDE_INSTALL_DIR`，请将其设为与安装时相同的值：

```powershell
# 安装位置
$dir = if ($env:TERMIDE_INSTALL_DIR) { $env:TERMIDE_INSTALL_DIR } else { "$env:LOCALAPPDATA\Programs\termide" }

# 删除二进制文件；目录中没有其他内容时一并删除目录
Remove-Item -Force "$dir\termide.exe"
if (-not (Get-ChildItem $dir)) { Remove-Item $dir }

# 从用户 PATH 中移除
$p = [Environment]::GetEnvironmentVariable('Path', 'User') -split ';' |
     Where-Object { $_ -and $_.TrimEnd('\') -ne $dir.TrimEnd('\') }
[Environment]::SetEnvironmentVariable('Path', ($p -join ';'), 'User')
```

配置和项目数据位于 `%APPDATA%\termide\` 下。如需彻底卸载，也请删除该目录：

```powershell
Remove-Item -Recurse -Force "$env:APPDATA\termide"
```

### Windows (WSL)

Termide 也可在 Windows Subsystem for Linux（WSL 和 WSL2）中运行：

1. 如果尚未安装，请先安装 WSL2
2. 在 WSL 中下载 Linux x86_64 二进制文件：
   ```bash
   wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-x86_64-unknown-linux-gnu.tar.gz
   tar xzf termide-0.54.0-x86_64-unknown-linux-gnu.tar.gz
   ./termide
   ```

### Android (Termux)

Termide 可在 [Termux](https://termux.dev) 中运行。请使用**静态 ARM64 musl**
构建 —— glibc 的 `aarch64-unknown-linux-gnu` 构建无法在 Android 的 Bionic libc 上运行：

```bash
pkg install git openssh   # termide 会调用的工具（以及所需的 LSP 服务器）
wget https://github.com/termide/termide/releases/download/0.54.0/termide-0.54.0-aarch64-unknown-linux-musl.tar.gz
tar xzf termide-0.54.0-aarch64-unknown-linux-musl.tar.gz
./termide
```

Android 上没有系统剪贴板（无 X11/Wayland），资源监视器可能因 `/proc` 受限而显示不完整；
编辑器、文件管理器、git 和内置终端均可正常使用。

## 验证安装

安装完成后，验证是否正常工作：

```bash
termide --version
```

## 下一步

- 阅读[用户界面指南](ui.md)了解应用程序布局
- 了解[文件管理器](file-manager.md)键盘快捷键
- 探索[终端](terminal.md)和[编辑器](editor.md)功能
- 使用[主题](themes.md)自定义您的体验
