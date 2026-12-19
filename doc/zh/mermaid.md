# Mermaid 图表查看器

Termide 将 [Mermaid](https://mermaid.js.org/) 源文件（`.mmd`、`.mermaid`）渲染为
只读的文本伪图形图表，而不是打开原始源码。同一渲染器也会绘制
[Markdown 预览](markdown.md)中嵌入的 ```` ```mermaid ```` 代码块。

## 打开

- 在 `.mmd` / `.mermaid` 文件上按 **`F3`** — 打开渲染后的图表。
- **`Enter`** 或 **`F4`** — 在编辑器中打开原始源码（与任何文本文件一样）。

## 图表 ↔ 源码

图表和源码编辑器是同一文件的两种视图。在原地切换——面板被替换，而不是堆叠：

- **`Ctrl+E`**（可通过 `[viewer.keybindings] toggle_view` 配置）。
- 状态栏中可点击的 **`Edit`** 标签。

当源码有未保存的改动时，切回图表会被阻止——请先保存。

## 从源代码生成类图

在编辑器中打开源文件后，面板 `[≡]` 菜单中的 **`以图表查看`** 项会根据文件声明的内容
构建 Mermaid 类图并在查看器中打开。每个方框的标题是一条声明（`pub struct Cli`、
`enum Mode`、`public interface Draw` 等）；成员带有 UML 可见性标记（`+` 公开、
`-` 私有、`#` 受保护、`~` 受限）。自由函数、常量和类型别名会归入一个以文件名命名的方框。
继承、trait/接口实现以及按字段类型的组合关系以连线表示。

Rust、Python、TypeScript/TSX/JSX、Go、Java、Kotlin、C、C++、Ruby 和 PHP 具有完整的提取器
（类型、签名、关系）；其他 tree-sitter 语言则回退为带方法名的类型方框，外加一个包含
顶层函数的模块方框。

生成的图表以临时 `.mmd` 文件打开。通过 **`Ctrl+S`** 或菜单项 **`图表另存为…`**
将其保存到永久位置。

## 支持的图表类型

无需外部 Mermaid 引擎即可解析与排版（纯 Rust 实现）：

- **flowchart** / **graph**（以及 `flowchart-elk`）— 分层（Sugiyama 风格）布局，正交折线边、制表符连接点和边标签。
- **sequenceDiagram** — 参与者方框、生命线、箭头（实线/虚线/开口/叉形箭头）、注释和自消息。
- **stateDiagram** — 复用 flowchart 引擎（`[*]` 成为开始/结束节点）；复合状态内的状态会画出，但不会被框在其中。
- **classDiagram**（以及 `classDiagram-v2`）/ **erDiagram** — 带有成员/属性分区的方框。
- **gantt** — 按区段分组的时间条，采用网格表格布局：上下各有一条日期轴、竖向网格线，以及区段之间的 `┼` 分隔符。
- **pie**、**journey**、**mindmap**、**timeline**、**gitGraph**、**quadrant**。

尚未支持排版的图表类型——`requirementDiagram`、C4 系列（`C4Context`、`C4Container`、`C4Component`、`C4Dynamic`、`C4Deployment`）、`zenuml`、`sankey`、`xychart`、`block`、`packet`、`kanban`、`architecture`、`radar` 和 `treemap`——会显示源码并附带提示说明。

标题行之前的 YAML front matter 块（`---` … `---`）和 `%%{init: …}%%` 指令会被跳过。

## 导航与复制

- `↑`/`↓`/`←`/`→`（或 `k`/`j`/`h`/`l`）— 在两个方向上滚动画布。
- `PageUp`/`PageDown`（或 `Space`）— 垂直翻页；`Home`/`End` — 顶部/底部；鼠标滚轮和右边缘滚动条同样可滚动。
- **`y`** 或 **`Ctrl+C`**，或面板 `[≡]` 菜单中的 **`Copy diagram`** 项 — 将渲染后的图表（伪图形）复制到剪贴板。
- **`Ctrl+S`**，或菜单项 **`图表另存为…`** — 将图表源码（`.mmd`）保存到所选路径。
- **`Ctrl+R`** — 从磁盘重新读取源码以获取外部修改，并保持滚动位置。

该面板随项目布局保存，并在同一文件上重新打开。
