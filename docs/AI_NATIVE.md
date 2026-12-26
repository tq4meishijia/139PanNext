# 139PanNext AI 原生改造说明

> 目标：在不改动桌面 GUI 的 49 个 Tauri handler、Vue 前端与 IPC 契约的前提下，把中国移动云盘核心能力暴露给 AI 助手，通过自然语言理解、编排、调用。F16 在桌面 GUI 内增加一个仅本机当前用户可连接的任务队列 IPC 服务，使 CLI/MCP 能在 GUI 运行时附着到同一队列；队列以外的能力不转发，见第 7 节。

## 1. 架构与改动范围

```text
                     ┌──────────────────────────────────────────┐
                     │ 现有桌面 App（pannext.exe，Tauri 2 + Vue） │  UI/命令不变
                     │  49 个 handler / src/api/*.ts / UI       │
                     └───────────────────┬──────────────────────┘
                                         │ 共享（只读/写）
          %APPDATA%\139PanNext\settings.json + accounts\*.bin (DPAPI 多账号，旧 credential.bin 自动迁移)
                                         │
        ┌────────────────────────────────┴───────────────────────────────┐
        │  AppState → CmccClient / Aria2Manager / UploadManager           │  既有 Rust 核心
        └──────────────┬────────────────────────────────┬────────────────┘
                       │                                │
              ┌────────▼─────────┐              ┌───────▼────────┐
              │ src-tauri/src/ai/ │  49 个能力    │  ai::dispatch() │
              │ catalog + 参数校验 + 错误码映射   └───────┬────────┘
              └────────┬─────────┘                      │
            ┌──────────┴───────────┐          ┌─────────┴──────────┐
            │ pannext-cli.exe      │          │ pannext-mcp.exe    │
            │ 参数解析 / JSON 信封  │          │ MCP stdio 服务     │
            └──────────┬───────────┘          └─────────┬──────────┘
                       └────────── AI 助手 / Skill ──────┘
```

新增文件：

| 文件 | 作用 |
|---|---|
| `src-tauri/src/ai/mod.rs` | 能力目录（49 项）、JSON Schema、参数校验、`AiContext::dispatch`、错误码映射 |
| `src-tauri/src/ai/cli.rs` | CLI 参数解析、帮助文本、JSON/文本输出 |
| `src-tauri/src/ai/mcp.rs` | MCP JSON-RPC 2.0 over stdio 服务端 |
| `src-tauri/src/queue_ipc.rs` | F16 队列 IPC 协议、Windows 命名管道服务/客户端、附着探测与安全过滤 |
| `src-tauri/src/bin/pannext-cli.rs` | CLI 入口 |
| `src-tauri/src/bin/pannext-mcp.rs` | MCP 入口 |
| `src-tauri/tests/ai_native.rs` | 8 项 Rust 集成/二进制冒烟测试 |
| `src-tauri/tests/queue_ipc.rs` | 10 项 F16 本地命名管道端到端测试（只使用随机测试管道与假数据目录） |
| `scripts/test_ai_native.py` | CLI/MCP/Skill 全量回归脚本（本地 HTTP 夹具，断言计数以脚本输出为准） |
| `skills/pannext/SKILL.md` | AI Skill（触发条件、工作流、工具选择、约束与示例） |
| `docs/AI_NATIVE.md` | 本文档 |

初版改造涉及：`src-tauri/Cargo.toml`（新增 2 个 bin）、`src-tauri/src/lib.rs`（注册 AI 模块；F16 另在 setup 启动、退出清理时停止队列 IPC 服务）、`src-tauri/src/commands/download.rs`（抽出 `add_url_items` 内部函数供复用，命令行为不变）。F16 还修改了 `ai/{mod,cli,mcp}.rs` 以增加附着模式和 `mode` 标记；不涉及 Vue、Tauri 命令签名或 `docs/IPC_CONTRACT.md` 中的桌面 WebView IPC 契约。

## 2. 能力目录（49 项）

