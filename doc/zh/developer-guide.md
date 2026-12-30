# 开发者指南

本指南面向希望参与 Termide 开发或了解其代码库的开发者。

## 开发环境搭建

### 前置条件

- **Rust**——版本固定在 `rust-toolchain.toml` 中；在检出目录里第一次执行
  `cargo` 命令时，rustup 会自动安装并选用该版本
- **Git** 版本控制
- **C 编译器**，用于编译 `build.rs` 构建的 tree-sitter 语法：Linux 上为 gcc 或
  clang，macOS 上为 Xcode 命令行工具（`xcode-select --install`），Windows 上为 MSVC
- **可选：** 启用 flakes 的 Nix，用于可重复构建

除此之外无需其他依赖：其余都来自各个 crate，包括 SQLite 和 `ring` 的 C 代码。FTPS 使用 rustls 与
内置的 webpki-roots 及系统证书存储，SFTP 使用 russh，因此无需安装 OpenSSL 或 libssh2——这也是完全静态的
musl 构建得以实现的原因。

### 获取源代码

```bash
git clone https://github.com/termide/termide.git
cd termide

# 启用随仓库版本化的 git 钩子（每个克隆一次）
git config core.hooksPath .githooks
```

### 构建

#### 使用 Cargo（标准方式）

```bash
# 开发构建
cargo build

# 带优化的发布构建
cargo build --release

# 以开发模式运行
cargo run

# 以发布模式运行
cargo run --release
```

#### 使用 Nix（可重复构建）

```bash
# 进入包含所有依赖的开发 shell
nix develop

# 使用 Nix 构建
nix build

# 运行检查
nix flake check
```

开发 shell 和 `nix build` 从 `rust-toolchain.toml` 读取编译器版本，与 rustup 和 CI 使用同一个
文件，因此 Nix 与非 Nix 检出使用相同的编译器构建。

#### 平台说明

CI 在 Linux 和 macOS 上运行 fmt / clippy / test 门禁；Windows 和交叉编译
目标在发布时构建。使用平台设施的代码需要为每个平台写一个分支——现有的例子有进程
自省（Linux 上的 `/proc`、macOS 上的 libproc、Windows 上的 ToolHelp 快照）、挂载表
（`/proc/mounts` 与 `getmntinfo`）以及键盘增强标志。

