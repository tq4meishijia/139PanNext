---
name: pannext
description: 通过 139PanNext CLI 或 MCP 管理中国移动云盘（139 云盘）——列目录、全盘关键词搜索、查容量、获取直链、分享链接读取、移动/重命名/删除、回收站查看/还原/永久删除/清空、上传本地文件、aria2 下载管理、传输并发与限速设置。当用户提到「139 云盘 / 中国移动云盘 / 139PanNext / 云盘文件 / 搜索文件 / 回收站 / 上传下载 / 直链 / 分享链接」并希望由 AI 直接执行时使用。
---

# 139PanNext AI 原生能力 Skill

让 AI 助手用自然语言编排中国移动云盘操作。能力来自 `139PanNext` 的 Rust 核心（与桌面 App 共享 DPAPI 凭据），有两条调用通道：`pannext-cli`（命令行）与 `pannext-mcp`（MCP stdio 工具）。**执行位置有两种模式**：Windows 上同一数据目录的桌面 GUI 在线时，CLI/MCP 自动附着（`attached`），只能转发 23 项既有上传/下载任务与传输设置操作，由 GUI 独占管理队列；GUI 不在线时保持本进程独立执行（`local`）。先看结果里的位置标记，别把两种模式混着说。

## 适用场景与触发条件

- 用户要求查询/浏览/搜索 139 云盘文件、容量、目录结构
- 用户要求获取云盘文件直链、解析分享链接（`linkId`/`password`）
- 用户要求新建文件夹、重命名、移动/复制、删除（移入回收站）
- 用户要求查看回收站、还原误删文件、永久删除回收站项目或清空回收站（仅个人云新版 `personal_new`）
- 用户要求把本地文件或 HTTP/HTTPS 直链下载到本机、查看/暂停/恢复/重试下载任务
- 用户要求上传本地文件到云盘、调整上传/下载并发与限速、更改默认下载目录
- 用户要求登录态导入、会话刷新、查看登录状态

**不触发**：其他网盘（115/夸克/百度）、与 139 云盘无关的下载器或文件操作。

## 核心工作流

1. **确认登录态**：`local` 模式下先 `get_status`（只读）。若 `loggedIn=false`，优先 `import_legacy_config`（只读导入 `~/.cmcc139.json`，不覆盖原文件），失败再请用户提供 Authorization 并调用 `login_with_authorization`。不要在对话中回显凭据。若返回 `ERR_IPC_UNSUPPORTED` 且 `mode=attached` 或 `_meta.mode=attached`，说明当前附着通道只服务任务队列，`get_status`/登录/目录/分享/回收站等非队列能力不能在附着进程执行；请用户改用桌面 GUI，或退出 GUI 后重新发起 CLI 调用 / 重启 MCP 进程，不能绕过 IPC 启动第二个任务引擎。
2. **发现能力（MCP 通道）**：首次调用 `tools/list` 获取 49 个工具的 `inputSchema`；CLI 通道用 `pannext-cli ops` 或 `pannext-cli help <能力名>`。
3. **只读探查**：`local` 模式下写操作前先 `list_dir` 定位目标路径/`folderId`、确认 `isDir` 与 `domain`；只知道文件名、不确定所在目录时先用 `search_files` 按关键词全盘查找（返回 `namePath`/`idPath`/`parentFileId` 可用于定位）；下载前用 `validate_download_dir` 校验本地目录。`attached` 模式可直接读取 GUI 的队列与设置：`list_transfers`、`get_transfer_settings`、`list_downloads`、`get_download_engine_status`、`get_download_dir`、`validate_download_dir`；它不能取云盘直链或列目录。
4. **编排执行**：严格按 `inputSchema` 传参；破坏性操作（删除、移动、取消/移除任务）先向用户复述目标并确认；批量操作返回 `BatchOpResult`，需检查 `failed` 数组而不是只看 HTTP 成功。
5. **结果核验**：写操作后用对应只读工具复核。`local` 可用 `list_dir` / `list_downloads` / `list_transfers` / `get_status`；`attached` 只能用 `list_downloads` / `list_transfers` 以及引擎/设置/目录查询，其他以 `ERR_IPC_UNSUPPORTED` 为准并如实说明。