| 分组 | 能力名 | 说明 |
|---|---|---|
| session | `get_status` `get_quota` `refresh_session` `login_with_authorization` `import_legacy_config` `logout` | 会话与容量；与桌面 App 共享多账号 DPAPI 凭据库，默认使用索引中的当前账号。`refresh_session` 只把轮换后的授权写回当前账号自己的密文；`login_with_authorization` 保存/切入凭据对应账号；`logout` 仅退出并移除当前账号（其他已保存账号保留）。存在未完成传输或登录进行中时拒绝切换账号（`ERR_ACCOUNT_TASKS_ACTIVE` / `ERR_ACCOUNT_LOGIN_BUSY`） |
| diagnostics | `app_version` `get_app_paths` `get_security_info` | 版本、路径与安全信息 |
| files | `list_dir` `search_files` `create_folder` `rename_item` `move_items` `remove_items` `get_download_url` `get_preview` `share_list` `share_download_url` | 目录浏览、全盘关键词搜索、增删改移、直链、预览与分享 |
| recycle | `recycle_list` `recycle_restore` `recycle_delete_forever` `recycle_clear` | F01 回收站（仅 `personal_new` 域）：列表分页（`cursor`/`pageSize`，默认 100）、还原、永久删除、清空；后三者提交后轮询 `/hcy/task/get` 到终态。`failures` 如实返回批内失败明细；永久删除/清空不可恢复，且其精确请求字段仍待真机复核，服务端报错会原样返回，不假成功 |
| files | `list_dir` `create_folder` `rename_item` `move_items` `remove_items` `get_download_url` `share_list` `share_download_url` | 目录浏览、增删改移、直链与分享 |
| share_manage | `create_share` `list_shares` `revoke_shares` | **我的分享管理**（区别于 `share_list` 解析他人分享链接）：创建分享、列出我发出/收到的分享、取消分享；请求按官方网页端实测字段构造，真机实测受客观条件限制（见 `src-tauri/src/protocol/share_manage_api.rs` 模块注释） |
| transfer | `enqueue_upload` `list_transfers` `pause_transfer` `resume_transfer` `cancel_transfer` `retry_transfer` `clear_completed_transfers` `get_transfer_settings` `set_transfer_settings` | 上传队列与传输设置；`enqueue_upload` 支持 `wait=true` 同步等待 |
| download | `add_cloud_downloads` `add_url_downloads` `list_downloads` `pause_download` `resume_download` `remove_download` `retry_download` `pause_all_downloads` `resume_all_downloads` `restart_aria2_engine` `get_download_engine_status` `get_download_dir` `validate_download_dir` `set_download_dir` | aria2 下载管理；引擎自动拉起；`add_*_downloads` 支持 `wait`/`timeoutMs`，CLI 一次性进程默认 `wait=true`（MCP 默认 `false` 可轮询）；`add_cloud_downloads` 的 `items`/`remotePaths` 可包含文件夹（仅 `personal_new`，见下方说明） |

**文件夹打包下载（F03）**：`add_cloud_downloads` 传入 `personal_new` 文件夹（`items` 中 `isDir=true`，或 `remotePaths` 解析为目录）时，后端不再逐项报“不能对目录取下载链接”，而是把本次所选内容（文件夹 + 文件）作为一个整体调用 139 官方网页同款接口 `POST {host}/file/archiveFiles`（体 `{fileIds, name}`）；有 `data.url` 直接用，否则以 `data.taskId` 每 1s 轮询 `POST {host}/task/get`（最多 300s）。拿到 ZIP 直链后作为一个普通 Cloud 下载任务交给 aria2（`out` 为清洗后的 `<文件夹名>.zip`，同名自动追加 ` (1)` 不覆盖本地文件），`gids` 返回 1 个；`wait=true`/`list_downloads` 用法与普通下载一致。空文件夹返回 `ERR_ARCHIVE_EMPTY`；其它存储域返回 `ERR_ARCHIVE_DOMAIN`；服务端失败返回 `ERR_ARCHIVE_FAILED`（透传 code/文案）；超时 `ERR_ARCHIVE_TIMEOUT`；任务成功但无 URL 为 `ERR_ARCHIVE_NO_URL`；仅桌面端另有 `cancel_archive_download`/`requestId` 取消（CLI 一次性进程退出即回收引擎与进程内轮询）。所有错误以 `ERR_` 开头并以 `{"op","error"}` 返回。证据等级：官方前端静态 JS 核对，未经真实账号联调。

**不在无头能力内的交互式流程**：浏览器/WebView2 登录（`login_embedded_start`、`login_external_start`、`get_login_progress`）与 `open_local_path`（打开资源管理器）需要 GUI，CLI/MCP 不暴露。无头登录请用 `import_legacy_config` 或 `login_with_authorization`。

### 全盘搜索 `search_files`

