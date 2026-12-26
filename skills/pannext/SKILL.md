---
name: pannext
description: 通过 139PanNext CLI 或 MCP 管理中国移动云盘（139 云盘）——列目录、查容量、获取直链、分享链接读取、移动/重命名/删除、上传本地文件、aria2 下载管理、传输并发与限速设置。当用户提到「139 云盘 / 中国移动云盘 / 139PanNext / 云盘文件 / 上传下载 / 直链 / 分享链接」并希望由 AI 直接执行时使用。
---

# 139PanNext AI 原生能力 Skill

让 AI 助手用自然语言编排中国移动云盘操作。能力来自 `139PanNext` 的 Rust 核心（与桌面 App 共享 DPAPI 凭据），有两条等价调用通道：`pannext-cli`（命令行）与 `pannext-mcp`（MCP stdio 工具）。

## 适用场景与触发条件

- 用户要求查询/浏览/搜索 139 云盘文件、容量、目录结构
- 用户要求获取云盘文件直链、解析分享链接（`linkId`/`password`）
- 用户要求新建文件夹、重命名、移动/复制、删除（移入回收站）
- 用户要求把本地文件或 HTTP/HTTPS 直链下载到本机、查看/暂停/恢复/重试下载任务
- 用户要求上传本地文件到云盘、调整上传/下载并发与限速、更改默认下载目录
- 用户要求登录态导入、会话刷新、查看登录状态

**不触发**：其他网盘（115/夸克/百度）、与 139 云盘无关的下载器或文件操作。

## 核心工作流

1. **确认登录态**：先 `get_status`（只读）。若 `loggedIn=false`，优先 `import_legacy_config`（只读导入 `~/.cmcc139.json`，不覆盖原文件），失败再请用户提供 Authorization 并调用 `login_with_authorization`。不要在对话中回显凭据。
2. **发现能力（MCP 通道）**：首次调用 `tools/list` 获取 43 个工具的 `inputSchema`；CLI 通道用 `pannext-cli ops` 或 `pannext-cli help <能力名>`。
3. **只读探查**：写操作前先 `list_dir` 定位目标路径/`folderId`、确认 `isDir` 与 `domain`；下载前用 `validate_download_dir` 校验本地目录。
4. **编排执行**：严格按 `inputSchema` 传参；破坏性操作（删除、移动、取消/移除任务）先向用户复述目标并确认；批量操作返回 `BatchOpResult`，需检查 `failed` 数组而不是只看 HTTP 成功。
5. **结果核验**：写操作后用对应只读工具复核（`list_dir` / `list_downloads` / `list_transfers` / `get_status`）。

## 工具选择

| 场景 | 推荐通道 | 理由 |
|---|---|---|
| AI 助手已配置 MCP | MCP 工具 | 结构化 schema、会话内复用 aria2 与上传队列、无需拼命令行 |
| 脚本、批处理、CI、无 MCP 的助手 | CLI | 退出码明确、JSON 信封、易管道处理 |
| 需要同步等上传完成 | CLI `--wait true` 或 MCP `enqueue_upload` + `list_transfers` 轮询 | 上传队列在进程内，CLI 一次性进程不加 `--wait` 会立即返回 |
| 下载后轮询进度 | MCP `add_*_downloads`（默认 `wait=false`）获取 `gids` → `list_downloads` 按 gid 过滤；CLI 一次性进程默认 `wait=true` 同步等待完成并返回 `tasks`/`timedOut` | 下载是异步的，CLI 退出会回收 aria2，故默认等待 |

**能力分组速查**（仓库内 `docs/AI_NATIVE.md` 有完整参数表）：
- `session`：`get_status` `get_quota` `refresh_session` `login_with_authorization` `import_legacy_config` `logout`
- `diagnostics`：`app_version` `get_app_paths` `get_security_info`
- `files`：`list_dir` `create_folder` `rename_item` `move_items` `remove_items` `get_download_url` `share_list` `share_download_url`
- `share_manage`：`create_share` `list_shares` `revoke_shares`（我的分享管理；和 `files` 组的 `share_list` 解析他人分享链接不是一回事）
- `transfer`：`enqueue_upload` `list_transfers` `pause_transfer` `resume_transfer` `cancel_transfer` `retry_transfer` `clear_completed_transfers` `get_transfer_settings` `set_transfer_settings`
- `download`：`add_cloud_downloads` `add_url_downloads` `list_downloads` `pause_download` `resume_download` `remove_download` `retry_download` `pause_all_downloads` `resume_all_downloads` `restart_aria2_engine` `get_download_engine_status` `get_download_dir` `validate_download_dir` `set_download_dir`