## 工具选择

| 场景 | 推荐通道 | 理由 |
|---|---|---|
| AI 助手已配置 MCP | MCP 工具 | 结构化 schema、会话内复用本进程（`local`）或 GUI（`attached`）的引擎与队列、无需拼命令行 |
| 脚本、批处理、CI、无 MCP 的助手 | CLI | 退出码明确、JSON 信封、易管道处理 |
| 需要同步等上传完成 | CLI `--wait true` 或 MCP `enqueue_upload` + `list_transfers` 轮询 | `local` 下上传队列在本进程，CLI 不加 `--wait` 会立即返回且退出会结束本进程调度；`attached` 下任务由 GUI 持有，`list_transfers` 查 GUI 队列，CLI 退出不影响任务 |
| 下载后轮询进度 | MCP `add_*_downloads`（默认 `wait=false`）获取 `gids` → `list_downloads` 按 gid 过滤；CLI 默认 `wait=true` 同步等待 | `local` 下 CLI 退出会回收 aria2，故默认等待；`attached` 下等待的是 GUI 执行结果，退出 CLI 不会取消 GUI 任务 |

### F16 附着模式速查（CLI/MCP 通用）

- **先识别模式**：CLI 能力调用（JSON 信封）的 `mode` 与 MCP `tools/call` 的 `result._meta.mode` 为 `attached` 或 `local`；MCP `initialize.instructions` 也写明进程启动时的模式。`ops`/`tools/list` 仍列 49 项，模式不会改变能力目录。`--format text` 不显示模式，自动化请用 JSON。
- **附着可做（23 项）**：全部 transfer/download 操作——`enqueue_upload`、`list_transfers`、`pause_transfer`、`resume_transfer`、`cancel_transfer`、`retry_transfer`、`clear_completed_transfers`、`get_transfer_settings`、`set_transfer_settings`；`add_cloud_downloads`、`add_url_downloads`、`list_downloads`、`pause_download`、`resume_download`、`remove_download`、`retry_download`、`pause_all_downloads`、`resume_all_downloads`、`restart_aria2_engine`、`get_download_engine_status`、`get_download_dir`、`validate_download_dir`、`set_download_dir`。这些调用由 GUI 的队列/设置执行，附着方不创建 aria2 或上传调度；取消、移除、改并发/下载目录会影响 GUI 里的同一批任务与设置。
- **附着不可做（其余 26 项）**：`get_status`、`get_quota`、`refresh_session`、登录/登出/导入、诊断、`list_dir`/`search_files`/移动/删除/分享/回收站等不转发也不在本地执行，返回 `ERR_IPC_UNSUPPORTED`；不要向 IPC 塞 `authorization`/`cookie`/`token` 等字段（`ERR_IPC_FORBIDDEN`）。需要这些能力时让用户切回 GUI 或退出 GUI 后重启无头进程。
- **超时/断连不重放**：`ERR_IPC_TIMEOUT`/`ERR_IPC_UNAVAILABLE`/`ERR_IPC_IO` 表示 GUI 未在预算内给出结果或连接失效，写操作结果未知；不要盲目重试上传/下载提交，先在 GUI 或恢复连接后用 `list_transfers`/`list_downloads` 核对。仅 `--timeout` 是 CLI 总预算，GUI 侧任务可能比 CLI 更晚结束。
- **模式在启动时固定**：MCP 长驻或 CLI 单次调用启动后不会因 GUI 开/关而热切换。先开 GUI 再用 CLI/MCP 才会附着；GUI 不在线时进入的 `local` 进程不会共享后续打开的 GUI 队列。`local` 下 CLI 一次性进程仍用默认 `wait=true` 防退出回收引擎；`attached` 下 CLI 退出不回收 GUI 任务。
- **平台/联调限制**：仅 Windows 实现命名管道附着；其他平台始终 `local`，没有 Unix socket。未做真实 GUI 进程联调，证据为本机命名管道集成测试（附着路由、并发、超时、回退、非法消息与凭据字段拒绝）；GUI 进程侧接线由 Rust 编译/单测与代码审查保证，不宣称已在真实账号/真实 GUI 上跑通。