跨目录关键词搜索（不限当前目录），走中国移动云盘 `POST https://search-njs.yun.139.com/search/SearchFile`（`conditions.keyword` + `type:0`、`owner`、`showInfo.returnTotalCountFlag:true`、`sortInfos:[]`、`startNum`/`stopNum`）。只读，仅覆盖 `personal_new` 域的登录态。

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `keyword` | string | 是 | 去首尾空白后 1..=100 字符；拒绝控制字符；中文与特殊字符原样发送（不转义、不剔除） |
| `type` | string | 否 | `all`（默认）/ `folder`（仅文件夹）/ `file`（仅文件）；在「每页服务端返回的原始行」上过滤，**服务端始终按全类型查询与计数**，不传服务端类型参数 |
| `page` | integer | 否 | 页码，1..=10000（默认 1）；换算为 `startNum=(page-1)*pageSize+1`、`stopNum=page*pageSize` |
| `pageSize` | integer | 否 | 每页数量 1..=100（默认 50） |

返回 `SearchFilesResult`：`keyword`、`page`、`pageSize`、`startNum`、`stopNum`、`total`（`totalExact=false` 时为已见条目的保守推算值）、`count`、`hasMore`、`totalExact`、`typeFilter`、`items[]`。条目字段：`id`（`fileId`）、`name`、`isDir`（`type` 字符串 `"2"` 视为文件夹）、`type`、`category`、`parentFileId`、`namePath`、`idPath`，以及可选 `size`/`updated`。

边界语义：`total`/`count` 缺失、负数或与页内行数不一致时按已见条目与是否满页保守推断 `total` 与 `hasMore`；`rows` 中缺少身份字段（`fileId` 与路径均无）的条目被丢弃；空关键词、纯空白或超长/含控制字符的输入在发请求前被拒绝（`ERR_PARAM`）。接口不支持时间、大小等排序/筛选，未伪造对应参数；类型筛选可能让当前页为空而 `hasMore` 仍为真，可继续翻页或切回 `all`。错误信息不包含账号手机号或签名串。

**`get_preview`（只读）**：参数 `{ remotePath?, item?, domain? }`（`remotePath` 与 `item` 二选一，同 `get_download_url`）。返回 `PreviewInfo`：`kind`（`image`/`audio`/`video`/`pdf`/`text`/`office`/`unsupported`）、`mode`（`url`/`text`/`none`）、`name`、`size`，以及按 `mode` 附带的字段——`url` 模式的临时签名直链、`text` 模式的 `text`/`truncated`/`maxBytes`/`encoding`/`lossy`，或 `none` 模式的 `reason`。图片/音频/视频/PDF 返回临时直链；文本/代码由后端最多抓取 512KB（超限时 `truncated=true`，UTF-8 lossy 解码）；二进制文件、Office/WPS 与未知类型只返回 `mode=none` 与原因，不会伪造预览。注意：`url`/`text` 属临时内容，不要落盘到日志或分享给第三方，也不要把它当作下载直链缓存复用。

## 3. CLI 用法

### 构建

```bash
cd src-tauri
cargo build --release --bin pannext-cli --bin pannext-mcp
cd ..
# 产物：src-tauri/target/release/pannext-cli.exe、pannext-mcp.exe
# 下载功能需要同目录存在 aria2c.exe（npm run tauri build 会自动放置，或运行 npm run ensure-aria2 后拷贝）
```

以下示例均在项目根目录执行；若已把 `src-tauri/target/release` 加入 PATH，可省略路径前缀。

### 全局选项

| 选项 | 说明 |
|---|---|
| `-h, --help` / `help [能力名]` | 总帮助 / 单个能力参数说明 |
| `-V, --version` | 版本号 |
| `ops` | 输出 49 个能力的名称、分组、描述、只读标记与 `inputSchema` |
| `--data-dir <PATH>` | 覆盖数据目录（默认 `%APPDATA%\139PanNext`；环境变量 `PANNEXT_DATA_DIR` 同效，便于测试隔离） |
| `--format json\|text` | 输出格式，默认 `json` |
| `--compact` | JSON 单行输出 |
| `--timeout <MS>` | 单次操作超时，默认 120000；附着模式下传给 GUI 作为处理预算，客户端另留 2500 ms 传输余量，CLI 总预算仍为 `--timeout` |

### 参数写法

`--key value`、`--key=value`、`--json '{"key": ...}'` 三种可混用（`--key` 覆盖 `--json`）。布尔开关支持 `--copy`（=true）、`--copy=false`。数组参数可重复写 `--paths a --paths b`，或 `--paths '["a","b"]'`，或 `--json '{"paths":["a","b"]}'`。

