# 终端

终端面板提供功能完整的终端模拟器，支持伪终端（PTY），确保与大多数控制台应用程序的兼容性，如 `bash`、`fish`、`htop` 和 `mc`。

## 主要功能

- **交互式 Shell**：启动系统默认 shell（`fish`、`zsh`、`bash` 等）执行命令
- **兼容性**：支持 `xterm-256color` 和大多数标准 ANSI 控制序列，确保正确显示颜色和文本样式
- **宽字符与组合字符**：CJK 文本、emoji 及 emoji 序列（肤色、ZWJ）占用宿主终端分配给它们的两列，组合重音附着在其前一个字符上而不占用单元格。变体选择符是否会加宽符号（`⏱️`）在启动时向宿主终端探测，因为各终端对此并不一致。全屏应用和 `pi` 这类编码代理能保持布局、擦除正确的行，并把光标放在预期位置
- **现代 TUI 兼容性**：响应常见的终端能力查询，并支持 `vim`、`neovim`、`yazi`、`htop`、`lazygit` 等应用程序协商使用的键盘/焦点上报
- **同步输出**：程序若用同步输出标记（`CSI ? 2026 h` … `l`）包裹一次重绘，该帧要等完整之后才显示，不会闪烁。从未闭合的更新——程序在一帧中途退出，或用 `cat` 打印了含有该标记的文件——在一秒后不再阻挡面板刷新
- **调整大小**：缩小面板高度时，先用掉光标下方的空行，之后顶部的行移入回滚历史，因此您正在输入的提示符始终可见。增大高度时，这些行会从回滚历史中取回，内容保持在底部；只有回滚历史用完后才在下方添加空行。全屏程序使用备用屏幕期间，回滚历史保持不变
- **回滚历史**：终端保留最近 10,000 行移出屏幕顶部的内容，每行只保留到最后一个可见字符。在 `[terminal]` 下设置 `scrollback_lines`（`Alt+P` → 终端）可增减行数，最多 1,000,000，`0` 表示不保留；修改后新打开的终端生效
- **进程管理**：关闭有运行中进程的终端面板时，应用程序会在终止进程前请求确认。关闭会像关闭终端窗口那样挂断 shell，因此它在后台启动的作业（`sleep 999 &`）也随之结束
- **响铃**：程序发出的响铃会传到您的终端（间隔不足 0.1 秒的多次响铃只响一次），未获得焦点的终端面板标题会以 🔔 代替其图标，直到您将其聚焦。在后台打开的项目中，响铃会在该项目的菜单栏按钮上和 `项目` 菜单中以 🔔 标记它
- **面板标题**：显示 `user@host/<directory> (<foreground command>)`。目录从运行中的 shell 读取，因此会跟随面板内的 `cd`；以固定命令启动的面板（例如 SSH 会话）则以该命令作为标题
- **实时工作目录**：面板向应用其余部分报告的目录同样跟随 shell 内的 `cd`——目录切换器、在"此处"打开新面板，以及 git 面板的仓库列表都使用您实际所在的目录。Windows 上请参阅 [Windows 上的工作目录](#windows-上的工作目录)
- **布局恢复**：恢复的终端会在 shell 最后所在的目录中打开，而不是面板最初创建时的目录。如果该目录已不存在，则使用最近的仍然存在的父目录

## 交互操作

| 快捷键 | 操作 |
|------------------------|--------------------------------------------|
| `Ctrl+\`               | 打开目录切换器                            |
| `Ctrl+F`               | 打开滚动缓冲区文本搜索（`less`、`vim` 等全屏程序则会收到该按键） |
| `Esc`                  | 发送给程序，shell 处于提示符时同样如此（vi 模式需要它）；用 `Alt+W` 关闭面板。程序结束后，`Esc` 关闭面板 |
| `Ctrl+C`               | **有选中内容时**复制到剪贴板；否则作为 `SIGINT` 发送给 shell |
| `Ctrl+V`               | 从剪贴板粘贴文本                           |
| `Shift+Enter`          | 插入换行（多行输入）                       |
| `Shift+PageUp`         | 向上滚动输出历史                           |
| `Shift+PageDown`       | 向下滚动输出历史                           |
| `Shift+Home`           | 转到输出历史的开头                         |
| `Shift+End`            | 转到当前行（历史末尾）                     |
| `Ctrl+Shift+Up`        | 上一条命令的提示符（见 [Shell 集成](#shell-集成)） |
| `Ctrl+Shift+Down`      | 下一条命令的提示符                         |

**键盘布局支持：**

Termide 支持西里尔文键盘布局的常用快捷键。使用俄语/西里尔文布局时，粘贴（`Ctrl+V`）无需切换到拉丁布局即可使用——按下同一物理按键上的西里尔字母会被自动识别。发送给程序的控制组合键同样如此：`Ctrl+С` 像 `Ctrl+C` 一样中断程序，`Ctrl+В` 像 `Ctrl+D` 一样发送文件结束符。

所有其他组合键直接传递给终端中运行的应用程序。

当终端内的应用程序请求现代键盘上报时，Termide 会从传统的 xterm 风格按键编码切换到协商的兼容模式。这有助于应用程序区分含义模糊的组合，例如 `Ctrl+I` 与 `Tab`、`Ctrl+M` 与 `Enter`，以及带修饰键的 `Esc`/`Backspace`。

**带修饰键的方向键与 Home/End** 按标准 xterm CSI 序列 `1;{mod}{final}`
进行编码（`{mod}` 是 xterm 修饰键参数：`2` = Shift、`3` = Alt、`5` = Ctrl、
`6` = Ctrl+Shift 等；`{final}` 为 `A`/`B`/`C`/`D`/`H`/`F`）。这样
`Ctrl+Left` / `Ctrl+Right` 在 bash/zsh readline 中触发 `backward-word` /
`forward-word`；`Shift+Home` / `Shift+End` 在支持的 shell 中选中到行
首/行尾。未带修饰的方向键保持原路径，包括 application-cursor-mode 切换
（`\x1bOA` 与 `\x1b[A`）。`Alt+Left` / `Alt+Right` 仍然被全局面板组切换
快捷键占用，不会转发给终端。

全局的 `Alt+F`（新建文件管理器）和 `Alt+B`（添加书签）同样先于终端被截获，因此
readline 的 `forward-word` 和 `backward-word` 请改用 `Ctrl+Right` / `Ctrl+Left`，
或在 `[general.keybindings]` 下重新绑定这些按键。`Alt+D` 用于脱离
[分离实例](detached-instances.md)；在分离实例之外它没有用途，会交给 shell，作为
readline 的 `kill-word`。

其他全局 `Alt+<字母>` 按键同样会被优先截获，其中包括 readline 的 `Alt+T`（交换单词）、
`Alt+C`（首字母大写）、`Alt+L`（转为小写）以及 `Alt+N` / `Alt+P`（历史搜索）；
在 `[general.keybindings]` 下重新绑定它们即可交给 shell。`Ctrl+P` 在 shell 提示符处
打开命令面板，此时用 `Up` 调出上一条命令；当全屏程序（vim、less、fzf）占用屏幕时，
该按键交给该程序。

如果 shell 没有为此类序列绑定功能，就会输出序列的最后一个字母：bash 5 和
zsh 对 `Shift+Up` 输出 `A`，对 `Shift+Left` 输出 `D`，以此类推。任何兼容
xterm 的终端都是如此。对于 bash，可在 `~/.inputrc` 中绑定这些按键，例如：

```
"\e[1;2A": previous-history
"\e[1;2B": next-history
"\e[1;2C": forward-char
"\e[1;2D": backward-char
```

## 文本搜索

按 `Ctrl+F` 打开停靠在面板底部的内嵌搜索栏（与编辑器、文件管理器一致），其上带
标题边框（`─ Search ─`）将其与上方网格隔开。搜索功能覆盖整个滚动缓冲区和可见屏幕：

- **实时预览**：输入时高亮显示匹配项；搜索栏显示匹配计数（例如"3/12"）
- **开关**：`[Aa]` 区分大小写、`[.*]` 正则表达式（点击，或将焦点移到按钮行后按
  `Enter` / `Space`）
- **导航**：`◄ Prev` / `Next ►` 按钮、`Enter` 或 `F3` / `Shift+F3` 在匹配项间
  跳转；视口自动滚动到当前匹配项
- **焦点**：`Tab` 在搜索栏与终端网格之间切换焦点，搜索栏打开时仍可滚动网格
- **刷新**：`Ctrl+R` 针对当前滚动缓冲区重新运行查询
- **关闭**：`Escape`

搜索快捷键默认为 `Ctrl+F`（而非 `Ctrl+Shift+F`），因为大多数宿主终端会拦截 `Ctrl+Shift+F` 用于自身搜索。全屏程序打开备用屏幕时，该按键交给程序（在 `less` 和 `vim` 中为向下翻页），因为搜索栏搜索的回滚历史并不是程序所显示的内容；在 shell 屏幕上，readline 的 `forward-char` 位于 `Right` 键。

## Shell 集成

终端启动 bash、zsh 和 fish 时，会让它们标记每个提示符和每条执行的命令（其他终端也使用的 `OSC 133` 转义序列）。它们照常读取你自己的启动文件——`~/.bashrc`；你的 `ZDOTDIR` 中 zsh 的 `.zshenv`、`.zprofile`、`.zshrc` 和 `.zlogin`；fish 的配置——你的其他设置都不会改变：只添加标记（fish 4 自己就会标记命令）。其他 shell 按原样启动，任何自己输出这些标记的 shell 也能获得同样的功能。有了标记：

- **`Ctrl+Shift+Up` / `Ctrl+Shift+Down`** 把视图顶行上方或下方那条命令的提示符滚动到顶部；越过最后一个提示符后回到实时屏幕。全屏程序占用备用屏幕时，按键交给该程序。对应 `[terminal.keybindings]` 下的 `prev_prompt` 和 `next_prompt`
- **失败的命令**（以非零退出码结束）会在面板左边框上沿其提示符和输出的行以主题的错误颜色标出
- 面板 `[≡]` 菜单中的 **复制命令输出** 复制最后一条命令的输出（不含提示符）；`[terminal.keybindings]` 下的 `copy_command_output` 默认没有按键
- **发送给代理** 和 `@term` 获取最后一条命令——见下文

没有标记的 shell（在终端内启动的、通过 SSH 连接的远程 shell）中的命令不会被标记，清屏时屏幕上的命令也随之被遗忘。在 `[terminal]` 下设置 `shell_integration = false`（`Alt+P` → 终端）即可关闭；修改后新打开的终端按原样启动 shell。

## 发送给代理

面板的 `[≡]` 菜单（`Alt+K`）提供 **发送给代理**：终端的选中内容；没有选中时是 shell 标记的最后一条命令——提示符行及其输出（最多最后 1,000 行），附带退出码或仍在运行的说明；没有标记时则是最后 200 行（屏幕和滚动缓冲区，去掉提示符下方的空行），会以 `[#1 终端 …，80 行]` 占位符进入你最近使用的代理面板（没有则新开一个）的输入框，并聚焦该面板。`[terminal.keybindings]` 下的 `send_to_agent` 默认没有按键。在代理一侧，`@term` 获取同样的文本；参见[代理](agent.md)页面。

## Shell 选择

您可以通过 **Windows > Terminal** 子菜单选择要启动的 shell。子菜单列出系统中检测到的所有 shell：

- **Linux/macOS**：来自 `/etc/shells` 的 shell，以及常见路径（`/usr/bin/fish`、`/usr/bin/zsh`、`/bin/bash`、`/bin/sh`）和 NixOS 特定路径
- **Windows**：Git Bash、PowerShell Core（`pwsh`）、Windows PowerShell、命令提示符（`cmd`）和 WSL 发行版

当前配置的默认 shell 以 **●** 标记。选择某个 shell 会打开一个使用该 shell 的新终端，并将其保存为未来终端的默认 shell。

也可以在 `config.toml` 中设置默认 shell：

```toml
[terminal]
default_shell = "/usr/bin/fish"
```

编码代理也在这个 shell 中运行命令（若它是 bash、zsh 或 fish），否则使用 bash。

### Windows 上的工作目录

Windows 没有让一个程序得知另一个程序工作目录的调用，因此终端通过以下两种方式之一获知 shell 的目录：

- **从 shell 进程获取**——命令提示符和 Git Bash 会保持其更新，因此 `cd`（包括 `D:` 或 `cd /d D:\work` 这样的驱动器切换）无需任何设置即可被跟随
- **由 shell 自己告知**——PowerShell 的 `Set-Location` 不会更新进程，因此 PowerShell 必须用 `OSC 9;9` 或 `OSC 7` 转义序列告知每个目录。Windows Terminal 要求同样的设置，所以已为它准备好的配置文件在这里同样可用。否则，请将以下内容添加到 `$PROFILE`：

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

使用 oh-my-posh 时，请改为在其配置中设置 `"pwd": "osc99"`。

当 shell 告知了目录时，以该告知为准，而非进程信息。

## 鼠标支持

- **文本选择**：在普通 shell/滚动缓冲区视图中，按住鼠标左键拖动以选择文本，然后用 `Ctrl+C` 复制。当终端内的应用程序（例如编辑器或代理）启用 xterm 鼠标跟踪时，鼠标归该应用程序所有（由它绘制自己的选区）；此时改用 `Alt+拖动` 进行 Termide 本地选择，再用 `Ctrl+C` 复制
- **双击**：选中光标下的单词；**三击**：选中整行
- **滚轮**：滚动终端输出历史，直到终端内的应用程序启用鼠标跟踪；此后滚轮事件会传递给该应用程序
- **Ctrl+悬停在 URL/路径上**：将其高亮——完整地，跨越它折行所占的各行——并复制到剪贴板。路径须实际存在才算数：绝对路径，或以 `./`、`../`、`~/` 开头；其后的 `:行:列` 不属于路径
- **Ctrl+点击 URL/路径**：在 termide 内跟随打开，与查看器中的链接一样（见 [HTML 预览](html.md)）：网页地址在内置查看器中，目录或服务器地址（`smb://`、`sftp://`、`ftps://`、`nfs://`）在文件管理器中，文件在 **打开…** 会打开它的位置
- **Ctrl+Alt+点击 URL/路径**：在外部打开——网页地址在浏览器中，文件在系统应用中
- **Ctrl+点击十六进制颜色**：显示颜色预览弹窗（如 `#ff0000`、`#abc`）——按住按钮时可见，松开时消失
- **应用交互**：如果控制台应用程序（如 `htop` 或 `mc`）启用了 xterm 鼠标跟踪，Termide 会在终端内容区域内优先将点击、拖动、移动和滚轮事件交给它

## 应用兼容性说明

- **键盘协商**：Termide 会响应现代 TUI 应用常用的键盘能力查询，并在应用请求时支持协商的 `CSI u` / `modifyOtherKeys` 兼容模式
- **焦点上报**：如果应用启用了 xterm 焦点事件（`?1004`），Termide 会将宿主终端的焦点获得/失去转发为 `CSI I` / `CSI O`
- **终端标识**：内部 PTY 保持常规的 `xterm-256color` 基线，通过运行时协商而非伪装成另一种终端来增加兼容性