**能力分组速查**（仓库内 `docs/AI_NATIVE.md` 有完整参数表）：
- `session`：`get_status` `get_quota` `refresh_session` `login_with_authorization` `import_legacy_config` `logout`
- `diagnostics`：`app_version` `get_app_paths` `get_security_info`
- `files`：`list_dir` `search_files` `create_folder` `rename_item` `move_items` `remove_items` `get_download_url` `get_preview` `share_list` `share_download_url`
- `recycle`：`recycle_list` `recycle_restore` `recycle_delete_forever` `recycle_clear`
- `files`：`list_dir` `create_folder` `rename_item` `move_items` `remove_items` `get_download_url` `share_list` `share_download_url`
- `share_manage`：`create_share` `list_shares` `revoke_shares`（我的分享管理；和 `files` 组的 `share_list` 解析他人分享链接不是一回事）
- `transfer`：`enqueue_upload` `list_transfers` `pause_transfer` `resume_transfer` `cancel_transfer` `retry_transfer` `clear_completed_transfers` `get_transfer_settings` `set_transfer_settings`
- `download`：`add_cloud_downloads` `add_url_downloads` `list_downloads` `pause_download` `resume_download` `remove_download` `retry_download` `pause_all_downloads` `resume_all_downloads` `restart_aria2_engine` `get_download_engine_status` `get_download_dir` `validate_download_dir` `set_download_dir`

## 参数约束（硬性）