> **Windows Git Bash 注意**：把云盘根路径 `/` 作为参数时，MSYS 会自动把它改写成 Git 安装目录（`--path=/` 同样受影响）。请用 `MSYS_NO_PATHCONV=1 src-tauri/target/release/pannext-cli.exe list_dir --path /`，或改用 PowerShell / cmd。

### 机器可读输出信封（默认 `--format json`）

```json
{
  "ok": true,
  "op": "get_status",
  "mode": "local",
  "data": { "loggedIn": true, "accountMasked": "137****3062", "type": "personal_new" },
  "error": null,
  "duration_ms": 2
}
```

能力调用（成功与失败）的 JSON 信封含 `mode`：`local` 表示本进程独立执行，`attached` 表示已附着到桌面 GUI。上例是 `local` 模式；`get_status` 不属于队列操作，GUI 在线时以附着模式调用会返回 `ERR_IPC_UNSUPPORTED`，而不是在 CLI 进程偷偷访问账号或启动引擎。失败时 `ok=false`、`data=null`，`error={"code":"ERR_AUTH","message":"...","exit_code":4}`，始终输出到 stdout；stderr 同时打印简短 `ERROR [CODE] message`。`ops` 命令同样使用该信封，`data` 为能力数组（不含 `mode`）；`--format text` 不输出 `mode`，脚本应使用默认 JSON 格式判断执行位置。

### 退出码

| 码 | 含义 | 典型错误码 |
|---|---|---|
| 0 | 成功 | — |
| 1 | 其他业务错误 | `ERR_API` `ERR_CONFIG` |
| 2 | 用法错误 | `ERR_USAGE` |
| 3 | 未知能力 | `ERR_UNKNOWN_OP` |
| 4 | 认证失败/过期/需短信 | `ERR_AUTH` `ERR_AUTH_EXPIRED` `ERR_AUTH_COOKIE` `SMS_REQUIRED` |
| 5 | 目标不存在 | `ERR_NOT_FOUND` |
| 6 | 参数、路径或存储域非法 | `ERR_PARAM` `ERR_SETTINGS_INVALID` `ERR_PATH_INVALID` `ERR_PATH_NOT_WRITABLE` `ERR_NOT_DIR` |
| 7 | 网络错误 | `ERR_NETWORK` |
| 10 | 下载引擎错误 | `ERR_ARIA2_CONNECT` `ERR_TASK_STATE` |
| 11 | 下载任务启动失败 | `ERR_TASK_START_FAILED` |
| 12 | 超时 | `ERR_TIMEOUT` |

### 示例

```bash
CLI=src-tauri/target/release/pannext-cli.exe
"$CLI" --help
"$CLI" help list_dir
"$CLI" ops --compact
"$CLI" get_status --compact
"$CLI" import_legacy_config --compact
"$CLI" get_quota
MSYS_NO_PATHCONV=1 "$CLI" list_dir --path /
"$CLI" list_dir --json '{"path":"/","domain":"personal_new"}'
"$CLI" search_files --keyword 报告 --type all --page 1 --pageSize 50
"$CLI" search_files --json '{"keyword":"报告","type":"folder","page":2,"pageSize":20}'
"$CLI" get_download_url --remotePath /test/a.zip
"$CLI" add_url_downloads --urls https://example.com/a.zip
"$CLI" list_downloads
"$CLI" list_shares --qryType 1 --page 1
"$CLI" create_share --itemIds '["<contentID>"]' --expires 7d --password auto
"$CLI" revoke_shares --linkIds '["<linkID>"]'
"$CLI" enqueue_upload --localPaths C:\tmp\a.txt --remoteDir / --wait true --timeout 120000
"$CLI" set_transfer_settings --json '{"settings":{"downloadConcurrency":8,"uploadConcurrency":4}}'
"$CLI" recycle_list --pageSize 50
"$CLI" recycle_restore --fileIds fileId1 --fileIds fileId2
"$CLI" recycle_delete_forever --fileIds fileId1
"$CLI" recycle_clear
```

> 上述 `CLI=...` 与 `"$CLI"` 为 Bash 语法；PowerShell 请使用 `$CLI = "src-tauri/target/release/pannext-cli.exe"` 与 `& $CLI ...`。

## 4. MCP Server 用法

### 接入配置

在 MCP 客户端配置（如 WorkBuddy `~/.workbuddy/mcp.json`、Claude Desktop、Cursor）中加入：

