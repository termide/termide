# 远程文件系统（VFS）

Termide 内置纯 Rust 的 VFS 层，让[文件管理器](file-manager.md)能够像
浏览本地目录一样浏览远程服务器。文件可以在编辑器中打开、在本地和远程
面板之间复制、重命名等——使用相同的界面，进度显示在[操作面板](operations.md)
中。

无需任何原生库：SFTP 基于 `russh` + `russh-sftp`，FTPS 基于 `rustls`，
SMB 基于 `smb2`，NFS 基于 `nfs3_client`。
在 Alpine / musl 上开箱即用地支持静态构建。

## 支持的协议

| 协议        | 说明                                               |
|-------------|----------------------------------------------------|
| `sftp://`   | 基于 SSH 的 SFTP                                   |
| `ftp://`    | 普通 FTP                                           |
| `ftps://`   | TLS 加密的 FTP（rustls）                           |
| `smb://`    | SMB 2 和 3：Windows、Samba 与 NAS 共享             |
| `nfs://`    | NFS 第 3 版                                        |

这两者的特别之处见 [SMB 与 NFS](#smb-与-nfs)。

## URL 语法

VFS URL 的形式为：

```
scheme://[user[:password]@]host[:port][/path]
```

示例：

```
sftp://nvn@example.com/home/nvn/projects
sftp://example.com:2222/srv/builds
ftp://files.example.com/pub
ftps://secure.example.com/uploads
smb://bob@nas.local/media/films
nfs://nas.local/srv/backup
```

说明：
- `path` 支持非 ASCII 字符；解析器在与服务器通信前会将其
  percent-decode 回 UTF-8。
- 路径中的 `%`、`#` 和 `?`，以及用户名中的 `@` 或 `:`，需写成
  percent-encode 形式：`%25`、`%23`、`%3F`、`%40`、`%3A`——例如
  `sftp://me%40corp.example@host/srv/issue%231`。Termide 自己也以这种
  方式写出服务器 URL。
- 省略用户名或端口时，SFTP 会从 SSH 配置中取得它们（见
  [SSH 配置](#ssh-配置sftp)）。
- 否则，省略端口时使用协议默认值（22 / 21 / 990 / 445）；NFS 会询问
  服务器的 portmapper。
- URL 中的密码不会被使用。服务器要求密码时，Termide 会询问它，
  并可将其保存到[密码库](passwords.md)；对 SFTP 而言，基于密钥的
  认证仍是更好的选择。

## 打开远程位置

打开远程面板的两种方式：

1. **Go to path** — 在文件管理器的 `Go to path` 输入框中粘贴 / 输入
   VFS URL。
2. **Bookmarks** — 把常用的远程位置保存一次，然后通过 `Bookmarks`
   菜单访问。书签条目接受同样的 URL 语法，保存在
   Linux 上为 `~/.config/termide/bookmarks.toml`，macOS 上为 `~/Library/Application Support/termide/bookmarks.toml`，Windows 上为 `%APPDATA%\termide\bookmarks.toml`（或项目本地的
   `.termide/bookmarks.toml`，用于团队共享）。该文件可以手动编辑：在 termide
   中添加或删除书签会保留其中的注释。

两种方式都会打开一个根目录指向远程目录的普通文件管理器视图；其他
所有操作（树展开、复制、重命名、按 `Space` 看属性）与本地面板完全
一致。

## 认证（SFTP）

SFTP 像 `ssh` 一样登录，由该主机的 [SSH 配置](#ssh-配置sftp)决定方式：

1. **SSH agent** — `IdentityAgent` 指定的 agent（套接字路径，或
   `$VAR` 表示该变量中的套接字），否则为 `SSH_AUTH_SOCK` 指向的
   agent。`IdentityAgent none` 关闭 agent。
2. **密钥** — 该主机的 `IdentityFile` 密钥，然后是默认密钥
   （`id_ed25519`、`id_rsa`、`id_ecdsa`、`id_dsa`）。
   `IdentitiesOnly yes` 会跳过 agent 和默认密钥。
3. **密码** — 上述方式都被拒绝时，Termide 从[密码库](passwords.md)
   中取得密码或询问它。

`PreferredAuthentications` 在其中选择：不含 `publickey` 时不尝试
agent 和密钥；不含 `password`（或 `keyboard-interactive`）时不询问
密码，登录被拒绝时报告错误。

agent 中没有的加密密钥会在其他方式都失败后询问其密码短语；除非
`PreferredAuthentications` 把 `password` 放在前面，否则先于密码询问。
密码短语从密码库取得或询问，并按密钥路径保存在密码库中，因此一个条目
可用于该密钥能登录的所有服务器。

FTP 和 FTPS 使用 URL 中的用户登录；登录被拒绝时以同样的方式询问
密码。URL 中没有用户时为匿名登录。

## SSH 配置（SFTP）

`sftp://` URL 中的主机可以是 `Host` 别名：书签里只写简短 URL
（`sftp://my-build-host/path`），由 SSH 配置补全真实的主机名、端口、
用户和密钥，与 `ssh` CLI 相同。

Termide 按 `ssh` 的方式先读取 `~/.ssh/config`，再读取
`/etc/ssh/ssh_config`：每个选项以最先找到的值为准，`Host` 模式支持
`*`、`?` 和 `!` 否定，并会处理 `Include`（路径可含通配符，相对路径
基于 `~/.ssh` 或 `/etc/ssh`）。使用以下选项：

| 选项 | 作用 |
|------|------|
| `HostName` | 实际连接的服务器；`%h` 代表 URL 中的主机。 |
| `Port` | URL 中没有端口时使用。 |
| `User` | URL 中没有用户时使用；两者都没有时使用本地用户名。 |
| `IdentityFile`、`IdentitiesOnly` | 尝试哪些密钥，以及是否尝试 agent 和默认密钥。 |
| `IdentityAgent` | 使用的 SSH agent；`none` 表示不使用。 |
| `PreferredAuthentications` | 是否尝试密钥（`publickey`）和密码，以及先后顺序。 |
| `UserKnownHostsFile`、`GlobalKnownHostsFile` | 查找服务器密钥的文件。 |
| `HostKeyAlias` | 查找和记录服务器密钥时使用的名称。 |
| `HashKnownHosts` | 为 `yes` 时，记住的密钥以哈希后的主机名写入。 |
| `StrictHostKeyChecking` | 为 `yes` 时，直接拒绝未知的服务器密钥而不询问。 |
| `ProxyJump` | 连接时经过的跳板主机；见下文。 |

URL 中写明的端口或用户优先于 `Port` 和 `User`，与 `ssh` 命令行一致。
`Match` 块会被整体跳过，因为其条件无法全部判断。`ProxyCommand` 会被
忽略：Termide 不运行 SSH 配置中的命令，因此这类主机会被直接连接；请
改用 `ProxyJump`。其他选项同样会被忽略。

`%` 占位符在 `ssh_config(5)` 允许的地方展开：

| 占位符 | 含义 |
|--------|------|
| `%h` | 实际连接的主机（经 `HostName` 解析后）。 |
| `%n` | URL 或 `ProxyJump` 中写下的主机。 |
| `%p` | 连接的端口。 |
| `%r` | 远程用户。 |
| `%u` | 本地用户名。 |
| `%d` | 你的主目录。 |
| `%k` | `HostKeyAlias`，未设置时为写下的主机。 |
| `%%` | 字面的 `%`。 |

`HostName` 接受 `%h` 和 `%%`；`ProxyJump` 接受 `%h`、`%n`、`%p`、`%r`
和 `%%`；`IdentityFile` 和 `UserKnownHostsFile` 接受上表全部占位符。
其他占位符（`%C`、`%i`、`%j`、`%L`、`%l`）保持原样。

### 跳板主机

设置 `ProxyJump`（`[user@]host[:port]` 或 `ssh://[user@]host[:port]`，
多个以逗号分隔并按顺序经过）后，Termide 依次登录每个跳板主机，请它
打开到下一台主机的连接，并在该连接中运行下一个 SSH 会话，与 `ssh -J`
相同。`ProxyJump none` 为某个主机关闭此功能。

- 每个跳板主机按它自己的 `Host` 条目解析：`HostName`、`Port`、`User`、
  密钥和 `known_hosts` 相关选项。`ProxyJump` 值中写明的用户或端口优先于
  该条目。列表中的第一个跳板主机可以有自己的 `ProxyJump`；其余主机经由
  它们之前的主机到达。到达同一服务器途中超过 8 个跳板主机会被拒绝，这也
  能阻止循环。
- 每个跳板主机的密钥在向它发送任何内容之前，都会像其他服务器密钥一样
  检查（见下文）。询问或拒绝会写明该跳板主机，答复记录在该主机的
  `known_hosts` 中。
- 跳板主机只用 SSH agent 和密钥登录，不用密码。跳板主机拒绝
  登录时会报告一个写明其名称的错误；Termide 询问的或从密码库取出的密码
  只发送给 URL 中的服务器。跳板主机的加密密钥不会询问密码短语：请把它
  加载到 SSH agent 中。

## 服务器密钥（SFTP）

在向 SFTP 服务器发送任何内容（包括密码）之前，Termide 会像 OpenSSH
一样，对照 `UserKnownHostsFile` 和 `GlobalKnownHostsFile` 指定的文件
检查服务器密钥，默认为 `~/.ssh/known_hosts`、`~/.ssh/known_hosts2`、
`/etc/ssh/ssh_known_hosts` 和 `/etc/ssh/ssh_known_hosts2`。若设置了
`HostKeyAlias`，按该名称查找服务器，否则按 `HostName` 查找，非 22
端口写作 `[名称]:端口`。支持哈希条目（`|1|…`）、通配符和 `!` 否定。

- **已记录的密钥**——连接直接继续，不做任何提示。
- **未知主机**——连接暂停，对话框按 `ssh` 的格式显示主机、密钥类型和
  SHA256 指纹。请与可信来源的指纹核对后选择：
  - **接受并记住**——密钥以 OpenSSH 格式追加到第一个
    `UserKnownHostsFile`（默认 `~/.ssh/known_hosts`；若不存在，以 0700
    权限创建其目录，以 0600 创建该文件），在 `HashKnownHosts yes` 时
    主机名经过哈希，然后重新连接。之后无论在这里还是在 `ssh` 中都会
    直接连接。`UserKnownHostsFile none` 时无处记录，只能使用
    **仅接受本次**。
  - **仅接受本次**——在 Termide 退出前信任该密钥，不写入任何文件。
  - **取消**（默认选中）——不进行连接。按 `Esc` 效果相同。

  设置 `StrictHostKeyChecking yes` 时不会询问：连接被拒绝，消息中
  显示指纹。其他取值（`ask`、`accept-new`、`no`、`off`）都按上面的方式
  询问；Termide 从不在未询问的情况下接受未知密钥。
- **密钥已更改**——若记录的同类型密钥不同，或密钥被标记为
  `@revoked`，连接会被拒绝，对话框会指出对应的 `known_hosts` 文件和
  行号。无法绕过：如果更换是预期的，请用对话框给出的 `ssh-keygen -R`
  命令删除旧密钥后重新连接。

## SMB 与 NFS

`smb://host/share/path` 通过 SMB 2 或 3 打开一个共享，`smb://host/`
把服务器的共享列为目录（隐藏的 `$` 共享和打印机不显示）。用户写在
地址里：`smb://bob@nas.local/media`，带域时为
`smb://CORP;bob@server/media`。服务器要求密码时，Termide 会询问，并可
保存到[密码库](passwords.md)。不写用户时以访客登录，服务器可能拒绝；
此时请指定用户。

`nfs://host/export/path` 打开一个 NFSv3 导出，`nfs://host/` 把服务器的
导出显示为目录：导出 `/srv/media` 显示为 `srv`，其中有 `media`。NFS
没有密码。服务器信任客户端发送的用户和组 ID，因此 Termide 像系统的
NFS 客户端一样发送你的 ID，服务器按自己的规则（`root_squash`、
`all_squash`）映射。地址中的端口（`nfs://nas:2049/srv`）是 NFS 服务的
端口；服务器没有 portmapper 时，也会在该端口上寻找挂载服务，因为容器中
的服务器常在同一端口上同时提供两者。

有两类导出无法打开，面板会说明是哪一类以及原因：

- **只接受来自特权端口（1024 以下）请求的导出。** 这是 Linux 的默认
  选项 `secure`，而 Linux 只把这些端口给 root；macOS 自 10.14 起任何人
  都可使用。请在服务器上为该导出加上 `insecure`，或用系统挂载该导出
  并打开挂载点。
- **需要 Kerberos 的导出**（`sec=krb5`、`krb5i` 或 `krb5p`）。请用系统
  挂载并打开挂载点。

只支持 NFSv4 的服务器同样无法连接；大多数服务器会同时提供第 3 版。

## 远程面板的体验

所有远程操作都是异步的：

- 首次目录列表显示短暂的旋转图标；条目在服务器返回时出现。
- 展开子目录会插入小的 `…` 占位符；列表到达后会被真实子项替换。
- 重新加载时保留树状态、光标和选择。

远程面板**不**计算 wide view 的目录大小——为一列数据而走完整个远程
树的代价远超收益。远程目录的 Size 列始终为空。

## 文件传输

在一个面板里选中文件，按 `C` / `F5`（复制）或 `M` / `F6`（移动），
选择目标——本地路径或另一个远程面板。该面板可以在另一台服务器上：
此时文件经由本机的临时目录中转，两个面板都须保持连接直到传输结束。传输会作为操作注册到
[操作面板](operations.md)中，包含：

- 真实的进度条（字节 + 文件），worker 在每个 chunk 后更新。
- 可真正暂停字节流的 Pause / Resume（被暂停的上传 / 下载停在
  worker 这一侧；SFTP actor 仍可服务其他面板的 metadata 请求）。
- 在 chunk 之间干净地停止的 Cancel，不会在服务器上留下写了一半的文件；参见
  [操作面板](operations.md)的取消清理章节。
- 在任一方向、任何协议上被替换的文件，只有在新文件完整到达后才会被替换；
  被取消或中断的传输会让它保持原样。上传先写入目标旁的
  `.name.termide-part.…`，再重命名。提供 `posix-rename@openssh.com` 扩展的
  SFTP 服务器（OpenSSH 提供）、SMB、NFS 和大多数 FTP 服务器一步完成替换，
  该名称下始终是其中一个文件；在其他服务器上，旧文件会在替换的瞬间先移到
  一旁。如果连接本身中断，临时文件可能留在服务器上。
- 在 SFTP 和 NFS 上，被替换的文件保留其权限位。FTP 用 `SITE CHMOD` 设置：
  没有该命令的服务器仍会收到文件，除非其列表显示权限位变得不同。SMB 没有
  这种权限位：新文件采用所在文件夹的访问权限，标记为只读的文件不会被替换。
- 服务器上的符号链接会被写穿，而不是被替换，因此中断的上传会让其目标文件
  不完整。
- SMB、NFS 或 FTP 服务器可能拒绝隐藏名。此时 termide 会尝试
  `name.termide-part.…`；如果文件夹根本不接受新文件，则就地写入目标：只有
  在这种情况下，中断的上传才会使普通文件失去原有内容。
- 目录下载遇到服务器列出的带路径的条目名（`../x`、`a/b`）时会停止，
  而不会写到文件夹之外。
- 在 SFTP、SMB 或 NFS 上新建文件时，服务器只在名称空闲时创建，因此
  另一客户端在同一时刻占用的名称也会被拒绝。FTP 无法这样创建：在那里
  会先查找该名称。
- 每个文件发往服务器之前，都会先询问服务器目标是否为文件夹、该名称是否已被
  占用。期间屏幕保持响应；在服务器答复之前，远程面板的标题显示旋转指示和
  “正在确定目标位置...”。

同一连接内的移动在服务器上以重命名完成，而不是先下载再上传；SMB 限于
同一共享内，NFS 限于同一导出内，这是协议所允许的范围。其他情况下，
移动会先复制再删除。

## 项目

含远程文件管理器面板的项目布局像本地路径一样保存 URL。下次启动时
Termide 在后台重新连接，并以加载占位符显示面板，直到列表到达——
UI 的其余部分立即可响应。

### 连接断开

若远程会话丢失（空闲超时、网络中断），下一次操作会失败，面板弹出恢复
对话框，提供三个选项：**重新连接**（对同一路径开启新会话）、**打开主目录
（本地）**（断开连接并将面板切换到本地主目录）或**关闭面板**。按 `Esc`
关闭对话框并保留面板的最后列表。不再出现错误的无限循环。

若连接在 `[vfs]` 中的 `connection_timeout_secs` 秒（默认 `60`；设置中为
**VFS → 连接超时 (秒)**）之后仍在建立，就会被放弃，面板会给出提示。打开
压缩包是本地工作，不受超时限制；`Esc` 可取消它。

## 压缩包

压缩包文件在文件管理器中像目录一样打开：在压缩包上按 `Enter` 列出其内容，
在其根目录按 `..`（或 `Backspace`）返回到压缩包所在目录，光标回到压缩包上。
`F3`、`F4` 和 `O` 仍把压缩包当作文件处理。

| 格式 | 文件名 |
|------|--------|
| ZIP  | `.zip`、`.jar`、`.war`、`.apk`、`.whl` |
| tar  | `.tar`、`.tar.gz` / `.tgz`、`.tar.bz2` / `.tbz2`、`.tar.xz` / `.txz`、`.tar.zst` / `.tzst` |
| ISO 9660 | `.iso` |

格式根据文件内容识别；文件名只决定哪些文件会被 `Enter` 这样打开。打开时只读取
一次压缩包目录——对于较大的压缩 tar，这需要完整读一遍文件，可用 `Esc` 取消。
如果压缩包在打开期间被修改，下次访问时会重新读取。

远程面板中或另一个压缩包内的压缩包也以同样方式打开：先将其完整复制到临时目录
（期间状态栏显示 `Opening …`），离开压缩包时删除该副本。打开期间远程文件的
变化不会被察觉。

加密的 ZIP（ZipCrypto 或 AES）在打开时要求输入密码，密码错误时再次询问。
密码通过解密最小的加密条目来校验，只在压缩包保持打开期间保留。

ZIP 中的文件名只要是有效的 UTF-8 就按 UTF-8 读取（macOS 这样写入却不作标记）。
来自 Windows 的旧压缩包按系统代码页保存文件名；文件名看起来像 CP866 西里尔文的
压缩包按 CP866 读取，其余按 ZIP 格式规定的 CP437 读取。

ISO 镜像若带有 Rock Ridge 目录树（POSIX 文件名、权限和符号链接）则显示它，
否则显示 Joliet 目录树（Unicode 长文件名），再否则显示 `README.TXT` 这类原始
ISO 9660 文件名。UDF 不被读取：只在 UDF 中保存文件的镜像（Windows 安装镜像、
DVD-Video、Blu-ray）只会显示其旁边很小的 ISO 9660 部分，通常只有一个 `README.TXT`。

压缩包是**只读**的。从中打开文件与打开远程文件相同（通过临时副本），用 `C` / `F5`
复制到本地面板即解压所选文件和目录，并在[操作面板](operations.md)中显示进度、
支持暂停和取消。在压缩包内创建、删除、移动和重命名会被拒绝并给出提示。

解压绝不会写到目标之外：名称含 `..` 或绝对路径的条目不会显示；符号链接只有在
其目标位于解压树内时才会创建（按系统的方式解析，包括经过压缩包中的其他链接），
且在所有文件写完之后才创建。不会通过目标中已有的符号链接写入：位于文件位置的
链接会被该文件替换，位于目录位置的链接会使解压报错停止。解压后超过声明大小的
条目会失败，而不会占满磁盘。

压缩包内位置的 URL 形式为 `archive://<压缩包文件>!<内部路径>`，例如
`archive:///home/nvn/src.tar.gz!/docs`；它可用于 `Go to path` 和已保存的项目，
与其他 VFS URL 相同。

### 打包

`P`（或 `Alt+F5`）将所选文件和目录（或光标下的条目）打包为新的压缩包。对话框建议在所选内容
旁边创建 `<名称>.zip`；格式由名称后缀决定——`.zip`、`.tar`、`.tar.gz`、
`.tar.bz2`、`.tar.xz` 或 `.tar.zst`——名称下方的 **格式** 行可将其换成另一种可写入的
格式。相对路径以所选内容所在目录为基准；若给出的是目录，则在其中以所选内容命名创建
压缩包。

其下的 **压缩** 行（用 `↓` 进入，与 **格式** 行一样用 `←`/`→`、`空格` 或单击切换）可选
**不压缩**、**快速**、**标准**（默认）或 **最佳**。zip、`.tar.gz`、`.tar.bz2` 和
`.tar.xz` 分别对应级别 0、1、6 和 9；bzip2 和 xz 没有不压缩模式，因此 **不压缩**
给出它们最弱的级别。`.tar.zst` 只区分 **不压缩** 与其余级别，普通 `.tar` 则从不压缩。

打包在[操作面板](operations.md)中运行，显示进度并支持暂停和取消。符号链接按链接
保存而不跟随；权限和修改时间会保留。压缩包先写入临时文件，完成后才以其名称出现，
因此取消或失败不会留下任何东西，已存在的文件也绝不会被覆盖。只能打包本地文件。

### 解压

`Alt+F9` 解压所选内容中的压缩包，或光标下的压缩包；其他选中的条目会被跳过。对话框建议在最近的另一个文件管理器的目录中使用以压缩包命名的目录，并在其[目录树](file-manager.md#目标路径)中提供其他面板的目录。单个压缩包解压到所给的目录（需要时会创建）；多个压缩包则各自解压到该目录下以压缩包命名的子目录中。相对路径以压缩包所在目录为基准。

解压在[操作面板](operations.md)中运行，支持进度、暂停和取消。如果目标目录中已有文件，Termide 会先询问，因为同名文件会被替换。只能解压本地压缩包。对于加密的 zip 压缩包，Termide 会在开始前询问密码，密码错误时会再次询问。

## 限制 / 已知缺口

- 文件搜索和替换只在本地目录中可用：在远程面板或压缩包内会被拒绝，
  并给出提示。
- 不支持 NFS 第 4 版和 Kerberos；限定特权端口的导出在 Linux 上需要
  root。见 [SMB 与 NFS](#smb-与-nfs)。
- 中断的传输没有按 byte offset 续传：取消后的上传重新发起时从头
  开始。
- 远程面板不会询问加密 SSH 密钥的密码短语；请将密钥加载到
  SSH agent 中。
- 不接受主机证书（`@cert-authority`），也不提供用户证书
  （`CertificateFile`）。
- SSH 配置中的 `Match` 块会被跳过，`ProxyCommand` 不会运行，`%C`、
  `%i`、`%j`、`%L` 和 `%l` 占位符不会展开。
- 跳板主机不能用密码登录；请把它们的密钥加载到 SSH agent，或用
  `IdentityFile` 指定。