- 严格按 `inputSchema` 传参；**未知参数、类型错误、缺必填项**会被直接拒绝（`ERR_PARAM` / `ERR_USAGE`）。不要猜测字段名。
- `domain` 仅允许 `personal_new` / `personal` / `family` / `group` / `share`；家庭/群组需配 `cloudId`，分享需配 `linkId`。
- `list_dir` 中 `folderId` 优先于 `path`；`path` 默认为 `/`。
- `search_files`：`keyword` 必填（去首尾空白后 1..=100 字符，拒绝控制字符）；`type` 仅 `all`/`folder`/`file`（默认 `all`），只过滤「每页服务端返回的原始行」，服务端始终按全类型计数——当前页可能为空而 `hasMore=true`，可继续翻页或切回 `all`；`page` 1..=10000（默认 1）、`pageSize` 1..=100（默认 50）。不支持时间/大小排序筛选；结果是全盘跨目录的，后续操作需用 `namePath`/`parentFileId` 定位所在目录。
- `get_download_url`：`remotePath` 与 `item` 二选一；`share_download_url` 需 `linkId` + `coId`。
- `get_preview`（只读）：`remotePath` 与 `item` 二选一；图片/音频/视频/PDF 返回临时预览直链（`mode=url`），文本/代码返回最多 512KB 文本（`mode=text`，超限 `truncated=true`），Office/WPS 与未知类型返回 `mode=none` + `reason`（需下载后用本地应用打开）。临时直链与文本勿写入日志或转发他人。
- `create_share`：`itemIds`（1..=50，仅 `personal_new` 域的文件/文件夹 contentID）、`expires`（`permanent`/`7d`/`1d`）、`password`（`auto` 需提取码、由服务端生成 / `none` 无需提取码），可选 `name`。成功后返回的 `linkUrl` 与 `passwd` 是敏感信息：仅在用户需要时展示或复制，不写日志。
- `list_shares`：`qryType` 1=我发出的（默认）、2=我收到的；`page` 从 1 开始；`pageSize` 1..=100（默认 100）；返回 `total`/`hasMore`/`items`。
- `revoke_shares`：`linkIds`（1..=50），逐条取消并返回 `total`/`succeeded`/`failed`/`allSucceeded`；部分失败按失败清单如实汇报，不要当成全部成功；取消不可恢复，先确认。
- 他人分享转存到我的云盘：当前未提供能力。
- `move_items` 需 `srcPaths`（数组）、`dstDir`、`copy`（布尔）；`remove_items` 需 `paths`（数组），仅 `personal_new` 域支持。
- `add_url_downloads` 仅接受 `http://` / `https://`；`add_cloud_downloads` 的 `items` 与 `remotePaths` 至少给一个；普通文件逐项取直链，`personal_new` 文件夹由 139 服务端打包为 ZIP 后再交给 aria2（混合选择合并为一个 ZIP，`gids` 只含 1 个任务；ZIP 生成可能耗时数十秒到数分钟，随后才出现在 `list_downloads`）；其它云盘域选择文件夹返回 `ERR_ARCHIVE_*`。两者均支持 `wait`（布尔）与 `timeoutMs`（默认 60000），CLI 未指定 `wait` 时默认 true。
- `remove_download` 只删任务，**永不删除本地文件**。
- 回收站 `recycle_*` 仅支持 `personal_new` 域（其它域 `ERR_UNSUPPORTED`），且只影响云端回收站、不删除本机文件。`recycle_list` 可选 `cursor`（上一页 `nextCursor`，首页不传）与 `pageSize`（1–100，默认 100），返回 `items`+`nextCursor`，`nextCursor` 为空表示没有更多。`recycle_restore` / `recycle_delete_forever` 必填非空字符串数组 `fileIds`；`recycle_clear` 无参数，清空整个回收站（含尚未加载的分页）。三者会同步等待服务端异步任务（内部轮询 `/hcy/task/get`，约 60 秒超时），返回 `taskId`/`status`/`taskType`/`failures`；`failures` 非空表示批内部分或全部失败，必须逐条汇报 `path`/`reason`，不能只报成功。**永久删除与清空不可恢复，执行前必须复述对象/影响并获得用户明确确认**；超时（`ERR_TIMEOUT`）时任务可能仍在服务端执行，先 `recycle_list` 核对再决定是否重试，不要盲目重复提交。
- `enqueue_upload` 的 `localPaths` 必须是本机绝对路径；`wait=true` 时 `timeoutMs` 默认 60000（上限 600000），超时返回 `timedOut=true` 而非报错。
- `set_transfer_settings` 的 `settings` 为对象，字段 camelCase：`downloadConcurrency` `uploadConcurrency` `defaultDownloadDir` `maxUploadBps` `maxDownloadBps`。
- Windows Git Bash 下传云盘根路径 `/` 需 `MSYS_NO_PATHCONV=1`，否则会被 MSYS 改写成 Git 目录；PowerShell/cmd 无此问题。

## 错误处理