在 Linux 上，构建使用工具链默认的链接器：x86_64 上是 rust-lld，其他架构上是系统的
`ld`。链接本程序用 lld 约需一秒，用 [mold](https://github.com/rui314/mold) 只需一半，
而 GNU `ld` 需要六秒；若想让自己的构建使用 mold（或 `lld`），请安装它并在
`~/.cargo/config.toml` 中加入：

```toml
[target.aarch64-unknown-linux-gnu]   # 或 x86_64-unknown-linux-gnu
rustflags = ["-C", "link-arg=-fuse-ld=mold"]
```

### 运行测试

```bash
# 运行所有测试（根 crate 本身也是一个包：不加 --workspace 只运行它自己的测试）
cargo test --workspace

# 运行测试并显示输出
cargo test --workspace -- --nocapture

# 运行特定测试
cargo test --workspace test_name

# 更快，与 pre-commit 钩子和 CI 一样（cargo install cargo-nextest）
cargo nextest run --workspace
```

界面和代理的行为用 [`tools/tui-harness`](../../tools/tui-harness/README.md) 实地检查：它在 pty 中以无界面方式运行构建好的二进制文件，按场景脚本（按键、等待、对屏幕内容的检查）执行，使用一次性的 HOME、演示项目以及模拟模型或 ACP 代理。

```bash
cargo build
tools/tui-harness/run.sh           # 全部场景
tools/tui-harness/run.sh agent     # 其中一个
```

### 代码质量检查

```bash
# 运行 clippy 代码检查器（包含编译器检查，无需单独的 cargo check）
cargo clippy --workspace --all-targets -- -D warnings

# 格式化代码
cargo fmt --all

# 检查格式但不修改文件
cargo fmt --all -- --check

# 查找未使用的依赖声明（cargo install cargo-machete）
cargo machete
```

这些就是 pre-commit 钩子（`.githooks/pre-commit`，通过 `git config core.hooksPath .githooks` 启用）的检查项：文档标题和版本检查、fmt、machete、clippy 和测试。CI 还会运行 `cargo deny check` 和文档测试（`cargo test --workspace --doc`，nextest 会跳过它们）；钩子不运行这些。

## 项目结构

Termide 使用 Cargo workspace，采用模块化 crate 架构：

```
termide/
├── src/                       # 二进制入口
│   ├── completions.rs        # Shell 补全脚本（--completions）
│   ├── main.rs               # CLI 解析、应用初始化、终端设置
│   └── ui.rs                 # 顶层渲染桥接
├── crates/
│   ├── agent-acp/            # 通过 Agent Client Protocol（stdio）接入的外部智能体
│   ├── agent-core/           # 与提供商无关的智能体核心：消息、工具、智能体循环
│   ├── agent-hooks/          # 命令钩子：在工具调用时运行的外部程序
│   ├── agent-mcp/            # MCP 客户端（来自服务器的工具）及 termide 自身的 MCP 服务器
│   ├── agent-providers/      # 模型提供商（OpenAI 兼容的 chat completions）
│   ├── agent-recall/         # recall 工具：对代理会话、git 历史和代码的排序搜索
│   ├── agent-tools/          # 内置智能体工具：read、edit、write、shell
│   ├── agent-web/            # 网络工具：fetch 和 web_search，经 HTTP 或本地 Chrome
│   ├── app/                  # 应用编排器、事件处理、面板管理
│   ├── app-core/             # 核心应用 trait（LayoutController、PanelProvider）
│   ├── buffer/               # 文本缓冲区实现（基于 ropey）
│   ├── clipboard/            # 系统剪贴板集成
│   ├── config/               # 配置管理（TOML）
│   ├── core/                 # 核心 Panel trait 与共享类型
│   ├── db/                   # 数据库访问核心（SQLite、PostgreSQL、MySQL）
│   ├── debug/                # 断点与命令行调试器的启动
│   ├── detach/               # 可分离（守护进程化）实例托管
│   ├── fetch/                # 供查看器面板使用的最小化、受安全约束的 HTTP(S) GET
│   ├── file-ops/             # 文件操作队列（复制、移动、删除、上传、下载）
│   ├── fsutil/               # 编辑器、代理与项目存储共用的崩溃安全原子写入
│   ├── git/                  # Git 集成（状态、diff、日志）
│   ├── highlight/            # 语法高亮（tree-sitter）
│   ├── html/                 # HTML 到终端伪图形的渲染器
│   ├── html-markdown/        # HTML 转 Markdown（智能体 fetch、HTML 查看器导出）
│   ├── http/                 # 共享的 HTTP 客户端设置（内置与系统 TLS 根证书）
│   ├── i18n/                 # 国际化（15 种语言）
│   ├── keyboard/             # 键盘处理与布局转换
│   ├── layout/               # 面板组、分屏布局、全屏预设
│   ├── logger/               # 日志系统
│   ├── lsp/                  # Language Server Protocol 客户端
│   ├── mermaid/              # Mermaid 解析与文本伪图形布局
│   ├── modal/                # 模态对话框系统
│   ├── panel-agent/          # 编程智能体面板（对话记录、输入、权限提示）
│   ├── panel-binary/         # 二进制文件查看/编辑面板（hex/ASCII）
│   ├── panel-csv/            # CSV/TSV 表格查看面板
│   ├── panel-db/             # 数据库查看面板
│   ├── panel-debug/          # 调试会话面板（DAP 调用栈、变量、输出）
│   ├── panel-diagnostics/    # LSP 诊断面板
│   ├── panel-editor/         # 文本编辑器面板
│   ├── panel-file-manager/   # 文件管理器面板
│   ├── panel-git-diff/       # Git diff 查看面板
│   ├── panel-git-log/        # Git 日志面板
│   ├── panel-git-status/     # Git 状态面板
│   ├── panel-html/           # 渲染后的 HTML 预览面板
│   ├── panel-image/          # 图片查看面板（原生图形）
│   ├── panel-markdown/       # 渲染后的 Markdown 预览面板
│   ├── panel-mermaid/        # Mermaid 图表查看面板（实验性）
│   ├── panel-misc/           # 日志（Journal）与引用面板
│   ├── panel-operations/     # 后台操作面板
│   ├── panel-outline/        # 大纲面板
│   ├── panel-plugin-list/    # 以行列表形式绘制、带操作的插件面板
│   ├── panel-terminal/       # 终端模拟器面板（PTY）
│   ├── plugin-perforce/      # 内置 Perforce 插件（`termide --plugin perforce`）
│   ├── plugins/              # 插件：清单、JSON-RPC 与进程宿主
│   ├── project/              # 已保存的项目布局
│   ├── richtext/             # 富文本布局引擎（样式片段转为自动换行的行）
│   ├── secrets/              # 以主密码加密的凭据库
│   ├── state/                # 应用状态（batch、layout、operations、ui）
│   ├── system-monitor/       # CPU/RAM/磁盘监控
│   ├── theme/                # 主题系统与 44 个内置主题
│   ├── ui/                   # UI 组件与路径格式化
│   ├── ui-render/            # UI 渲染（菜单、状态栏、面板）
│   ├── unicode-width-fix/    # 修补版 unicode-width（东亚字符宽度修正）
│   ├── vfs/                  # 虚拟文件系统（SFTP、FTP、FTPS、SMB、NFS）
│   ├── viewer/               # HTML 与 Markdown 面板共用的查看器核心
│   ├── walk/                 # 遵循 .gitignore 的项目树遍历
│   └── watcher/              # 文件系统与 git 监视器
├── doc/                       # 文档
│   ├── en/                   # 英文文档
│   ├── ru/                   # 俄文文档
│   └── zh/                   # 中文文档
├── packaging/                 # AUR PKGBUILD、Nix 包、crates.io 重定向占位包
└── flake.nix                  # Nix flake（软件包、开发 shell）
```

## 关键组件

### 1. LayoutManager (`crates/layout/src/`)

持有整个窗口的拆分布局状态：
- 水平排列 `Vec<PanelGroup>`（每个组是一列）
- 组之间的焦点导航（Alt+Left/Right）
- 在相邻组之间智能堆叠/拆分面板（Alt+Backspace、F11）
- 终端尺寸变化时按比例重新分配宽度
- 通过 `setup_default_layout()` 实现宽度自适应默认布局

### 2. PanelGroup (`crates/layout/src/panel_group.rs`)

由若干面板组成的列，每个面板高度可调：
- `expanded_index: usize` — 聚焦面板（活动边框 + 全屏预设激活时被放大的那个）
- `width: Option<u16>` — 列宽（None = 自动分配）
- `split_heights: Option<Vec<u16>>` — 缓存的每面板高度，终端尺寸变化时按比例重缩放
- `fullscreen_cache: Option<Vec<u16>>` — `Alt+F11` 关闭全屏预设时恢复的高度
- `next_panel`/`prev_panel`/`set_expanded` 移动焦点；预设激活时重新应用预设
- `grow_focused`/`shrink_focused` 以 1 行为步长调整聚焦面板的高度，向相邻面板级联回填
- `resize_panel_divider` 把增量应用到给定面板上方的分隔线（鼠标拖动处理器使用）

### 3. Panel Trait (`crates/core/src/panel.rs`)

所有面板实现此 trait：
```rust
pub trait Panel: Any {
    fn name(&self) -> &'static str;
    fn title(&self) -> String;
    fn render(&mut self, area: Rect, buf: &mut Buffer, ctx: &RenderContext);
    fn handle_key(&mut self, chord: KeyChord) -> Vec<PanelEvent>;
    fn handle_mouse(&mut self, event: MouseEvent, panel_area: Rect) -> Vec<PanelEvent> { vec![] }
    fn tick(&mut self) -> Vec<PanelEvent> { vec![] }
    // ... 其他方法
}
```

### 4. 事件处理 (`crates/app/src/app/`)

**流程：**
1. `EventHandler` 轮询终端事件
2. 事件分发到相应的处理器：
   - `key_handler.rs` 处理键盘
   - `mouse_handler.rs` 处理鼠标
   - `modal_handler.rs` 处理模态框
3. 处理器更新 `LayoutManager` 和面板状态
4. 在下一帧重新渲染 UI

### 5. 状态管理 (`crates/state/src/`)

拆分为模块：`ai_section.rs`、`batch.rs`、`operations.rs`、`pending_action.rs`、`ui.rs`。

`AppState` 包含：
- 主题配置
- 终端尺寸
- 文件系统监视器
- 批量操作状态
- 模态框状态
- UI 状态（菜单、子菜单、拖拽）

### 6. 国际化 (`crates/i18n/`)

支持 15 种语言（en、ru、de、es、fr、pt、ja、ko、zh、bn、hi、id、th、tr、vi）；词典为 `crates/i18n/i18n/*.toml` 中的 TOML 文件。`Translation` trait 及其实现 `RuntimeTranslation` 提供类型安全的字符串访问。

**英文回退机制。** 如果当前语言缺少某个键，`RuntimeTranslation` 会自动返回英文值并在日志中输出警告：

```
WARN Missing translation key: my_key (using English fallback)
```

这能避免当翻译不完整时 UI 显示空字符串。对于非英文语言，英文词典总是与主词典一同加载。

**添加新键：**
1. 在 15 个 `*.toml` 文件中添加条目（缺失的会使用回退，但建议直接翻译）：纯文本放在 `[strings]`，带 `{placeholder}` 的放在 `[formats]`。
2. 大多数键到此为止：`crates/i18n/build.rs` 根据 `en.toml` 生成 `Translation` 方法及其 `RuntimeTranslation` 实现——字符串生成 `fn key(&self) -> &str`，格式生成 `fn key(&self, a: &str, b: &str) -> String`，每个占位符按首次出现的顺序对应一个 `&str` 参数。`en.toml` 中键上方的 `##` 注释会成为该方法的文档注释。
3. 若参数不同（数字类型、不同顺序），在 `en.toml` 的 `[signatures]` 中列出：`key = "count: usize, path: &str"`（占位符不能作参数名时写 `name: &str as placeholder`）。带自身逻辑（如复数变化）的方法在那里标为 `key = "manual"`，并在 `crates/i18n/src/lib.rs` 和 `crates/i18n/src/runtime.rs` 中手写。

**删除键：** 从所有 15 个词典中删除条目（若在 `[signatures]` 中也一并删除）。可通过比较 `en.toml` 与其它语言的键来验证同步。

## 编码规范

### 代码风格

- 遵循 Rust 标准风格（由 `cargo fmt` 强制执行）
- 使用有意义的变量名
- 保持函数专注且简短
- 为复杂逻辑添加注释

### 错误处理

- 使用 `anyhow::Result` 进行错误传播
- 使用 `.context()` 或 `.with_context()` 添加错误上下文
- 避免 `.unwrap()` - 使用带描述性消息的 `.expect()` 或正确的错误处理
- 将错误记录到 `log::error!` 以便调试

### UI 代码

- 使用 `ratatui` 组件进行渲染
- 将渲染逻辑与业务逻辑分离
- 仔细计算尺寸（考虑边框、内边距）
- 在不同终端尺寸下测试 UI

### 面板实现

创建新面板时：

1. 实现 `Panel` trait
2. 在 `handle_key()` 中处理键盘输入
3. 在 `handle_mouse()` 中处理鼠标输入
4. 在 `render()` 中实现适当的渲染
5. 返回有意义的 `title()` 作为面板标题
6. 在 `app/mod.rs` 或菜单中添加面板创建逻辑

## 测试

### 手动测试清单

进行更改时，请测试：
- [ ] 不同的终端尺寸（操作过程中调整大小）
- [ ] 键盘导航（所有快捷键）
- [ ] 鼠标交互（点击、滚动）
- [ ] 模态对话框（打开、关闭、交互）
- [ ] 面板管理（打开、关闭、堆叠、拆分）
- [ ] 主题切换
- [ ] 英文和俄文 UI

### 常见问题

**面板渲染异常：**
- 检查边框计算
- 验证 area.width/height 是否考虑了边框（减去 2）
- 在最小宽度（80 字符）下测试

**焦点问题：**
- 验证 `LayoutManager` 是否把焦点移到正确的组和面板
- 检查事件处理器中的焦点处理
- 测试空组的导航

**内存泄漏：**
- 确保面板关闭时正确释放
- 检查循环引用
- 使用 `cargo clippy` 监控

## 贡献流程

1. **Fork** 仓库
2. **创建分支** 用于您的功能/修复
3. **进行更改** 遵循编码规范
4. **充分测试**（参见上面的清单）
5. **运行代码质量检查：**
   ```bash
   cargo fmt --all
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
6. **提交** 带有清晰、描述性的提交消息
7. **推送** 到您的 fork
8. **创建 Pull Request** 包含：
   - 清晰的变更描述
   - 变更的原因
   - 测试结果
   - UI 变更的截图

## 调试

### 日志

每次运行都把日志写入项目数据目录中的 `logs/YYYYMMDD-HHMMSS-mmm.log`（Linux 上为 `~/.local/share/termide/projects/<名称>-<哈希>/`，macOS 上为 `~/Library/Application Support/termide/projects/<名称>-<哈希>/`）；超过 24 小时的日志在启动时删除，超过 10 MB 的日志被另存为 `<名称>.1` 并重新开始。该文件只有你可以读取。`[logging]` 部分可以改变这一点：

```toml
[logging]
file_path = "/tmp/termide.log"  # 改为一个固定文件；仅限全局配置
min_level = "info"              # trace、debug、info、warn 或 error（默认：info）
```

`--log-level` 在单次运行中覆盖 `min_level`，不会保存。同样的记录也显示在日志面板（`Alt+L`）中。

在代码中使用日志：
```rust
log::info!("Info message");
log::error!("Error: {}", error);
log::debug!("Debug message");
```

### 日志面板

使用 `Alt+L` 打开：
- 显示应用程序状态
- 显示最近的日志条目
- 显示面板信息
- 用于开发调试

### 常见调试任务

**面板未渲染：**
1. 检查面板是否在组中：`layout_manager.panel_groups`
2. 验证焦点是否正确：`layout_manager.focus`
3. 检查渲染区域是否非零

**键盘输入无效：**
1. 检查是否有模态框打开（会捕获输入）
2. 验证面板是否有焦点
3. 检查键位翻译（西里尔文支持）

**内存使用量增长：**
1. 使用 `valgrind` 或类似工具运行
2. 检查无限增长的集合
3. 验证面板关闭时是否被释放

## 性能考虑

### 渲染

- 最小化 `render()` 中的昂贵操作
- 尽可能缓存计算值
- 使用 `area` 尺寸限制工作量
- 如需可使用 `cargo flamegraph` 进行性能分析

### 文件操作

- 适当时使用异步操作
- 对文件系统事件实施防抖
- 限制目录遍历深度
- 优雅处理大文件（50 MB 限制）

### 终端操作

- 批量进行终端写入
- 最小化屏幕重绘
- 尽可能使用部分更新

## 资源

- **Ratatui:** https://github.com/ratatui-org/ratatui
- **Crossterm:** https://github.com/crossterm-rs/crossterm
- **Tree-sitter:** https://tree-sitter.github.io/
- **Rust Book:** https://doc.rust-lang.org/book/

## 获取帮助

- **Issues:** https://github.com/termide/termide/issues
- **讨论：** 使用 GitHub Discussions 提问
- **代码审查：** 在您的 PR 上请求审查

## 许可证

Termide 基于 MIT 许可证授权。参与贡献即表示您同意以相同条款授权您的贡献。
