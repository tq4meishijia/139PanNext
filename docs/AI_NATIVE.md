# 139PanNext AI 原生改造说明

> 目标：在不改动桌面 GUI（49 个 Tauri handler、Vue 前端与 IPC 契约）的前提下，把中国移动云盘核心能力暴露给 AI 助手，通过自然语言理解、编排、调用。

## 1. 架构与改动范围

```text
                     ┌──────────────────────────────────────────┐
                     │ 现有桌面 App（pannext.exe，Tauri 2 + Vue） │  未改动
                     │  49 个 handler / src/api/*.ts / UI       │
                     └───────────────────┬──────────────────────┘
                                         │ 共享（只读/写）
                   %APPDATA%\139PanNext\settings.json + credential.bin (DPAPI)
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
| `src-tauri/src/bin/pannext-cli.rs` | CLI 入口 |
| `src-tauri/src/bin/pannext-mcp.rs` | MCP 入口 |
| `src-tauri/tests/ai_native.rs` | 8 项 Rust 集成/二进制冒烟测试 |
| `scripts/test_ai_native.py` | CLI/MCP/Skill 全量回归脚本（本地 HTTP 夹具，断言计数以脚本输出为准） |
| `skills/pannext/SKILL.md` | AI Skill（触发条件、工作流、工具选择、约束与示例） |
| `docs/AI_NATIVE.md` | 本文档 |

修改文件仅 3 处：`src-tauri/Cargo.toml`（新增 2 个 bin）、`src-tauri/src/lib.rs`（`pub mod ai;`）、`src-tauri/src/commands/download.rs`（抽出 `add_url_items` 内部函数供复用，命令行为完全不变）。

## 2. 能力目录（49 项）

| 分组 | 能力名 | 说明 |
|---|---|---|
| session | `get_status` `get_quota` `refresh_session` `login_with_authorization` `import_legacy_config` `logout` | 会话与容量；与桌面 App 共享 DPAPI 凭据 |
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
| `--timeout <MS>` | 单次操作超时，默认 120000 |

### 参数写法

`--key value`、`--key=value`、`--json '{"key": ...}'` 三种可混用（`--key` 覆盖 `--json`）。布尔开关支持 `--copy`（=true）、`--copy=false`。数组参数可重复写 `--paths a --paths b`，或 `--paths '["a","b"]'`，或 `--json '{"paths":["a","b"]}'`。

> **Windows Git Bash 注意**：把云盘根路径 `/` 作为参数时，MSYS 会自动把它改写成 Git 安装目录（`--path=/` 同样受影响）。请用 `MSYS_NO_PATHCONV=1 src-tauri/target/release/pannext-cli.exe list_dir --path /`，或改用 PowerShell / cmd。

### 机器可读输出信封（默认 `--format json`）

```json
{
  "ok": true,
  "op": "get_status",
  "data": { "loggedIn": true, "accountMasked": "137****3062", "type": "personal_new" },
  "error": null,
  "duration_ms": 2
}
```

失败时 `ok=false`、`data=null`，`error={"code":"ERR_AUTH","message":"...","exit_code":4}`，始终输出到 stdout；stderr 同时打印简短 `ERROR [CODE] message`。`ops` 命令同样使用该信封，`data` 为能力数组。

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
1. **凭据共享、队列独立**：CLI/MCP 与桌面 App 共享 `%APPDATA%\139PanNext\` 的 DPAPI 凭据与设置；上传/下载任务队列在各自进程内，不跨进程同步。CLI 为一次性进程：`enqueue_upload` 需 `--wait true` 同步等待上传，`add_*_downloads` 默认 `wait=true` 同步等待下载（也可显式 `--wait false` 仅提交）；MCP 长驻进程默认 `wait=false`，可用 `list_downloads` / `list_transfers` 轮询。
2. **凭据安全**：仅通过 DPAPI 密文持久化；`login_with_authorization` 的入参可能出现在 AI 对话/进程参数中，优先使用 `import_legacy_config` 或 `login_with_authorization` 后立即 `get_status` 核验，不要在日志中回显 authorization。
3. **破坏性操作**：`remove_items`（移入回收站）、`move_items`、`cancel_transfer`、`remove_download` 属于写操作，Skill 要求 AI 执行前向用户确认目标路径。契约硬约束：`remove_download` 永不删除本地文件。
4. **目录与引擎**：下载前 `validate_download_dir` 校验路径；`add_*_downloads` 自动启动 aria2，需保证 `aria2c.exe` 位于程序同目录或 `src-tauri/binaries/`。
5. **参数严格校验**：未知参数、类型错误、缺少必填参数均在调用云端 API 前被拒绝（`ERR_PARAM` / `ERR_USAGE`），避免 AI 拼写错误造成副作用。
6. **回收站（F01）**：`recycle_*` 仅支持 `personal_new` 域，其它域（`personal`/`family`/`group`/`share`）返回 `ERR_UNSUPPORTED`。`recycle_restore`/`recycle_delete_forever` 必填非空 `fileIds`；`recycle_clear` 无参数，会清空整个回收站（包括尚未加载的分页）。三者同步等待服务端异步任务：任务 `Failed`/业务失败返回 `ERR_API`，等待超时返回 `ERR_TIMEOUT`（任务可能仍在服务端执行，重试前先 `recycle_list` 核对），批内部分失败保留在返回的 `failures[]` 中。所有操作只影响云端回收站，不删除本机文件；永久删除与清空不可恢复，AI 必须先向用户确认。
7. **我的分享能力边界**：`create_share` / `revoke_shares` 为写操作；`list_shares` 为只读。`share_list` 仍用于解析外部分享链接，和 `list_shares`（我的分享）不是同一能力。第一阶段不含“他人分享转存到我的云盘”。

## 7. 验证方式

```bash
# Rust 全量测试（协议/命令/AI 原生等全部测试）
cd src-tauri && cargo test --all-targets && cd ..

# 新增功能全量回归（需先构建调试二进制；覆盖 49 项能力、退出码矩阵、CLI 真实下载、MCP 协议与生命周期、Skill 一致性）
cd src-tauri && cargo build --bins && cd ..
python scripts/test_ai_native.py --report target/ai_native_report.json

# 前端回归（未改动前端，确保无连带影响）
npm run test && npm run build

# 协议向量对拍（未改动协议层）
cd src-tauri && cargo run --example vector_runner -- --out ../target/vector_results.json && cd ..
python scripts/verify_vectors.py --rust-output target/vector_results.json
```