| 错误码 | 含义 | AI 应对 |
|---|---|---|
| `ERR_AUTH` / `ERR_AUTH_EXPIRED` / `ERR_AUTH_COOKIE` | 未登录或凭据失效 | 先 `import_legacy_config`，失败再向用户索取授权 |
| `ERR_NOT_FOUND` | 路径或任务不存在 | 用 `list_dir` / `list_downloads` / `list_transfers` 重新定位 |
| `ERR_PARAM` / `ERR_SETTINGS_INVALID` / `ERR_NOT_DIR` | 参数或域非法 | 对照 `inputSchema` 修正，不要重试原参数 |
| `ERR_PATH_INVALID` / `ERR_PATH_NOT_WRITABLE` | 本地下载目录不可用 | 调 `validate_download_dir` 诊察，请用户换目录 |
| `ERR_NETWORK` | 网络/接口超时 | 可重试一次；仍失败告知用户检查网络 |
| `ERR_TIMEOUT` | 回收站任务在等待预算内未到终态（可能仍在服务端执行） | 先用 `recycle_list` 核对结果，再决定是否重试；不要宣称已成功或已失败 |
| `ERR_UNSUPPORTED` | 回收站仅支持 `personal_new` | 告知用户当前存储域不支持，不要重试 |
| `ERR_API` | 服务端业务失败（如任务 `Failed`、参数被拒、仍待真机复核的接口返回错误） | 原样向用户反馈服务端消息，不要假成功；核对后重试或改走官方页面 |
| `ERR_ARIA2_CONNECT` | 下载引擎未连接 | 调 `restart_aria2_engine`，确认 `aria2c.exe` 存在 |
| `ERR_TASK_START_FAILED` | 下载任务启动失败 | 检查 `failed` 明细与下载目录写权限 |
| `ERR_ARCHIVE_EMPTY` | 所选文件夹为空，无可打包内容 | 告知用户目录为空，无需处理 |
| `ERR_ARCHIVE_FAILED` / `ERR_ARCHIVE_TIMEOUT` | 139 服务端打包任务失败/超过 300s 未完成 | 如实转述 code/文案，可稍后重试或改选子目录 |
| `ERR_ARCHIVE_NO_TASK` / `ERR_ARCHIVE_NO_URL` / `ERR_ARCHIVE_BAD_RESPONSE` | 打包接口返回异常（无任务 ID/无 URL/结构异常） | 不要重复轮询，如实告知并附错误原文 |
| `ERR_ARCHIVE_DOMAIN` | 当前存储域不支持文件夹打包（仅 personal_new） | 提示用户切回个人云新版或进入文件夹选择文件 |
| `ERR_IPC_UNSUPPORTED` | 附着模式尝试了非队列能力，或 op 不在 49 项目录 | 不重试、不绕过；查 `mode`，改用 GUI 或退出 GUI 后重启无头进程 |
| `ERR_IPC_FORBIDDEN` | 请求夹带凭据字段（附着通道禁止） | 删除凭据字段；登录/凭据导入改在 GUI 或 `local` 模式完成 |
| `ERR_IPC_TIMEOUT` / `ERR_IPC_UNAVAILABLE` / `ERR_IPC_IO` | GUI IPC 超时、离线/退出/繁忙或读写失败 | 写操作结果可能未知，先核对 GUI 队列再决定是否重试；不要切换到本进程重复提交 |
| `ERR_IPC_VERSION` / `ERR_IPC_MALFORMED` / `ERR_IPC_BAD_REQUEST` | 协议版本或消息不合法 | 更新/重启匹配版本的 CLI/MCP；不要手写畸形请求 |
| `SMS_REQUIRED:<scene>` | 登录需短信验证 | 无头通道不支持交互式短信，引导用户走桌面 App 登录 |

CLI 退出码与错误码一一对应（见仓库内 `docs/AI_NATIVE.md` §3）；MCP 业务失败体现在 `isError=true` 与 content 中的 `{"op","error"}`。

## 典型使用示例

### 自然语言 → 工具编排

> 「帮我把云盘根目录里所有 mp4 下载到 D:\Videos，并发设成 8」

1. `get_status` → 确认已登录
2. `validate_download_dir {"path":"D:\\Videos"}` → 确认可写
3. `list_dir {"path":"/"}` → 筛选 `isDir=false` 且文件名以 `.mp4` 结尾的 `items`
4. `set_transfer_settings {"settings":{"downloadConcurrency":8}}` → 只传要改的字段（内部合并持久化）
5. `add_cloud_downloads {"items":[...],"dir":"D:\\Videos"}` → 返回 `gids`
6. `list_downloads` → 按 `gids` 汇报进度

> 「把 D:\report.docx 传到云盘 /docs 下，确认上传完」

1. `get_status`
2. `list_dir {"path":"/docs"}` → 确认目录存在（不存在则 `create_folder`）
3. `enqueue_upload {"localPaths":["D:\\report.docx"],"remoteDir":"/docs","wait":true,"timeoutMs":120000}`
4. 检查 `tasks[0].status == "completed"`；若 `failed` 非空则汇报 `error`

> 「把回收站里那个误删的旧报告还原回来」

