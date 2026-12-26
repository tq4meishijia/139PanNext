<div align="center">

# 139PanNext

**把中国移动云盘，放进 Windows 桌面、终端与 AI 工作流。**

`v0.2.1` · `Windows 10/11 x64` · `Tauri 2` · `Rust` · `Vue 3` · `CLI / MCP`

</div>

> [!NOTE]
> 139PanNext 是独立第三方客户端，不是中国移动官方产品，也不代表官方立场。它使用使用者本人的中国移动云盘账号，直接连接官方服务；项目与官方没有隶属、合作或背书关系。

139PanNext 是一套面向 Windows 的桌面云盘工作台，也是一套本地 AI 工具链。它把文件浏览、上传下载、搜索、分享、回收站、多账号等日常操作收进现代桌面界面；同一套 Rust 内核还提供 `pannext-cli`、`pannext-mcp` 与 Skill，让脚本和支持 MCP 的 AI 客户端可以调用 **49 项**云盘能力。运行时为原生 Rust + WebView2 + aria2，不依赖 Python。

## 四种入口，一套能力

| 入口 | 形态 | 适合的场景 |
|---|---|---|
| **桌面应用** `pannext.exe` | Tauri 2 + Vue 3 原生桌面窗口 | 日常浏览、传输与文件管理 |
| **命令行** `pannext-cli` | 单次进程，JSON 或文本输出，稳定退出码 | 批处理、定时脚本、CI 或无头任务 |
| **MCP Server** `pannext-mcp` | MCP 2024-11-05 over stdio | 让支持 MCP 的 AI 客户端操作云盘 |
| **AI Skill** | [`skills/pannext/SKILL.md`](skills/pannext/SKILL.md) | 为 AI 助手提供触发条件、工作流与工具选择 |

## 核心亮点

- **本地可编排的 AI 能力。** 49 项操作共用一份目录、参数校验和错误模型，CLI 与 MCP 同源；桌面 App、CLI、MCP 在同一个 Windows 用户下共享 DPAPI 加密凭据和设置。
- **完整的传输工作台。** 内建 aria2，下载与上传分开控制并发，支持暂停、恢复、重试、限速、队列持久化与重启恢复，也能把 HTTP/HTTPS 直链放入同一套下载管理。
- **为高频使用打磨的桌面。** 浅色 / 深色 / 跟随系统，紧凑 / 舒适 / 宽松三档列表密度，多标签工作区、悬浮传输窗、系统通知、任务栏进度与传输防休眠。
- **本地凭据与明确边界。** Windows DPAPI 按当前用户加密凭据，密码与短信验证码只驻内存；不写开机自启，移除下载任务不删除本地文件，收藏与标签只存本机。
- **可构建、可验证。** Rust 协议核心、Vue 前端、CLI/MCP、测试脚本与发布工作流都在同一仓库；针对传输、回收站、分享、双窗口队列和协议向量均有自动化验证。

## 主要功能

| 模块 | 已实现的能力 |
|---|---|
| **账号与登录** | 内嵌 WebView2 登录（推荐）、外部浏览器 CDP 兜底、Authorization 导入、账号密码 + 短信验证、邮箱 Cookie 快登；旧版 `~/.cmcc139.json` 只在用户主动操作时只读导入，不覆盖原文件。 |
| **多账号** | 顶栏账号菜单显示脱敏账号、当前标记，支持添加、切换与二次确认移除。每个账号有独立的 DPAPI 密文和域上下文；存在未完成上传或下载时拒绝切换。 |
| **文件与搜索** | 浏览 `personal_new`、`personal`、`family`、`group`、`share` 五个存储域；新建文件夹、重命名、移动 / 复制、批量移入回收站、获取临时直链。全盘关键词搜索支持分页并返回路径；类型筛选只作用于当前页。 |
| **回收站与分享** | `personal_new` 域回收站列表、还原、彻底删除与清空；等待服务端异步任务并汇总结果。支持创建我的分享（1–50 项，永久 / 7 天 / 1 天）、查看发出与收到的分享、批量取消；不含他人分享转存。 |
| **预览与收藏** | 图片、音频、视频、PDF 通过受信任地址的临时直链在应用内预览；文本 / 代码最多读取 512 KB，截断时给出提示；Office 等类型提示暂不支持并保留下载入口。星标、收藏、标签仅保存在本机，不写云端、不跨设备同步。 |
| **上传** | 本地文件选择、拖拽、剪贴板上传；支持多文件队列、暂停 / 恢复 / 取消 / 重试、分片续传、失败换链单次重试。剪贴板只接受不超过 32 MB 的有效 PNG，写入应用临时目录后进入统一上传队列。 |
| **下载** | 云盘文件下载、服务端文件夹 ZIP 打包下载、手动 HTTP/HTTPS 直链下载；支持暂停 / 恢复 / 重试、失败换链、全部暂停 / 恢复。移除任务只清理队列与任务记录，**永不删除本地文件**。 |
| **队列与设置** | 上传、下载分开设置并发（1–16 / 1–32）与限速，修改后立即生效并持久化；未完成任务与历史保存在 `transfer_queue.json`，重启后重新排队上传、继续未完成下载。默认下载目录支持写探针与剩余空间校验。 |
| **桌面效率** | 多标签与每窗口独立工作区；同一应用内的跨窗口拖拽；独立悬浮窗汇总传输进度；完成 / 失败终态通知（仅文件名与结果，合并限频）；任务栏进度；活动传输时阻止系统空闲睡眠；图片缩略图本地缓存（默认上限 256 MB、TTL 30 天，命中刷新 LRU）。 |
| **更新器** | 设置内手动检查更新，只接受 HTTPS 清单与 Minisign 签名校验。当前仓库未配置更新公钥与端点，界面会明确提示“更新服务未配置”；截至核查日尚未启用线上自动更新。 |