## 参数约束（硬性）

- 严格按 `inputSchema` 传参；**未知参数、类型错误、缺必填项**会被直接拒绝（`ERR_PARAM` / `ERR_USAGE`）。不要猜测字段名。
- `domain` 仅允许 `personal_new` / `personal` / `family` / `group` / `share`；家庭/群组需配 `cloudId`，分享需配 `linkId`。
- `list_dir` 中 `folderId` 优先于 `path`；`path` 默认为 `/`。
- `get_download_url`：`remotePath` 与 `item` 二选一；`share_download_url` 需 `linkId` + `coId`。
- `create_share`：`itemIds`（1..=50，仅 `personal_new` 域的文件/文件夹 contentID）、`expires`（`permanent`/`7d`/`1d`）、`password`（`auto` 需提取码、由服务端生成 / `none` 无需提取码），可选 `name`。成功后返回的 `linkUrl` 与 `passwd` 是敏感信息：仅在用户需要时展示或复制，不写日志。
- `list_shares`：`qryType` 1=我发出的（默认）、2=我收到的；`page` 从 1 开始；`pageSize` 1..=100（默认 100）；返回 `total`/`hasMore`/`items`。
- `revoke_shares`：`linkIds`（1..=50），逐条取消并返回 `total`/`succeeded`/`failed`/`allSucceeded`；部分失败按失败清单如实汇报，不要当成全部成功；取消不可恢复，先确认。
- 他人分享转存到我的云盘：当前未提供能力。
- `move_items` 需 `srcPaths`（数组）、`dstDir`、`copy`（布尔）；`remove_items` 需 `paths`（数组），仅 `personal_new` 域支持。
- `add_url_downloads` 仅接受 `http://` / `https://`；`add_cloud_downloads` 的 `items` 与 `remotePaths` 至少给一个，且不能对目录取直链；两者均支持 `wait`（布尔）与 `timeoutMs`（默认 60000），CLI 未指定 `wait` 时默认 true。
- `remove_download` 只删任务，**永不删除本地文件**。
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
| `ERR_ARIA2_CONNECT` | 下载引擎未连接 | 调 `restart_aria2_engine`，确认 `aria2c.exe` 存在 |
| `ERR_TASK_START_FAILED` | 下载任务启动失败 | 检查 `failed` 明细与下载目录写权限 |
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
pannext-cli get_download_url --remotePath /docs/report.docx
pannext-cli add_url_downloads --urls https://example.com/a.zip
pannext-cli list_downloads
pannext-cli list_shares --qryType 1 --page 1
pannext-cli create_share --itemIds '["<contentID>"]' --expires 7d --password auto
pannext-cli revoke_shares --linkIds '["<linkID>"]'
pannext-cli enqueue_upload --localPaths D:\report.docx --remoteDir /docs --wait true
pannext-cli set_transfer_settings --json '{"settings":{"downloadConcurrency":8,"uploadConcurrency":4}}'
```

### MCP 调用

```json
{"jsonrpc":"2.0","id":1,"method":"tools/list"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_dir","arguments":{"path":"/"}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"enqueue_upload","arguments":{"localPaths":["D:\\report.docx"],"remoteDir":"/docs","wait":true}}}
```

## 安全边界

- 仅操作使用者本人的中国移动云盘账号；不做中间人代理、不装自签证书。
- 凭据由 Windows DPAPI 加密存储于 `%APPDATA%\139PanNext\credential.bin`；`~/.cmcc139.json` 只读导入、绝不覆盖。
- AI 不得在日志、回复或代码中输出 Authorization / Cookie 明文；不得在未经用户确认时执行删除、移动、取消任务或更改下载目录。
- 分享链接与提取码属于访问凭据：仅在用户明确需要时展示或复制，不写入日志/错误/对话历史；`create_share` 的结果按用户要求最小化展示。取消分享前须确认目标。
- 交互式浏览器登录与打开资源管理器需要 GUI，不在 CLI/MCP 暴露。