```json
{
  "mcpServers": {
    "139pannext": {
      "command": "<项目路径>/src-tauri/target/release/pannext-mcp.exe",
      "args": ["--stdio"],
      "env": { "PANNEXT_DATA_DIR": "<可选：自定义数据目录>" }
    }
  }
}
```

独立运行验证：`src-tauri/target/release/pannext-mcp.exe --data-dir C:\tmp\pannext-mcp-test`（仅 stdio 通信，stdout 严禁输出调试日志）。

### 协议契约

- 协议：MCP `2024-11-05`，JSON-RPC 2.0 / newline-delimited JSON（每行一条消息）。
- `initialize` → `{protocolVersion, capabilities:{tools:{listChanged:false}}, serverInfo:{name:"139pannext",version}, instructions}`；`notifications/initialized` 无响应。
- `ping` → `{}`；`resources/list` → `{"resources":[]}`；`prompts/list` → `{"prompts":[]}`。
- `tools/list` → 49 个工具，每个包含 `name`、`description`（含分组、只读/写操作标记、参数说明）、`inputSchema`（`additionalProperties:false`）。
- `tools/call` → 参数 `{name, arguments}`；成功返回 `content:[{type:"text",text:"<JSON data>"}], isError:false`；业务失败返回 `isError:true` 且 `text` 为 `{"op":...,"error":{"code","message","exit_code"}}`。
- 附着模式由 MCP 进程启动时决定：`initialize.instructions` 会写明当前为 `attached` 或 `local`；每次 `tools/call` 的 `result._meta.mode` 也给出同样标记（成功与业务失败均有）。MCP 长驻期间不重新探测或热切换模式。
- JSON-RPC 错误仅用于协议层：`-32700` 解析错误、`-32600` 非法请求、`-32601` 未知方法、`-32602` 未知工具或 `arguments` 非对象。