功能范围、实现方式和验证证据见 [功能实现交付报告](docs/功能实现交付报告.md)。自动备份、双向同步、在线编辑等未实现项见下文[适用边界](#适用边界与已知限制)。

## 与官方客户端对比

下表比较 **139PanNext** 与 **中国移动云盘官方 Windows PC 客户端**（及其公开的多端产品）。我们只写能从本项目代码、配置、测试或官方公开页面及其可检索索引摘要核实的内容；“未核实”不等于“没有”，“公开资料未说明”也不代表对方不支持。

| 维度 | 139PanNext | 中国移动云盘官方客户端 | 怎么看 |
|---|---|---|---|
| **产品定位与端覆盖** | 第三方、只支持 Windows 10/11 x64；桌面 GUI + CLI + MCP + Skill。 | 中国移动面向个人与家庭的统一云存储产品；公开资料列出 Android、iOS、Windows、Mac、TV、小程序、iPad 等多终端。 | 官方覆盖面明显更广；本项目聚焦 Windows 本地工作流。 |
| **基础文件操作** | 浏览五域、新建、重命名、移动 / 复制、上传、下载、回收站、搜索、分享管理与预览。 | 官方帮助确认 PC 客户端可上传文件、查看传输进度、暂停 / 取消并支持断点续传，也可单选或多选文件 / 文件夹下载。其余细项未逐项核对。 | 两者都覆盖基础云盘操作，不把“能上传下载”写成独有优势。 |
| **自动备份与同步盘** | **未实现**自动 / 定时备份、双向同步、选择性同步、按需文件或版本历史回滚。 | 官方介绍列出自动备份、PC 同步盘；帮助中心写明同步盘是本地与云端**自动双向同步**：本地同步文件夹改动自动同步到云端，换电脑可接着编辑。 | **官方明显更完整**。需要备份或双向同步的用户应优先选官方客户端。 |
| **在线文档、相册与家庭协作** | 不做云端文档在线编辑、在线解压、PDF 转换；Office 不内嵌预览；可浏览家庭 / 群组 / 分享域，但无完整家庭相册与团队协作体验。 | 官方介绍列出在线编辑、智能相册、群共享、文件收集、云冲印；官方另有家庭云、云笔记与精品 AI 应用等公开条目。 | 官方是一站式云存储与内容服务，本项目不是它的全功能替代。 |
| **本地 AI / 自动化** | 同一仓库提供 49 项能力的 CLI、MCP stdio 与 Skill；结果可机器解析，带稳定退出码；支持本地队列附着。 | 官方有[开放平台](https://open.yun.139.com/)；公开摘要显示官方 Skill 已上架 WorkBuddy、OpenClaw 等渠道。个人用户 CLI/MCP 的完整覆盖与本地接入方式在本次核查中未确认。 | 不是“有 AI”与“没有 AI”的区别。本项目更适合希望在本机用 MCP、脚本和可核查工具目录自行编排的用户；官方能力范围以官方最新说明为准。 |
| **传输控制与效率** | 自选 aria2 并发、限速、手动 URL、队列持久化、传输防休眠；上传和下载策略分开。 | 官方首页公开宣称上传下载不限速、对所有用户提供无差别速率，并注明实际速度受网络、宽带和终端影响；帮助确认上传暂停与断点续传。 | 本项目提供更细的本地控制项，但**没有同网络、同账号、同文件的正式速度基准**，因此不宣称比官方更快。 |
| **桌面定制与交互** | 三种主题、三档密度、多标签、悬浮窗、跨窗口拖拽、通知与防休眠。 | 官方公开介绍着重多端与云服务，未说明上述具体 UI 定制项；本次未安装官方当前版本比对界面。 | 这些是项目的明确功能，但不能据此推断官方不具备类似设计。 |
| **隐私与凭据** | DPAPI 当前用户加密、密码 / 验证码不落盘、远程登录窗不授予主窗 IPC；不写开机自启项，标签只存本地。 | 官方[隐私政策](https://caiyun.139.com/g/privacy.html)覆盖 PC 客户端，并公开说明对个人信息的收集、使用和保护及数据加密存储。客户端具体凭据实现未公开。 | 两者都重视安全，但公开信息不足以比较“谁更安全”。本项目仍是第三方程序，需要你自行评估信任。 |
| **源代码、分发与支持** | 源码仓库 + 构建 / 测试脚本；[GitHub Actions](.github/workflows/release.yml) 从 tag 构建未签名发布件。**专有源码，未授予开源许可证**（见 [`LICENSE`](LICENSE)）；项目自托管，无官方客服。 | 成熟的商业客户端，经官方及商店渠道分发，有官方帮助与客服体系；未在公开资料中发现可供本仓库核对的可构建客户端源码。 | 本项目适合愿意自建、自行验收与排查的开发者；官方适合需要成熟发行、正式支持与合规体系的一般用户。 |

**核对依据（公开页面检索日期：2026-12-26）**：[《关于中国移动云盘》](https://yun.139.com/intro/) · [官方首页](https://yun.139.com/w/) · [《什么是同步盘？》](http://help.mail.10086.cn/statichtml/6/Content/4610.html) · [《如何开启/关闭同步盘？》](https://help.mail.10086.cn/statichtml/4/Content/4609.html) · [《如何下载文件/文件夹？》](https://help.mail.10086.cn/statichtml/4/Content/4591.html) · [《是否支持上传文件至移动云盘PC客户端？》](https://help.mail.10086.cn/statichtml/4/Content/4594.html) · [《什么是家庭云？》](https://help.mail.10086.cn/statichtml/9/Content/4612.html) · [官方《隐私政策》](https://caiyun.139.com/g/privacy.html) · [移动云盘开放平台](https://open.yun.139.com/)。

> 核对范围：官方站点、帮助中心与开放平台的可检索公开摘要；未下载、安装、抓包或反编译官方客户端当前版本，也未做同一环境下的性能、体积、隐私或安全对比测试。官方产品与条款可能更新，请以官方最新信息为准。

### 相对优势：不追求“全面超越”，而是更贴合本地自动化

如果只选一个客户端来完成多端同步、自动备份、在线办公与家庭协作，**官方客户端是更自然的选择**。139PanNext 相对有价值的差异集中在：

1. **脚本与 AI 工作流更直接。** 终端一条命令、或 MCP stdio 接入，即可使用同一套 49 项能力；JSON 输出、退出码与工具目录适合被程序编排。官方已有开放平台和官方 Skill，具体个人开发体验以其最新文档为准。
2. **传输过程更可控。** 可以把手动直链、云盘下载和 ZIP 打包下载放进同一 local aria2 队列，并调并发、限速、暂停与重试；这是面向 Windows 高级用户的控制力，不是速度优越论据。
3. **本地行为边界更透明。** DPAPI 加密、不写自启、不删本地文件、仅在本地保存标签，以及可核查的测试与设计文档，适合在意这些实现细节的人自行审查。
4. **可沿用、可自行构建自己的工具链。** 源码、构建脚本和 Rust / Vue 技术栈均可检查；但项目采用专有许可证声明（见 [`LICENSE`](LICENSE)），未授予开源许可，复制、分发或二次开发前应先取得权利人的明确授权。

## 安装与快速上手

### 方式一：使用发布安装包

发布件通过 [GitHub Releases](https://github.com/tq4meishijia/139PanNext/releases) 分发；发布工作流会在对应版本 tag 上上传 NSIS 当前用户安装包、CLI / MCP 可执行文件与 `SHA256SUMS.txt`。若暂无可用产物，请按下方[从源码运行](#方式二从源码运行)构建。

- 安装器以当前用户模式安装，不写入开机自启项，开始菜单显示 `139PanNext`。
- 发布件目前**未做 Authenticode 代码签名**，Windows 可能提示未知发布者；请只使用你信任来源的构建产物。
- 若使用绿色目录，请确保 `aria2c.exe` 与 `pannext.exe` 位于同一目录。

### 方式二：从源码运行

**环境要求**

| 项 | 要求 |
|---|---|
| 运行 | Windows 10 / 11 x64、WebView2 Runtime、Windows DPAPI |
| 构建 | Node.js 22.x、npm、Rust stable `x86_64-pc-windows-msvc`（`rust-version = 1.85`）、Visual Studio C++ Build Tools 2022 与 Windows SDK |
| 测试（可选） | Python 3.x；真实窗口 E2E 另需 Playwright |
| 网络 | 首次构建需获取 npm / Cargo 依赖及官方 aria2 1.37.0 |

```bash
npm ci
npm run ensure-aria2        # 下载或校验 aria2 1.37.0 sidecar（双 SHA256）
npm run tauri dev           # 开发窗口
npm run tauri build         # Release 可执行文件 + NSIS 安装包
```

构建输出位于 `src-tauri/target/release/`；NSIS 安装包位于 `src-tauri/target/release/bundle/nsis/`。本机没有 Visual Studio 时，仓库提供了基于当前用户主目录的 [`scripts/rust-env-xwin.sh`](scripts/rust-env-xwin.sh)（xwin CRT/SDK + rust-lld + LLVM clang）；脚本同时引用通用的 xwin SDK 与 `C:/tmp` 工具链路径，换机时需按本机环境调整。

**第一次使用：**

1. 启动桌面程序，选择「内嵌窗口登录」完成官方登录；已有旧版配置时也可主动选择「导入旧版配置」。
2. 登录后浏览目录、拖拽上传，或进入下载管理添加云盘文件 / 手动 URL。
3. 在「下载与传输设置」中修改默认下载目录、并发、限速和通知偏好。
4. 若要让 CLI / MCP 使用这份登录态，先完成一次桌面登录即可；同一 Windows 用户、同一数据目录下会共享 DPAPI 加密凭据。

## AI 自动化：CLI、MCP 与 Skill

### 能力目录

`pannext-cli ops` 返回 49 项能力的名称、分组与参数 Schema；`pannext-mcp` 在 `tools/list` 中暴露同一目录。分组如下：

| 分组 | 数量 | 代表能力 |
|---|---:|---|
| `session` | 6 | `get_status`、`get_quota`、`refresh_session`、`login_with_authorization`、`import_legacy_config`、`logout` |
| `diagnostics` | 3 | `app_version`、`get_app_paths`、`get_security_info` |
| `files` | 10 | `list_dir`、`create_folder`、`rename_item`、`move_items`、`remove_items`、`get_download_url`、`get_preview`、`search_files`、`share_list`、`share_download_url` |
| `share_manage` | 3 | `create_share`、`list_shares`、`revoke_shares` |
| `transfer` | 9 | `enqueue_upload`、`list_transfers`、`pause_transfer`、`resume_transfer`、`cancel_transfer`、`retry_transfer`、`set_transfer_settings` 等 |
| `download` | 14 | `add_cloud_downloads`、`add_url_downloads`、`list_downloads`、`remove_download`、`retry_download`、`pause_all_downloads`、`get_download_engine_status`、`set_download_dir` 等 |
| `recycle` | 4 | `recycle_list`、`recycle_restore`、`recycle_delete_forever`、`recycle_clear` |

完整参数、错误映射、退出码和限制见 [AI 原生能力说明](docs/AI_NATIVE.md)。

### CLI 示例

以下命令假设 `pannext-cli.exe` 在 `PATH` 中，或使用仓库的 `src-tauri/target/release/pannext-cli.exe`；示例需在 `local` 模式（未运行使用同一数据目录的 GUI）下执行，桌面端在线时请先看[队列规则](#ai-自动化climcp-与-skill)。

```bash
pannext-cli.exe --help
pannext-cli.exe ops --compact                                  # 49 项能力与 JSON Schema
pannext-cli.exe get_status                                     # 登录状态、账号与域
pannext-cli.exe list_dir --path / --compact
pannext-cli.exe add_url_downloads --urls https://example.com/archive.zip
pannext-cli.exe enqueue_upload --localPaths D:\docs\report.pdf --remoteDir /docs --wait true
```

默认输出 JSON 信封，`--format text` 可切换文本；`--data-dir`、`--timeout`、`--json` 可用于隔离数据或批量传参。退出码：`0` 成功、`2` 用法错误、`3` 未知能力、`4` 认证失败、`5` 未找到、`6` 参数 / 路径 / 存储域非法、`7` 网络错误、`10` 下载引擎错误、`11` 任务启动失败、`12` 超时、`1` 其他业务错误。

> **Git Bash 注意：** MSYS 会把独立的 `/` 参数改写成 Git 安装路径。传云盘根目录时，请在 PowerShell / cmd 中运行，或使用 `MSYS_NO_PATHCONV=1 pannext-cli.exe list_dir --path /`。

无头登录目前提供 `login_with_authorization` 与旧版配置只读导入；日常使用最简单的方式仍是先在桌面端登录，再让 CLI / MCP 复用已加密保存的凭据。

### MCP 接入

将 `<项目路径>` 替换为 `pannext-mcp.exe` 所在目录，把下面配置加入 MCP 客户端：

```json
{
  "mcpServers": {
    "139pannext": {
      "command": "<项目路径>/src-tauri/target/release/pannext-mcp.exe",
      "args": ["--stdio"],
      "env": {
        "PANNEXT_DATA_DIR": "<可选：自定义数据目录>"
      }
    }
  }
}
```

MCP 客户端先发送 `initialize`，再调用 `tools/list` 与 `tools/call`。stdout 只用于 JSON-RPC 消息，请不要在服务端标准输出中混入日志。返回结果中的 `_meta.mode` 标识当前处于 `attached` 或 `local` 模式。

> [!IMPORTANT]
> **GUI 与 CLI / MCP 的队列规则。** Windows 下，如果同一数据目录的桌面 GUI 正在运行，新启动的 CLI / MCP 会附着到 GUI 的单一队列，以便传输任务由同一所有者管理。附着模式只转发 23 项 `transfer` / `download` 能力；其余 26 项（包括 `get_status`、`list_dir` 与搜索）返回 `ERR_IPC_UNSUPPORTED`。当 GUI 未运行或使用不同数据目录时，CLI / MCP 以 `local` 模式独立运行，49 项能力可用，但任务队列属于该进程，不与其他进程同步。端点状态不确定时项目选择明确报错，不会静默启动第二套下载引擎。

CLI / MCP 默认使用账号索引里的当前账号；长驻 MCP 不会热跟随其他进程的账号切换。多账号策略见 [多账号说明](docs/MULTI_ACCOUNT.md)。

## 配置说明

应用数据默认位于 `%APPDATA%\139PanNext\`。可用环境变量 `PANNEXT_DATA_DIR` 或 CLI 的 `--data-dir` 指向其他目录，实现隔离测试或多套配置；CLI / MCP 要与桌面共享登录态，需使用相同的 Windows 用户和数据目录。

| 位置 | 内容 | 说明 |
|---|---|---|
| `settings.json` | 存储域、客户端类型、上传 / 下载并发、限速、默认下载目录、通知 / 悬浮窗等偏好 | 由后端原子写入；损坏时备份并尝试恢复默认。界面主题与密度由桌面本地存储保存。 |
| `accounts/<account_key>.bin` | 每个账号独立的 DPAPI 密文凭据 | `account_key` 为账号规范化标识的 SHA-256 前 16 位。仅当前 Windows 用户可解密。 |
| `accounts/index.json`、`accounts/.lock` | 非敏感账号索引与跨进程锁 | 索引损坏时可由现存凭据文件重建；索引内容包含当前账号、脱敏账号和时间戳。 |
| `credential.bin` | 旧版单账号 DPAPI 密文 | 首次启动并成功迁移后清理；迁移完成前保留旧文件。 |
| `transfer_queue.json` | 上传 / 下载任务、进度与历史 | 原子替换、跨进程锁；损坏时备份并重建。 |
| `favorites.json` | 本机星标、收藏与标签 | 按账号和域隔离，不写云端。 |
| `cache/thumbnails/` | 图片缩略图磁盘缓存 | 默认 256 MB、TTL 30 天，文件名由内容哈希派生。 |
| `~/.cmcc139.json` | 旧版客户端的明文配置 | 只有用户主动导入时才读取；**不覆盖、不删除**。 |

## 项目结构

```text
139PanNext/
├── src/                          # Vue 3 桌面 UI：视图、组件、状态、Tauri invoke 封装
├── src-tauri/
│   ├── src/
│   │   ├── ai/                   # 49 项能力目录、CLI、MCP、队列附着
│   │   ├── protocol/             # 签名、加解密、认证与云盘 HTTP 协议
│   │   ├── transfer/             # 上传队列、分片续传与持久化
│   │   ├── aria2/                # aria2 子进程、JSON-RPC 与状态映射
│   │   ├── commands/             # Tauri 命令实现
│   │   ├── features/             # 回收站、搜索、预览、分享、收藏、队列 IPC 等
│   │   ├── login/                # 内嵌 WebView2 与外部浏览器 CDP 登录
│   │   ├── credential.rs         # DPAPI 与旧配置只读导入
│   │   └── bin/                  # pannext-cli、pannext-mcp 入口
│   ├── tests/                    # Rust 集成测试：协议、DPAPI、aria2、AI 等
│   ├── capabilities/             # Tauri 窗口权限，远程登录窗显式隔离
│   ├── tauri.conf.json           # 窗口、CSP、NSIS、sidecar 配置
│   └── Cargo.toml
├── tests/                        # 协议测试向量、Playwright WebView2 E2E
├── scripts/                      # aria2 校验、协议向量、AI 回归、发布脚本
├── skills/pannext/SKILL.md       # AI Skill
├── docs/                         # 规格、IPC 契约、交付报告与运维说明
├── .github/workflows/release.yml # 从 tag 构建并发布 Windows 产物
├── package.json
├── DECISIONS.md                  # 架构与安全决策记录
├── DESIGN.md                     # 界面与交互规范
└── PROJECT_STATE.md              # 阶段状态与验收索引
```

## 技术栈与质量验证

| 层 | 实现 |
|---|---|
| 桌面壳 / UI | Tauri 2.13、Vue 3.5、Vite 8、TypeScript 5.9、Vitest；图标使用 `@lucide/vue`，资源本地打包，无 CDN。 |
| 协议与业务核心 | 纯 Rust：`reqwest`、`tokio`、`native-tls`、`aes` / `md5` / `sha1` / `sha2` / `rsa`；统一 `ERR_<CODE>:<中文消息>` 错误模型。 |
| 本地下载引擎 | 官方 aria2 1.37.0 sidecar，仅监听 `127.0.0.1` 随机端口并使用随机 RPC secret；Windows Job Object 在宿主退出或强杀时回收子进程。 |
| 无头入口 | Rust 双二进制 `pannext-cli` / `pannext-mcp`；MCP 基于 stdio；Skill 与目录由回归脚本校验一致性。 |
| 本地存储 | DPAPI、原子写入 JSON、跨进程文件锁、命名管道 DACL 仅当前用户；远程登录窗口不在主窗口能力授权列表中。 |

**验证快照（来自截至 2026-12-26 的 [功能实现交付报告](docs/功能实现交付报告.md)）**：前端 36 个测试文件、547 项测试通过；Rust 19 个测试目标、418 项通过、0 失败；CLI / MCP / Skill 回归 209 / 209 通过；前端类型检查与生产构建通过。F03 打包下载主要依据官方前端静态代码分析和自动化测试，尚缺真实大目录验收；F07 未做双真实账号实测，F08 未做真实签名升级，内嵌登录窗的人工交互验收也未完成。报告同时给出未实现项与每项验证边界，建议在依赖关键功能前阅读。

常用开发命令：

```bash
npm run test
npm run build
(cd src-tauri && cargo test --offline --all-targets)

# 构建 CLI / MCP 后运行 AI 目录、退出码、真实下载、MCP 协议与 Skill 回归
cd src-tauri && cargo build --bins --offline && cd ..
python scripts/test_ai_native.py --report target/ai_native_report.json

# 协议测试向量与 Rust 实现对拍
(cd src-tauri && cargo run --example vector_runner -- --out ../target/vector_results.json)
python scripts/verify_vectors.py --rust-output target/vector_results.json
```

更多验证与规范：[测试与验收计划](docs/QA_PLAN.md) · [IPC 契约](docs/IPC_CONTRACT.md) · [协议与后端规范](docs/SPEC.md) · [设计与决策](DESIGN.md) · [交接与证据索引](docs/handoff.md)。

### 自动发布

`.github/workflows/release.yml` 在推送 SemVer tag 时于 `windows-latest` 上运行测试、构建 NSIS 安装包，并创建或更新 GitHub Release，上传安装包、CLI / MCP 可执行文件与 `SHA256SUMS.txt`。发布 job 仅临时申请 `contents: write` 权限，不读取签名私钥，因此产出未做 Authenticode 签名；也不会自动配置应用内更新密钥与站点。维护者清单见 [自动更新发布说明](docs/release/AUTO_UPDATER.md)。仓库尚无面向 Pull Request 的独立 CI 工作流。

## 适用边界与已知限制

- **没有同步盘 / 自动备份。** 未实现 F09 单向自动或定时备份、F10 双向 / 选择性同步 / 按需文件、F14 文件版本历史回滚、F19 代理与虚拟盘符。
- **没有在线办公与完整家庭协作。** 未实现 F12 在线解压 / 文档编辑 / PDF 转换、F15 面向普通用户的 AI 内容处理工作台、F17 团队 / 家庭共享空间与相册完整能力、F23 云端离线下载 / BT / 磁力、F24 云端文档在线编辑。当前 AI 能力面向开发者 / 自动化，不是内置大模型聊天应用。
- **仅 Windows。** 运行依赖 DPAPI、WebView2、Job Object 与 NSIS；没有 macOS / Linux 客户端（F25），也没有移动端或网页端。
- **按设计不做。** 不写开机自启（F26）；任务管理不会删除已下载的本地文件（F27）。需要删除本地文件时请自行在资源管理器中操作。
- **第三方与合规边界。** 依赖官方接口，可能因服务调整而失效；账号权益、配额与内容政策仍由官方服务决定。仓库尚未提供公开隐私政策，发布件未做代码签名，不提供官方客服或可用性保证；许可证状态见 [`LICENSE`](LICENSE)，第三方组件许可见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。
- **验证边界。** 自动化测试通过不等于所有真实账号、真实网络与大文件场景均已人工验收；关键使用场景请先小范围验证，并保留自己的备份。详见 [功能实现交付报告](docs/功能实现交付报告.md)。

## 常见问题

**Q：构建提示“未找到内建 aria2 下载程序”？**

运行 `npm run ensure-aria2` 校验或恢复 sidecar；绿色运行时确保 `aria2c.exe` 与 `pannext.exe` 同目录。

**Q：CLI 返回 `ERR_AUTH` / `ERR_AUTH_EXPIRED`，退出码 4？**

当前账号登录态失效。先在桌面端重新登录，或通过无头入口导入已授权凭据并运行 `refresh_session` 核验；不要把凭据粘贴到日志或对话中。

**Q：MCP 客户端看不到工具？**

确认启动命令带 `--stdio`；客户端先发送 `initialize`，再调用 `tools/list`。同时检查是否把日志混入 stdout，以及 MCP 进程与登录桌面端是否使用同一个数据目录和 Windows 用户。

**Q：为什么 GUI 开着时，MCP 调 `list_dir` 报 `ERR_IPC_UNSUPPORTED`？**

这是跨进程队列的保守设计：附着模式只代理 23 项传输 / 下载设置能力。关闭使用同一数据目录的 GUI，或将 MCP 的 `PANNEXT_DATA_DIR` 指向另一目录，即可使用独立的 `local` 模式。

**Q：`set_download_dir` 被拒绝？**

先运行 `validate_download_dir --path <目录>`。下载目录必须是绝对路径、不含非法字符且可写；错误会说明是路径、写权限还是剩余空间问题。

**Q：移除下载任务会删除文件吗？**

不会。这是冻结行为约定，只清理 aria2 任务和队列记录。若需释放本地空间，请在确认文件不再需要后手动删除。

## 第三方组件与致谢

139PanNext 使用的开源组件、随包分发的二进制以及前序参考工作如下。感谢各项目的作者、维护者与贡献者；“开源”指的是这些第三方项目，不表示本项目自身已开源。许可证标识与义务说明整理在 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。

| 项目 | 在本项目中的贡献 | 许可证 |
| :--- | :--- | :--- |
| [Tauri](https://github.com/tauri-apps/tauri) 及[官方插件](https://github.com/tauri-apps/plugins-workspace) | 桌面应用框架、系统托盘与窗口能力，以及对话框、剪贴板、通知、打开链接与更新等原生桥接 | MIT 或 Apache-2.0 |
| [Vue.js](https://github.com/vuejs/core) | 桌面界面的响应式组件框架 | MIT |
| [Vite](https://github.com/vitejs/vite)、[plugin-vue](https://github.com/vitejs/vite-plugin-vue)、[esbuild](https://github.com/evanw/esbuild) | 开发服务器、单文件组件编译与生产构建 | MIT |
| [TypeScript](https://github.com/microsoft/TypeScript)、[Vue Language Tools](https://github.com/vuejs/language-tools) | 前端类型系统；`vue-tsc` 在构建前检查单文件组件类型 | TypeScript 为 Apache-2.0；Vue Language Tools 为 MIT |
| [Vitest](https://github.com/vitest-dev/vitest) | 前端单元测试 | MIT |
| [Lucide](https://github.com/lucide-icons/lucide) | 界面图标（`@lucide/vue`） | ISC |
| [aria2](https://github.com/aria2/aria2) | 随应用分发的 1.37.0 下载引擎（`aria2c.exe`），提供多连接下载与队列执行能力 | GPL-2.0-or-later（上游另附 OpenSSL 链接例外） |
| [OpenList](https://github.com/OpenListTeam/OpenList) | 其[中国移动云盘驱动](https://openlistteam.github.io/docs/zh/guide/drivers/139.html)是前序 `cmcc139` 协议梳理的上游参考 | AGPL-3.0 |
| [Tokio](https://github.com/tokio-rs/tokio)、[Reqwest](https://github.com/seanmonstar/reqwest)、[tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) | 异步运行时、HTTP 客户端与 WebSocket 通信 | Tokio、tokio-tungstenite 为 MIT；Reqwest 为 MIT 或 Apache-2.0 |
| [Serde](https://github.com/serde-rs/serde)、[serde_json](https://github.com/serde-rs/json) | 配置、协议数据与结果的结构化序列化 | MIT 或 Apache-2.0 |
| [RustCrypto](https://github.com/RustCrypto)（AES、cipher、RSA、SHA-1、SHA-2、zeroize） | 分组加密、RSA、摘要与内存清零原语 | MIT 或 Apache-2.0 |
| [md5](https://github.com/stainless-steel/md5)、[windows-sys](https://github.com/microsoft/windows-rs) | 协议兼容所需的 MD5 摘要；Windows 系统 API 的 Rust 绑定 | md5 为 Apache-2.0/MIT；windows-sys 为 MIT 或 Apache-2.0 |
| [Playwright](https://github.com/microsoft/playwright) | 可选的桌面端到端测试 | Apache-2.0 |

Rust 侧还直接使用了 [chrono](https://github.com/chronotope/chrono)、[regex](https://github.com/rust-lang/regex)、[rand](https://github.com/rust-random/rand)、[futures](https://github.com/rust-lang/futures-rs)、[indexmap](https://github.com/indexmap-rs/indexmap)、[parking_lot](https://github.com/Amanieu/parking_lot)、[thiserror](https://github.com/dtolnay/thiserror)、[semver](https://github.com/dtolnay/semver)、[base64](https://github.com/marshallpierce/rust-base64)、[hex](https://github.com/KokaKiwi/rust-hex)、[percent-encoding](https://github.com/servo/rust-url)、[url](https://github.com/servo/rust-url)、[tokio-util](https://github.com/tokio-rs/tokio)；除 tokio-util 为 MIT 外，其余均为 MIT 或 Apache-2.0。前端开发还使用了 [DefinitelyTyped](https://github.com/DefinitelyTyped/DefinitelyTyped) 提供的 `@types/node` 类型声明（MIT）。完整版本与传递依赖分别锁定在 [package-lock.json](package-lock.json) 与 [Cargo.lock](src-tauri/Cargo.lock)；表中许可证为各项目自身声明，本项目自身的许可状态不受此表改变。逐项锁定版本、官方许可证标识及随包分发 `aria2c.exe` 的 GPL 义务见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)；其中 Playwright 仅用于可选测试，不随应用运行时分发。

协议探索还得益于旧版 `cmcc139` 项目：其 Python 实现与经过真实账号验证的行为，是当前 Rust 协议核心的对照基准。现有资料未显示它以公开仓库发布或带有已知许可证，因此这里仅致谢其技术贡献，不为它指定仓库链接或开源许可证。

## 许可证与使用范围

本项目采用仓库根目录的专有软件许可证 [`LICENSE`](LICENSE)：**仓库公开可见，但未授予开源许可证，版权归各自作者或其他权利人所有。** 除适用法律、GitHub 服务条款或权利人另行出具的明确书面授权外，不得复制、修改、合并、发布、分发、再许可、销售或出租本项目的全部或部分内容，也不得用于未经授权的商业目的。公开可见本身不等于对二次开发、再分发或商用的许可；如需这些权利，请先取得权利人的明确授权。

上述专有声明不适用于第三方组件。特别是随发布件分发的 `aria2c.exe` 采用 GPL-2.0-or-later（含上游 OpenSSL 链接例外），其源代码、许可证与再分发义务独立于本项目；详见 [`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md)。贡献、安全报告与外部协作方式见 [`CONTRIBUTING.md`](CONTRIBUTING.md) 和 [`SECURITY.md`](SECURITY.md)。

发布包、接口与功能仅按现状提供，不附带官方支持或可用性保证。使用本客户端即表示你理解它是第三方实现，并自行评估账号授权、数据与合规风险。公开前的信息清理记录见 [`docs/PUBLIC_RELEASE_CHECK.md`](docs/PUBLIC_RELEASE_CHECK.md)。