1. `get_status` → 确认已登录且 `type == "personal_new"`
2. `recycle_list {"pageSize":100}` → 按 `name`/`trashedAt` 匹配条目；未找到时用 `nextCursor` 作为 `cursor` 继续翻页
3. 向用户确认目标名称后 `recycle_restore {"fileIds":["<fileId>"]}` → 检查返回的 `status` 与 `failures`（为空表示全部提交成功）
4. `recycle_list` 复核该条目已不在回收站（还原后应回到原目录）

> 「把回收站清空」

1. 先说明「清空会永久删除回收站内全部项目且不可恢复，不影响本机文件」，取得用户明确确认
2. `recycle_clear {}` → 检查 `status`/`failures`；`failures` 非空则逐条汇报
3. `recycle_list` 复核剩余项目（仍有剩余则如实说明未完全清空）
> 「把云盘里的 `/docs/report.docx` 生成一个 7 天有效、带提取码的分享链接；再帮我看看我发出的分享」

1. `get_status` → 确认已登录
2. `list_dir {"path":"/docs"}` → 取 `report.docx` 的 contentID
3. 向用户确认创建分享；`create_share {"itemIds":["<contentID>"],"expires":"7d","password":"auto"}` → 将返回的 `linkUrl`/`passwd` 仅展示给用户，不入日志
4. `list_shares {"qryType":1,"page":1}` → 核对新分享是否已出现在“我发出的”列表

> 「取消我发出的那条分享 `<linkID>`」

1. 先向用户复述将取消的分享名称与影响（链接立即失效且不可恢复）并确认
2. `revoke_shares {"linkIds":["<linkID>"]}` → 检查 `allSucceeded`；若 `failed` 非空，逐条列出失败原因，不要宣称成功
3. `list_shares {"qryType":1,"page":1}` → 复核列表

### CLI 命令

```bash
pannext-cli --help
pannext-cli ops --compact
pannext-cli get_status --compact
pannext-cli import_legacy_config --compact
pannext-cli get_quota
pannext-cli list_dir --path /
pannext-cli search_files --keyword 报告 --type all --page 1 --pageSize 20
pannext-cli get_download_url --remotePath /docs/report.docx
pannext-cli add_url_downloads --urls https://example.com/a.zip
pannext-cli list_downloads
pannext-cli list_shares --qryType 1 --page 1
pannext-cli create_share --itemIds '["<contentID>"]' --expires 7d --password auto
pannext-cli revoke_shares --linkIds '["<linkID>"]'
pannext-cli enqueue_upload --localPaths D:\report.docx --remoteDir /docs --wait true
pannext-cli set_transfer_settings --json '{"settings":{"downloadConcurrency":8,"uploadConcurrency":4}}'
pannext-cli recycle_list --pageSize 50
pannext-cli recycle_restore --fileIds fileId1 --fileIds fileId2
pannext-cli recycle_delete_forever --fileIds fileId1
pannext-cli recycle_clear
```

### MCP 调用

```json
{"jsonrpc":"2.0","id":1,"method":"tools/list"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_dir","arguments":{"path":"/"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"enqueue_upload","arguments":{"localPaths":["D:\\report.docx"],"remoteDir":"/docs","wait":true}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"recycle_list","arguments":{"pageSize":50,"cursor":"<nextCursor>"}}}
```

## 安全边界

- 仅操作使用者本人的中国移动云盘账号；不做中间人代理、不装自签证书。
- 凭据由 Windows DPAPI 加密存储于 `%APPDATA%\139PanNext\credential.bin`；`~/.cmcc139.json` 只读导入、绝不覆盖。
- AI 不得在日志、回复或代码中输出 Authorization / Cookie 明文；不得在未经用户确认时执行删除、移动、取消任务或更改下载目录。
- 永久删除（`recycle_delete_forever`）与清空回收站（`recycle_clear`）不可恢复；未经用户明确确认不得调用。`recycle_restore` 也应先确认目标，避免还原错项。
- 分享链接与提取码属于访问凭据：仅在用户明确需要时展示或复制，不写入日志/错误/对话历史；`create_share` 的结果按用户要求最小化展示。取消分享前须确认目标。
- 交互式浏览器登录与打开资源管理器需要 GUI，不在 CLI/MCP 暴露。