### 示例请求/响应

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_dir","arguments":{"path":"/"}}}
```
```json
{"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"{\"path\":\"/\",\"folderId\":\"...\",\"domain\":\"personal_new\",\"items\":[...],\"quota\":null}"}],"isError":false}}
```

## 5. Skill

[`skills/pannext/SKILL.md`](../skills/pannext/SKILL.md) 为 AI 提供触发条件、工作流、工具选择与组合示例。安装到用户级技能目录即可在 AI 助手中自动生效（Git Bash）：

```bash
cp -r skills/pannext ~/.workbuddy/skills/pannext
```

Windows 路径为 `%USERPROFILE%\.workbuddy\skills\pannext`。Skill 内容以 `ai::catalog()` 为准，能力增删时同步更新 `SKILL.md` 的分组与示例。项目整体说明见 [`README.md`](../README.md)。

## 6. 约束与边界

0. **我的分享管理（`share_manage`）**：`create_share` 仅支持 `personal_new` 域，`itemIds` 1..=50 项（去空白、去重），`expires` 仅 `permanent` / `7d` / `1d`，`password` 仅 `auto`（需提取码，服务端生成）/ `none`（无需提取码），可选 `name` 缺省为“分享文件”；成功结果含 `linkUrl` 与 `passwd`，**属于敏感信息，仅在用户明确需要时展示/复制，不得写入日志**。`list_shares` 的 `qryType`：1=我发出的（默认）、2=我收到的，`page` 从 1 开始，`pageSize` 1..=100（默认 100），返回 `total` / `hasMore` / `items`；我收到的分享在列表中的链接与提取码可能为空，仅按服务端返回展示，不臆造。`revoke_shares` 的 `linkIds` 1..=50，后端逐个调用 `delOutLink` 并汇总为 `{total,succeeded,failed:[{linkId,error}],allSucceeded}`——**部分失败不是整体成功**，必须如实汇报失败项与原因。取消分享不可恢复，执行前须向用户确认目标。他人分享“转存到我的云盘”当前未提供能力。
1. **凭据不跨队列 IPC、任务单一所有者**：CLI/MCP 与桌面 App 仍各自读取同一数据目录的 DPAPI 凭据与设置，但凭据不通过队列 IPC 传输。桌面 GUI 运行时是唯一队列所有者：同一数据目录的 CLI/MCP 启动时探测到 GUI 端点在监听，即进入 `attached` 模式，只把第 7 节列出的任务/传输设置操作转发给 GUI，由 GUI 的 `AppState` 执行；附着方不恢复持久队列、不启动上传调度、不创建 aria2。GUI 端点明确不存在时保持 `local` 独立进程模式，行为同下段；若端点存在但繁忙、超时、权限错误或握手异常，则进入 `attached` 但不转发、不启动本地引擎，宁可报错也不抢占队列。模式在 CLI 单次调用 / MCP 进程启动时固定，不会因 GUI 随后启动或退出而热切换；需要独立模式时请先退出 GUI 再启动新的 CLI 调用或 MCP 进程。详见第 7 节。
   - `local` 模式下 CLI/MCP 不共享 GUI 队列：CLI 为一次性进程，`enqueue_upload` 需 `--wait true` 同步等待上传，`add_*_downloads` 默认 `wait=true` 同步等待下载（也可显式 `--wait false` 仅提交，但 CLI 退出会回收 aria2，随后无法由另一个进程继续该任务）；MCP 长驻 `local` 进程默认 `wait=false`，可用 `list_downloads` / `list_transfers` 轮询。附着模式下 CLI 默认的 `wait=true` 只是通过 IPC 等 GUI 返回，任务本身留在 GUI 队列，CLI 退出不会取消它。
2. **凭据安全**：仅通过 DPAPI 密文持久化；`login_with_authorization` 的入参可能出现在 AI 对话/进程参数中，优先使用 `import_legacy_config` 或 `login_with_authorization` 后立即 `get_status` 核验，不要在日志中回显 authorization。
3. **破坏性操作**：`remove_items`（移入回收站）、`move_items`、`cancel_transfer`、`remove_download` 属于写操作，Skill 要求 AI 执行前向用户确认目标路径。契约硬约束：`remove_download` 永不删除本地文件。
4. **目录与引擎**：下载前 `validate_download_dir` 校验路径；`add_*_downloads` 自动启动 aria2，需保证 `aria2c.exe` 位于程序同目录或 `src-tauri/binaries/`。
5. **参数严格校验**：未知参数、类型错误、缺少必填参数均在调用云端 API 前被拒绝（`ERR_PARAM` / `ERR_USAGE`），避免 AI 拼写错误造成副作用。
6. **回收站（F01）**：`recycle_*` 仅支持 `personal_new` 域，其它域（`personal`/`family`/`group`/`share`）返回 `ERR_UNSUPPORTED`。`recycle_restore`/`recycle_delete_forever` 必填非空 `fileIds`；`recycle_clear` 无参数，会清空整个回收站（包括尚未加载的分页）。三者同步等待服务端异步任务：任务 `Failed`/业务失败返回 `ERR_API`，等待超时返回 `ERR_TIMEOUT`（任务可能仍在服务端执行，重试前先 `recycle_list` 核对），批内部分失败保留在返回的 `failures[]` 中。所有操作只影响云端回收站，不删除本机文件；永久删除与清空不可恢复，AI 必须先向用户确认。
7. **我的分享能力边界**：`create_share` / `revoke_shares` 为写操作；`list_shares` 为只读。`share_list` 仍用于解析外部分享链接，和 `list_shares`（我的分享）不是同一能力。第一阶段不含“他人分享转存到我的云盘”。
8. **多账号（F07）**：账号密文在 `accounts\<account_key>.bin`（DPAPI），`accounts\index.json` 仅存脱敏索引；授权轮换只回写当前账号文件。不做按账号队列隔离：存在未完成上传（含已暂停/失败/取消待清理记录）或未完成下载（含已暂停）时拒绝切换/添加其他账号/移除当前账号，任务持久化记录带 `account_key`，异账号下载记录恢复/重试返回 `ERR_ACCOUNT_MISMATCH`。该检查只在调用所在进程内强制；CLI 新进程跟随索引当前账号，长驻 MCP 进程不会热跟随其他进程的切换。49 项能力名称不变，未新增 `--account` 参数。详见 [`MULTI_ACCOUNT.md`](MULTI_ACCOUNT.md)。

## 7. F16：CLI/MCP 跨进程附着到桌面 GUI 队列

### 7.1 模式判定与边界

- `AiContext::open(data_dir)` 对桌面 GUI 实际使用的数据目录（默认 `%APPDATA%\139PanNext`，`--data-dir`/`PANNEXT_DATA_DIR` 可隔离）探测固定端点 `\\.\pipe\139pannext-queue-v1-<数据目录规范化路径的 SHA-256 前 12 字节十六进制>`。端点名不含用户名或路径明文；不同数据目录互不串线。
- 仅 Windows 实现了本机命名管道附着。端点返回 `NotFound` 才进入 `local`；在线进入 `attached`；其它任何连接/握手异常视为不确定，仍按 `attached` 处理，之后的队列操作会返回错误而不会创建第二套引擎。非 Windows 构建目前未实现 Unix socket：`AiContext::open` 直接走 `local`，CLI 输出 `mode:"local"`；桌面端 `queue_ipc::start` 不启动服务。这是安全降级，不是跨进程同步。
- 桌面 GUI 的 `setup` 启动 `queue_ipc::start(state.clone())`；若本机管道创建失败只记录错误、GUI 继续运行。退出清理时先 `shutdown()` 停止服务并回收连接线程，再关闭任务引擎。服务只在桌面 GUI 主进程内运行；`pannext-cli`/`pannext-mcp` 自己不会启动 IPC 服务。
- 每个数据目录只允许一个 GUI 服务：Windows 以 `FILE_FLAG_FIRST_PIPE_INSTANCE` 拒绝第二个监听者，已存在实例时 `probe_state` 看到的是在线端点。

### 7.2 附着能力清单（23/49 项，均为既有 ops）

| 分组 | 经 IPC 转发 |
|---|---|
| transfer（9） | `enqueue_upload`、`list_transfers`、`pause_transfer`、`resume_transfer`、`cancel_transfer`、`retry_transfer`、`clear_completed_transfers`、`get_transfer_settings`、`set_transfer_settings` |
| download（14） | `add_cloud_downloads`、`add_url_downloads`、`list_downloads`、`pause_download`、`resume_download`、`remove_download`、`retry_download`、`pause_all_downloads`、`resume_all_downloads`、`restart_aria2_engine`、`get_download_engine_status`、`get_download_dir`、`validate_download_dir`、`set_download_dir` |

F16 不新增 AI op，目录仍为 49 项。附着模式下其余 26 项（会话/凭据、诊断、云盘文件、分享、回收站等）不会通过 IPC 转发，也不会回退到 CLI/MCP 本进程执行：返回 `ERR_IPC_UNSUPPORTED`（exit 6），请改用桌面 GUI，或退出 GUI 后重新发起 CLI 调用 / 重启 MCP 进程走 `local`。`get_transfer_settings`/`set_transfer_settings` 与下载目录会改变 GUI 共享设置；附着写操作影响正在桌面任务页看到的状态。`validate_download_dir` 由 GUI 进程验证其本机目录；不假设 CLI 与 GUI 一定在同一机器只是当前传输仅本机管道，不支持跨机。

### 7.3 协议、超时与失败语义

- 协议版本 `1`；一条连接只处理一条 UTF-8 换行分隔 JSON 请求和一条响应，合法请求帧与响应上限均为 1 MiB。请求字段：`version`（必须 1）、`requestId`（1..128 个 ASCII 安全字符；客户端格式 `cli-<pid>-<毫秒时间戳>-<序号>`）、`op`（能力名或内部探活 `__ping`）、`args`（对象，默认 `{}`）、`timeoutMs`（50..600000，默认 120000）；未知字段被拒绝。响应：`version`、`requestId`、`ok`、成功时 `data` 或失败时 `error:{code,message,exitCode}`。
- `__ping` 是传输层探活，不是 AI op；需 `args:{}`，返回 `service`、`mode:"attached"`、`protocolVersion`、`appVersion`，不读取账号或任务。每条连接使用独立的管道实例，服务端对每个请求独立 `spawn`；并发请求由 GUI 的共享队列/状态锁协调，不使用全局单一请求锁。客户端每个请求一条新连接，`requestId` 与响应不匹配即拒绝。
- 服务端在 GUI `AppState` 上复用 `ai::run_local_state`（与 `local` 模式同一套既有调度和参数校验），再按请求 `timeoutMs` 计时；超时返回 `ERR_IPC_TIMEOUT`（exit 12），提示结果未知、不会由客户端在本机重放。客户端最多等 `timeoutMs + 2500 ms` 接收超时响应；CLI 外层总预算为 `--timeout`，因此 GUI 已接收的请求可能比 CLI 更晚结束（操作可能已完成或仍在服务端执行），报 `ERR_TIMEOUT` 后先查询状态再决定是否重试。超时、断连或被拒绝的写操作都不自动重试，避免重复提交。
- 端点探测共 1.5 s 预算（`__ping` 1 s + 传输余量）：仅明确 `NotFound`→`local`；在线且合法握手→`attached`；其它均为不确定→`attached` 但队列调用报错。`ERR_IPC_UNAVAILABLE`（exit 1）：服务未实现、GUI 已退出/正在关闭、繁忙等待连接超时，或打开管道被权限/握手错误拒绝；`ERR_IPC_IO`（exit 1）：读写失败；`ERR_IPC_MALFORMED`（exit 6，响应侧为 1）：非法 JSON、超帧、响应非法或 `requestId` 不匹配；`ERR_IPC_BAD_REQUEST`（exit 6）：字段/版本/超时范围/参数不合法；`ERR_IPC_VERSION`（exit 6）：不兼容协议版本；`ERR_IPC_UNSUPPORTED`（exit 6）：非队列 op 或目录中不存在；`ERR_IPC_FORBIDDEN`（exit 6）：凭据字段；`ERR_IPC_RESPONSE_TOO_LARGE`（exit 1，在响应内映射为业务错误）：结果超过 1 MiB 时被替换成错误，不截断成看似完整的数据。业务失败沿用现有 `ERR_*` 与退出码，由 GUI 的失败响应透传。
- 附着请求的 `args` 在发送前与 GUI 服务端各做一次校验；仅 `queue_ipc` 名单内的目录 op 可发送。附着模式在 AI schema 校验前先拒绝任何规范化 key 含 `cookie`/`authorization`/`token`/`password`/`passwd`/`secret`/`credential`/`session` 的嵌套字段（`ERR_IPC_FORBIDDEN`），协议层对未知字段与凭据 key 同样拒绝。正常队列参数不含这些字段；这不是用于登录或改密码的通道。服务端在返回成功数据或错误消息前用队列持久层的脱敏规则遮蔽 token/签名 URL 等敏感片段；协议不返回 Cookie、authorization、DPAPI 密文或引擎 RPC secret。任务条目中原本就会展示给用户的文件名/路径不等同于凭据。

### 7.4 权限与已知限制

- Windows 管道安全描述符仅授予运行 GUI 的当前登录用户 SID 完全访问，拒绝远程客户端；依赖操作系统账户边界，不提供额外应用层身份认证。同一 Windows 会话或同一用户下经用户授权的命名管道访问是设计边界，未实现跨用户管理接口。非 Windows 没有可用的 IPC 实现。
- 仅传输层附着，不是集群/多机调度，也不把 GUI 事件流或前端状态镜像给 CLI；列表与状态是调用时从 GUI 队列取得的快照。GUI 崩溃或关闭时附着请求失败，不会自动切到 `local`；需等 GUI 恢复后重试或重启 CLI/MCP。持久任务的恢复由 GUI 启动时的 F02 恢复逻辑负责。
- 探测与 GUI 启动之间存在竞争窗口：`local` 进程已启动后若又手动打开 GUI，两者仍是各自队列，可同时作业；本功能不阻止这种“已独立启动后又开 GUI”的情形，也无法从另一进程强制合并。计划让 GUI 成为唯一队列所有者时，先启动 GUI，再启动 CLI/MCP。没有自动回退或自动抢占。
- 未在本次实现中做真实 GUI 进程的端到端联调；已用真实 Windows 命名管道在本机回环上覆盖附着路由、并发、超时、回退、非法消息、未授权操作名与凭据字段拒绝。DACL 由 Win32 安全描述符在创建时设置，未用第二个操作系统用户进行实际连接拒绝测试；详见 `src-tauri/tests/queue_ipc.rs` 与 `queue_ipc.rs` 内置单元测试。

## 8. 验证方式

```bash
# Rust 全量测试（协议/命令/AI 原生等全部测试）
cd src-tauri && cargo test --all-targets && cd ..

# F16 本地命名管道端到端测试（与全量测试有重叠；单独运行时需先编译 bin，MCP 断言依赖目标目录中的二进制）
cd src-tauri && cargo test --test queue_ipc && cd ..
cd src-tauri && cargo test --lib queue_ipc::tests && cd ..

# 新增功能全量回归（需先构建调试二进制；覆盖 49 项能力、退出码矩阵、CLI 真实下载、MCP 协议与生命周期、Skill 一致性）
cd src-tauri && cargo build --bins && cd ..
python scripts/test_ai_native.py --report target/ai_native_report.json

# 前端回归（含账号菜单与多账号状态重置）
npm run test && npm run build

# 协议向量对拍（未改动协议层）
cd src-tauri && cargo run --example vector_runner -- --out ../target/vector_results.json && cd ..
python scripts/verify_vectors.py --rust-output target/vector_results.json
```
