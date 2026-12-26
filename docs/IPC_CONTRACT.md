# 139PanNext IPC 契约（前后端冻结基线）

- 版本：`v1.0`（冻结于 Phase 1；包含内建 aria2 下载管理、动态并发、下载路径设置与统一错误前缀扩展）
- 适用版本：应用 `0.1.0`，Tauri `2.13.1`，前端 `@tauri-apps/api 2.13.0`
- 本文档与 `docs/SPEC.md` 配套。后端（Rust）与前端（Vue 3 + TS 5.9）**共同遵守**，任何一方变更命令名、字段名或事件 payload 前必须先同步改本文档。

## 1. 全局序列化与调用规则（先看再写代码）

### 1.1 字段命名与可选值规则

1. **全部 camelCase**：Rust 所有返回给前端/接收前端的结构体加 `#[serde(rename_all = "camelCase")]`（枚举字符串用 `#[serde(rename_all = "snake_case")]` 或按本文给定的精确字面量 `rename`，例如存储域 `'personal_new'`、状态 `'canceled'` 单 `l`）。
2. **命令参数平铺 camelCase，不套外层壳**：所有 Rust `#[tauri::command]` 函数加 `#[tauri::command(rename_all = "camelCase")]`，函数形参名转 camelCase 作为 invoke 的 key。前端统一 `invoke<T>('command_name', { paramA, paramB })`。
   - 正例（命令签名 `create_folder(parent_path: String, name: String)`）：`await invoke('create_folder', { parentPath: '/dir', name: '新建文件夹' })`
   - 反例（禁止多套一层对象）：`invoke('create_folder', { req: { parentPath, name } })`、`invoke('create_folder', { parent_path: ... })`
   - 复杂对象入参（如 `item: FileItem` 或 `settings: TransferSettings`）作为对应 key 的 value 传入（`{ item: selectedItem }`、`{ settings: nextSettings }`）。
3. **可空字段**：后端 `Option<T>` 统一序列化为 JSON `null`（不加 `skip_serializing_if`）。下方 TS interface 对这类字段写 `field: T | null`（部分兼容前端习惯写 `field?: T | null` 亦可，类型定义已直接给出可复制版本）。`transfer://` 与 `download://` 返回的字段名与本文件 TypeScript 定义**逐字符一致**。
4. **绝不返回的秘密字段**：任何命令返回值、任何事件 payload 中**绝不包含** `authorization`、authToken、`mailCookies` 原文、密码、短信验证码、aria2 `rpcSecret`。前端只能拿到账号展示字段与 `hasMailCookies` 布尔标志。
5. **数值类型**：字节数（`size`、`totalBytes`、`completedBytes`、`speedBps`、配额 `total/free/used`、`freeBytes`）均为 JSON number（Rust `u64`/`f64` 序列化，JS `number` 安全整数上限 2^53 远大于单盘文件大小）。`createdAt`/`updatedAt`/`authExpiresAtMs` 为 Unix **毫秒** epoch（`number`），空目录的 `created`/`updated` 字符串字段为 ISO 时间字符串或 `""`（对齐 client.py 原始字符串，前端做时间展示判空即可）。

### 1.2 统一错误格式（所有 `Err(String)`）

所有命令失败返回 Tauri 的 rejected Promise，前端 `catch (e)` 拿到的 `e` 是 **`string`**（已格式化的中文可读错误消息，不含 token/密钥）。

- 通用格式：`"ERR_<CODE>:<中文用户可读消息>"`。前端展示消息 = 第一个 `:` 之后的部分（`err.slice(err.indexOf(':') + 1)`），并按 `<CODE>` 决定 toast 类型/是否内嵌提示。
- **登录短信风控专用前缀（唯一例外）**：`"SMS_REQUIRED:<riskCode>"`，例如 `SMS_REQUIRED:PML401010062`。前端用 `err.startsWith('SMS_REQUIRED:')` 捕获，`riskCode = err.slice('SMS_REQUIRED:'.length)`，立即弹出/展开短信验证码输入框，并把密码与 riskCode 暂存前端表单内存态（不写 localStorage），让用户输入 6 位验证码后调 `login_with_password({ username, password, smsCode })`。

| 错误前缀 | 含义与建议前端行为 | 示例 |
|---|---|---|
| `SMS_REQUIRED:<riskCode>` | 已自动发送短信验证码，切到验证码输入态（riskCode 为 `PML401010062`/`MW0016`/`S025`/`S035` 之一） | `SMS_REQUIRED:PML401010062` |
| `ERR_ARIA2_CONNECT:` | aria2 引擎连接失败/启动退出/RPC 超时/二进制缺失；toast 提示并展示「重启下载引擎」按钮 | `ERR_ARIA2_CONNECT:aria2 下载引擎连接失败，可尝试重启下载引擎` |
| `ERR_PATH_INVALID:` | 路径格式非法、空路径、保留设备名、非绝对路径、不是目录；在输入框下方内嵌红字展示中文原因 | `ERR_PATH_INVALID:路径不可用：目录名不能以空格或点号结尾` |
| `ERR_PATH_NOT_WRITABLE:` | 路径无写权限或探针写入失败；提示更换目录或管理员权限 | `ERR_PATH_NOT_WRITABLE:下载路径不可写，请更换目录或以管理员权限运行（拒绝访问）` |
| `ERR_TASK_START_FAILED:` | `aria2.addUri` 失败、本地文件解析失败或整批下载任务全部启动失败 | `ERR_TASK_START_FAILED:任务启动失败，仅支持 HTTP/HTTPS 直链地址` |
| `ERR_TASK_STATE:` | 对当前状态不支持的操作（如对已完成任务调暂停） | `ERR_TASK_STATE:任务当前状态不支持暂停` |
| `ERR_AUTH:` / `ERR_AUTH_EXPIRED:` / `ERR_AUTH_COOKIE:` | Authorization 格式错或验证失败 / 凭证过期刷新失败 / Cookie 快登失败；引导重新登录，不弹技术堆栈 | `ERR_AUTH_EXPIRED:登录凭证已过期且自动刷新失败，请重新登录` |
| `ERR_SMS_SEND:` | 短信验证码发送接口返回非 S_OK | `ERR_SMS_SEND:发送短信失败：code=...` |
| `ERR_API:` | 云盘业务 code 非成功（`0000`/`0`/`S_OK` 之外）或 HTTP 失败/未取到直链 | `ERR_API:新建文件夹失败：<服务端 message>` |
| `ERR_NETWORK:` | 网络超时/断连且 3 次重试均失败 | `ERR_NETWORK:网络请求失败（已自动重试 2 次）：连接超时` |
| `ERR_NOT_FOUND:` | 云端路径某级不存在，或本地/配置文件不存在 | `ERR_NOT_FOUND:路径不存在：/a/b（未找到 b）` |
| `ERR_NOT_DIR:` | 期望目录实际为文件 | `ERR_NOT_DIR:不是目录：readme.txt` |
| `ERR_UNSUPPORTED:` | 非 `personal_new` 域的写操作等不支持功能 | `ERR_UNSUPPORTED:mkdir 目前仅支持 personal_new（当前 personal）` |
| `ERR_BROWSER_NOT_FOUND:` / `ERR_BROWSER_EARLY_EXIT:` | 外部兜底浏览器未找到 / 进程提前退出 | `ERR_BROWSER_NOT_FOUND:未找到 Edge/Chrome 浏览器，请检查安装路径` |
| `ERR_CONFIG:` / `ERR_SETTINGS_INVALID:` | 配置文件解析失败 / 配置项非法 | `ERR_CONFIG:旧版配置 JSON 解析失败` |

前端可直接复制的错误解析工具（放 `src/utils/error.ts`）：

```ts
export interface ParsedIpcError { code: string; message: string; riskCode?: string }
export function parseIpcError(e: unknown): ParsedIpcError {
  const s = typeof e === 'string' ? e : (e instanceof Error ? e.message : String(e));
  if (s.startsWith('SMS_REQUIRED:')) {
    const riskCode = s.slice('SMS_REQUIRED:'.length);
    return { code: 'SMS_REQUIRED', riskCode, message: `已发送短信验证码（风控码 ${riskCode}），请输入收到的 6 位验证码` };
  }
  const idx = s.indexOf(':');
  if (idx > 0 && s.slice(0, idx).startsWith('ERR_')) {
    return { code: s.slice(0, idx), message: s.slice(idx + 1) };
  }
  return { code: 'ERR_UNKNOWN', message: s || '操作失败，请稍后重试' };
}
```

## 2. 可直接复制到 `src/types/api.ts` 的完整 TypeScript 类型

> 前端把下面整个代码块原样保存为 `src/types/api.ts`（`import type { FileItem }` 自引用无需改）。枚举字面量与后端 serde 值完全一致。

```ts
// ================= 基础与状态 =================
export type StorageDomain = 'personal_new' | 'personal' | 'family' | 'group' | 'share';
export type ClientType = 'web' | 'pc';

export interface Quota {
  total: number;   // 字节
  free: number;    // 剩余字节
  used: number;    // 已用字节
}

export interface AppStatus {
  loggedIn: boolean;
  accountMasked: string;          // 脱敏账号（如 138****8000），未登录为 ''
  account: string;                // 完整账号（仅手机号/邮箱文本，绝不是 token）
  type: StorageDomain;
  clientType: ClientType;
  cloudId: string;
  hasMailCookies: boolean;        // 仅布尔值，绝不返回 mailCookies 原文
  personalHost: string;           // 已缓存的 personal 路由主机（未初始化可为 ''）
  authExpiresAtMs: number | null; // 由 authorization 解析出的过期毫秒时间戳
  quota: Quota | null;            // get_status 返回当前缓存配额（未查询过可为 null）
}

// ================= 登录 =================
export type LoginMode = 'embedded' | 'external';
export type LoginStage =
  | 'idle' | 'opening' | 'waiting_browser' | 'capturing'
  | 'verifying' | 'success' | 'canceled' | 'failed';

export interface LoginProgress {
  running: boolean;
  mode: LoginMode | null;
  stage: LoginStage;
  message: string;
  done: boolean;
  error: string | null;
}

// ================= 浏览与文件操作 =================
export interface FileItem {
  id: string;          // personal_new/personal/family/group 为条目 ID；share 为 "linkId|password|id" 复合串
  name: string;
  size: number;
  isDir: boolean;
  created: string;
  updated: string;
  thumb: string;
  path?: string | null; // 父路径/所属路径（family/group 等协议提供时非空）
  md5?: string | null;  // personal 域 digest 提供时非空
}

export interface ListDirRequest {
  path?: string | null;
  folderId?: string | null;
  domain?: StorageDomain | null;
  cloudId?: string | null; // 切到 group/family 时传入（group 必填）
  linkId?: string | null;  // 切到 share 时可传 "lid#pwd" 或多个逗号分隔
}

export interface ListDirResult {
  path: string;
  folderId: string;          // 回传给下次 list_dir 的 folderId（share 域返回复合 id 也可，后端会解析）
  domain: StorageDomain;
  items: FileItem[];
  quota: Quota | null;
}

export interface TaskFailure {
  path: string;    // 失败项的源路径/文件名/URL
  error: string;   // 该单项的中文失败原因（可能带 ERR_* 前缀，展示时可用 parseIpcError）
}

export interface BatchOpResult {
  total: number;
  succeeded: number;
  failed: TaskFailure[]; // 部分成功也走 Ok 返回此结构，前端据此汇总提示
}

export interface GetDownloadUrlRequest {
  remotePath?: string | null; // 与 item 二选一：云端路径（后端 resolve）
  item?: FileItem | null;     // 列表当前项（含 id/path，优先推荐）
  domain?: StorageDomain | null;
}

export interface ShareListRequest {
  linkId: string;
  password?: string | null;  // 无密码传 '' 或 null
  nodeId?: string | null;    // 默认 'root'；下钻子目录传 share_list 目录项 id 末段 caId（后端也会兼容复合 id）
}

// ================= 上传传输队列 =================
export type TransferKind = 'upload' | 'download'; // 兼容契约保留；实际活动传输队列任务 kind 恒为 'upload'
export type TransferStatus =
  | 'queued' | 'running' | 'paused' | 'completed' | 'failed' | 'canceled';

export interface TransferTask {
  id: string;
  kind: TransferKind;
  name: string;
  localPath: string;
  remotePath: string;
  totalBytes: number;
  transferredBytes: number;
  status: TransferStatus;
  error?: string | null;
  speedBps: number;
  createdAt: number;
  updatedAt: number;
}

export interface EnqueueUploadResult {
  taskIds: string[]; // 本次入队的所有文件任务 ID（目录展开后的每个文件一个任务）
}

export interface TransferSettings {
  downloadConcurrency: number; // 1..32，默认 4；对应 aria2 max-concurrent-downloads
  uploadConcurrency: number;   // 1..16，默认 2；Rust 上传调度器实时槽位上限
  defaultDownloadDir: string;  // 默认下载目录绝对路径
  maxUploadBps: number;        // 0 = 不限速；>0 为每秒字节数
  maxDownloadBps: number;      // 0 = 不限速；>0 映射 aria2 max-download-limit
}

// ================= aria2 下载管理页 =================
export type DownloadStatus =
  | 'active' | 'waiting' | 'paused' | 'complete' | 'error' | 'removed';
export type DownloadSourceKind = 'cloud' | 'url';

export interface DownloadTask {
  gid: string;
  name: string;
  status: DownloadStatus;
  progress: number; // 0..1
  totalBytes: number;
  completedBytes: number;
  speedBps: number;
  errorCode?: string | null;    // aria2 字符串错误码（如 "22"）
  errorMessage?: string | null; // 已映射为中文友好提示
  dir: string;
  out: string;
  sourceKind: DownloadSourceKind;
  remotePath?: string | null;   // 云盘原始路径（手动 URL 任务为 null）
  createdAt: number;            // 毫秒 epoch
}

export interface AddDownloadsResult {
  gids: string[];              // 成功添加的新 gid 列表
  failed: TaskFailure[];       // 单项失败汇总；若整批全部失败则命令直接 Err(ERR_TASK_START_FAILED:...)
}

export type DownloadEngineState = 'starting' | 'running' | 'disconnected' | 'error' | 'stopped';

export interface DownloadEngineStatus {
  state: DownloadEngineState;
  message: string;              // 中文状态说明，可直接展示
  updatedAtMs: number;
}

export interface DownloadUpdatedPayload {
  tasks: DownloadTask[]; // 注意：全量快照（按 createdAt 倒序），与 transfer://updated 的单任务推送不同
}

export interface DownloadDirValidation {
  valid: boolean;
  normalizedPath: string;
  writable: boolean;
  freeBytes?: number | null;
  error?: string | null;
}

// ================= 原生辅助与事件 payload =================
export interface SecurityInfo {
  storageMode: 'dpapi';
  credentialPath: string;
  legacyPlaintextExists: boolean; // ~/.cmcc139.json 是否仍存在（仅只读 exists 检查）
}

export interface AppPaths {
  appDataDir: string;          // %APPDATA%\139PanNext
  configDir: string;           // 同 appDataDir（保留字段便于扩展）
  credentialPath: string;      // credential.bin 完整路径
  settingsPath: string;        // settings.json 完整路径
  defaultDownloadDir: string;
  legacyConfigPath: string;    // %USERPROFILE%\.cmcc139.json（绝不写入）
  aria2BinPath: string;        // 解析到的 aria2c.exe 路径
}

export interface TransferUpdatedPayload { task: TransferTask } // transfer://updated
export interface NativeDropPayload { paths: string[] }          // native-drop
// login://status 的 payload 即 LoginProgress
// download://status 的 payload 即 DownloadEngineStatus
```

## 3. 命令总表

> 调用方式统一：`const res = await invoke<返回类型>('命令名', 参数对象)`。
> 所有会改变云端目录结构的命令后端**必定清空目录缓存**；前端在这些命令成功后应重新调用 `list_dir` 刷新当前目录（批量接口即使返回部分失败也已清缓存，前端同样刷新）。所有登录类命令成功后后端均已完成 `route_policy` 初始化与 DPAPI 持久化。

### 3.1 会话与容量

| 命令名 | 参数（TS 平铺 key 与类型） | 返回类型 | 语义说明 |
|---|---|---|---|
| `get_status` | 无 | `Promise<AppStatus>` | 读当前内存会话状态与缓存配额；不强制发网络请求。`loggedIn` 表示当前内存持有非空 `authorization`。返回 `account`（可完整）但绝不返回 token |
| `get_quota` | 无 | `Promise<Quota>` | 在线查询云盘容量并更新缓存。未登录返回 `ERR_AUTH:`；缺 `userDomainId` 返回 `ERR_QUOTA_UDID:...` 中文提示 |
| `refresh_session` | 无 | `Promise<AppStatus>` | 触发会话初始化检查（含 `refresh_token` 必要刷新、必要时 Cookie 快登自救、`route_policy()` 刷新主机路由缓存与 `quota()`），返回最新 `AppStatus`；失败 `Err(String)` |

### 3.2 登录、登出与旧配置导入

| 命令名 | 参数（TS 平铺 key 与类型） | 返回类型 | 语义说明 |
|---|---|---|---|
| `login_embedded_start` | 无 | `Promise<LoginProgress>` | **非阻塞立即返回**：在后台创建/复用 label 为 `login` 的内嵌 WebviewWindow（`https://yun.139.com/`），返回 `{ running: true, mode: 'embedded', stage: 'opening', ... }`。后续进度与成功结果经 `login://status` 推送（前端也可轮询 `get_login_progress`） |
| `login_embedded_cancel` | 无 | `Promise<void>` | 取消内嵌登录任务、关闭登录窗、更新并推送 `LoginProgress`（`running:false, done:false, stage:'canceled'`）。幂等：未在运行也返回 Ok |
| `login_external_start` | 无 | `Promise<LoginProgress>` | 非阻塞立即返回。后台拉起带独立临时 profile 的系统 Edge/Chrome，经 CDP 抓取候选并验证，最长等待 300 秒。进度通过 `login://status` 推送（与内嵌共用 `mode` 字段区分 `'external'`） |
| `login_external_cancel` | 无 | `Promise<void>` | 取消外部浏览器登录任务，关闭并等待本次拉起的浏览器子进程退出、清理其专属临时 profile 目录（RAII）。幂等 |
| `get_login_progress` | 无 | `Promise<LoginProgress>` | 同步读取当前登录进度状态（页面初始化挂载时先调一次，再 `listen('login://status')`） |
| `login_with_authorization` | `{ authorization: string }` | `Promise<AppStatus>` | 容错 strip 掉首尾空白与开头 `Basic `（大小写不敏感）前缀。先在临时 client 中用 `route_policy()` 真实验证有效性，通过后才替换全局会话并写 DPAPI；失败 `ERR_AUTH:` 且不破坏当前已登录状态 |
| `login_with_password` | `{ username: string; password: string; smsCode?: string \| null }` | `Promise<AppStatus>` | 三步邮箱密码登录。首次触发风控时后端自动调 `send_sms` 发码并返回 `Err("SMS_REQUIRED:<riskCode>")`。用户填码后前端带同一 `username/password` 加 `smsCode` 再次调用本命令完成验证。密码与验证码只驻内存，绝不落盘 |
| `login_with_mail_cookies` | `{ mailCookies: string }` | `Promise<AppStatus>` | 用 `mailCookies`（需含 `Os_SSo_Sid`（或 `sid`）与 `RMKEY`）走 `fast_login_with_cookies` 换取 `authToken` -> `authorization`，再 `route_policy()` 验证后写 DPAPI；失败返回 `ERR_AUTH_COOKIE:` |
| `logout` | 无 | `Promise<void>` | 清理内存凭据（zeroize）、删除本应用 `%APPDATA%\139PanNext\credential.bin`、清路由/目录缓存并更新 `settings.json` 中账号相关字段。**绝不删除或修改** `~/.cmcc139.json`，不影响自启设置 |
| `import_legacy_config` | 无 | `Promise<AppStatus>` | **仅在用户显式点击「导入旧版配置」后调用**。只读读取 `~/.cmcc139.json`（绝不修改/删除），提取授权与 Cookie 在临时 client 中验证成功后写 DPAPI `credential.bin` 与 `settings.json`；失败不覆盖当前会话 |

### 3.3 浏览与文件操作

| 命令名 | 参数（TS 平铺 key 与类型） | 返回类型 | 语义说明 |
|---|---|---|---|
| `list_dir` | `{ path?: string \| null; folderId?: string \| null; domain?: StorageDomain \| null; cloudId?: string \| null; linkId?: string \| null }` | `Promise<ListDirResult>` | 支持五域切换（`personal_new`/`personal`/`family`/`group`/`share`）。`folderId` 非空优先按目录 ID 查，否则按 `path`（缺省为当前域根）resolve 查。切换 `domain` 时后端同步更新当前会话域与 `cloudId`/`linkId` 并持久化到 `settings.json`（不写凭据文件），自动清空跨域目录缓存 |
| `create_folder` | `{ parentPath: string; name: string }` | `Promise<void>` | 在 `parentPath` 下新建文件夹（`/file/create`，`type: "folder"`, `fileRenameMode: "force_rename"`）。仅支持 `personal_new` |
| `rename_item` | `{ path: string; newName: string }` | `Promise<void>` | 重命名文件/文件夹（`/file/update`）。仅支持 `personal_new` |
| `move_items` | `{ srcPaths: string[]; dstDir: string; copy: boolean }` | `Promise<BatchOpResult>` | 批量移动（`copy=false`）或复制（`copy=true`）。后端 `dstDir` resolve 一次，然后**逐个 srcPath 执行**（单条失败不中断其余），汇总返回 `total/succeeded/failed`。仅支持 `personal_new` |
| `remove_items` | `{ paths: string[] }` | `Promise<BatchOpResult>` | 批量移入回收站（`/recyclebin/batchTrash`，非永久删除）。逐个执行汇总成败。仅支持 `personal_new` |
| `get_download_url` | `{ remotePath?: string \| null; item?: FileItem \| null; domain?: StorageDomain \| null }` | `Promise<string>` | 返回完整可直接使用的下载直链 **字符串**（不拆参数、前端不自行拼接分隔符）。`item` 与 `remotePath` 至少传一个。若 `item.isDir` 为 true 报错 `ERR_API:不能对目录取下载链接` |
| `get_preview` | `{ remotePath?: string \| null; item?: FileItem \| null; domain?: StorageDomain \| null }` | `Promise<PreviewInfo>` | **只读，不修改云端文件**。按扩展名判定类型：图片/音频/视频/PDF 返回 `{ kind, mode: 'url', name, size, url }` 临时签名直链（复用会话下载直链能力，并经 `validate_preview_url` 校验：仅 https、受信域名后缀 `139.com`/`10086.cn`/`cmecloud.cn`、拒绝 URL 内凭据；图片 >64MB、PDF >256MB、音视频 >2GB 时返回 `mode:'none'` + `reason`）；文本/代码由后端 `reqwest` 流式取回最多 512KB（`mode:'text'`，含 `text`/`truncated`/`maxBytes:524288`/`encoding`/`lossy`；整体超时 20s，最多 3 次手动重定向且每跳重新校验地址；UTF-8 lossy 解码并置 `lossy`；Content-Type 非文本或含二进制控制字符/魔数时拒绝并报 `ERR_UNSUPPORTED`）；Office/WPS（doc/docx/xls/xlsx/ppt/pptx/wps/et/dps/odt/ods/odp）与未知类型返回 `kind:'office'/'unsupported'`, `mode:'none'`, `reason` 友好说明（不伪造预览）。失败带 `ERR_*:` 前缀（`ERR_AUTH_EXPIRED`/`ERR_NOT_FOUND`/`ERR_TIMEOUT`/`ERR_NETWORK`/`ERR_UNSUPPORTED`/`ERR_API` 等，不含原始签名 URL）。前端查看器位于 `src/components/preview/FilePreviewViewer.vue`，API 封装位于 `src/api/preview.ts`；`mode:'url'` 的直链可能过期，前端资源加载失败时提供重试（重新获取）/下载/系统浏览器打开 |
| `share_list` | `{ linkId: string; password?: string \| null; nodeId?: string \| null }` | `Promise<FileItem[]>` | 查询单个分享链接目录（`nodeId` 默认 `'root'`）。返回目录项 `id` 为 `"linkId\|password\|caId"` 复合串；下钻时可将目录项 `id` 传作 `nodeId`（后端取末段 `caId`）或传 `nodeId = 末段 caId`。需要登录态（后端自动 `init` 校验） |
| `share_download_url` | `{ linkId: string; password?: string \| null; coId: string }` | `Promise<string>` | 获取分享文件下载直链 `url`（后端已按 `cdnDownloadUrl -> redrUrl -> downloadURL -> presentURL` 顺序择一），前端直接用于下载或复制，**不要自行拼接 URL** |

### 3.4 上传传输队列与传输设置

> 设计边界说明：传输队列页（`TransferTask` / `transfer://updated`）在 v0.1.0 聚焦**上传队列**（与 `client.py` 的本地上传模型一致）；**下载任务统一由内建 aria2 下载管理页接管**（§3.5）。`enqueue_download` 保留为兼容桥接命令，内部直接调 `add_cloud_downloads` 把任务交给 aria2。

| 命令名 | 参数（TS 平铺 key 与类型） | 返回类型 | 语义说明 |
|---|---|---|---|
| `enqueue_upload` | `{ localPaths: string[]; remoteDir: string }` | `Promise<EnqueueUploadResult>` | `localPaths` 来自 `plugin:dialog\|open` 或 `native-drop` 事件的**绝对路径**。后端校验存在性：文件直接入队；目录则递归展开其中的文件（跳过符号链接目录，最多展开 5000 个文件，超出报错提示缩小选择范围），每个文件生成一个 `TransferTask`（初始 `queued`），返回 `{ taskIds }` 并立即开始调度 |
| `enqueue_download` | `{ remotePaths?: string[] \| null; items?: FileItem[] \| null; localDir: string; singleFileSavePath?: string \| null }` | `Promise<string[]>` | **兼容桥接**：解析 `items` 与 `remotePaths` 合并去重后委托给 aria2 添加云盘下载，返回新 `gid` 数组（部分成功返回成功的 gid，全部失败返回 `Err`）。若传了 `singleFileSavePath`（仅单文件有效）：取 `dirname` 作 `dir`、清洗后的 `filename` 作 `out` 传给 aria2。新代码请优先用 `add_cloud_downloads` |
| `pause_transfer` | `{ taskId: string }` | `Promise<void>` | 上传任务在分片边界暂停并释放并发槽位；非上传或已结束任务幂等返回（不存在则 `Err`） |
| `resume_transfer` | `{ taskId: string }` | `Promise<void>` | 将 `paused` 任务重新入队（跳过内存中已 PUT 完成的分片）并立即唤醒调度循环 |
| `cancel_transfer` | `{ taskId: string }` | `Promise<void>` | 置 `canceled` 状态并中断当前分片上传循环、释放并发槽位 |
| `retry_transfer` | `{ taskId: string }` | `Promise<void>` | 仅对 `failed` / `canceled` 状态任务生效：清零 `transferredBytes` 与错误信息、重置为 `queued` 重新入队上传 |
| `clear_completed_transfers` | 无 | `Promise<void>` | 从队列移除所有终态任务（`completed`/`failed`/`canceled`）；不清除 `queued`/`running`/`paused`。前端调用后需重新调 `list_transfers` 同步视图 |
| `list_transfers` | 无 | `Promise<TransferTask[]>` | 返回当前全部传输任务快照（初次进入传输页与收到清空操作后调用） |
| `get_transfer_settings` | 无 | `Promise<TransferSettings>` | 返回持久化的传输设置（含 `downloadConcurrency`/`uploadConcurrency`/`defaultDownloadDir`）。若默认下载目录尚未设置，先初始化默认值并落盘后返回 |
| `set_transfer_settings` | `{ settings: TransferSettings }` | `Promise<TransferSettings>` | **立即生效 + 原子写 `settings.json` 持久化**。后端把 `downloadConcurrency` clamp 到 `1..=32`（并立即调 `aria2.changeGlobalOption` `max-concurrent-downloads`）、`uploadConcurrency` clamp 到 `1..=16`（通过 `watch` 立即通知上传调度器调整槽位上限；增大立即补位新任务，减小平滑等待运行中任务完成不再新启）、更新限速与默认下载目录（目录须先通过 `validate_dir` 内部校验，否则报错且不改原目录设置），返回实际生效值 |

### 3.5 下载管理页（内建 aria2）与下载目录设置

| 命令名 | 参数（TS 平铺 key 与类型） | 返回类型 | 语义说明 |
|---|---|---|---|
| `add_cloud_downloads` | `{ items?: FileItem[] \| null; remotePaths?: string[] \| null; dir?: string \| null }` | `Promise<AddDownloadsResult>` | 云盘选中文件一键入下载队列。后端为每个文件**现场解析最新直链**（`items`/`remotePaths` 含 `personal_new` 文件夹时改为服务端打包为 ZIP，内部走 `add_archive_downloads` 同一逻辑；其它域仍逐项失败），用清洗后的安全文件名处理同名冲突后 `aria2.addUri`（云盘直链带 `Origin: https://yun.139.com` 与 `Referer: https://yun.139.com/`，`continue=true`、`split=4`、`max-connection-per-server=4`）。`dir` 缺省用当前 `defaultDownloadDir`（若传 `dir` 先校验可写）。部分成功返回 `{ gids, failed }`，全部失败返回 `ERR_TASK_START_FAILED:` |
| `add_url_downloads` | `{ urls: string[]; dir?: string \| null }` | `Promise<AddDownloadsResult>` | 手动粘贴 HTTP/HTTPS URL 添加下载任务（后端也兼容把单个大字符串按换行拆分后的数组）。**不附带云盘 Referer/Origin 头**，其它 option 同 `add_cloud_downloads`。非 http(s) 链接计入 `failed` 或整单报 `ERR_TASK_START_FAILED:` |
| `add_archive_downloads` | `{ items: FileItem[]; dir?: string \| null; requestId?: string \| null }` | `Promise<AddDownloadsResult>` | 文件夹/混合选择打包下载（F03，仅 `personal_new`）。后端调用 139 官方网页使用的 `POST {host}/file/archiveFiles`（体 `{fileIds, name}`，`fileIds` 先目录后文件）；响应 `data.url` 为 ZIP 直链则直接入队，否则取 `data.taskId` 每 1s 轮询 `POST {host}/task/get`（体 `{taskId}`）直至 `Succeed`（取 `extraData.url`）/`Failed`。| 拿到 ZIP 直链后按 Cloud 来源交给 aria2（`dir` 缺省沿用默认下载目录；同名 ZIP 追加 ` (1)` 不覆盖；`out` 为清洗后的 `<文件夹名>.zip` 或 `<首项>等N项.zip`），返回单个 gid。失败：`ERR_ARCHIVE_DOMAIN`（非 personal_new）、`ERR_ARCHIVE_NAME`（无法生成合法 ZIP 文件名）、`ERR_ARCHIVE_EMPTY`（空文件夹）、`ERR_ARCHIVE_NO_TASK`（无 url/taskId）、`ERR_ARCHIVE_NO_URL`（任务成功但无 URL）、`ERR_ARCHIVE_FAILED`（任务失败，透传服务端 code/文案）、`ERR_ARCHIVE_TIMEOUT`（默认 300s）、`ERR_ARCHIVE_CANCELED`、`ERR_ARCHIVE_BAD_RESPONSE`；`requestId` 用于 `cancel_archive_download`。 |
| `cancel_archive_download` | `{ requestId: string }` | `Promise<boolean>` | 取消正在生成 ZIP 的打包请求：置位后后端轮询立即停止并返回 `ERR_ARCHIVE_CANCELED`（UI 显示“已取消打包”，不产生下载任务）；请求已结束或不存在返回 `false`。已入队的 ZIP 下载任务用既有 `pause_download`/`remove_download` 管理。 |
| `list_downloads` | 无 | `Promise<DownloadTask[]>` | 返回当前缓存的最新下载任务全量列表（按 `createdAt` 倒序）。下载管理页挂载时先调它渲染，随后监听 `download://updated` 快照覆盖 |
| `pause_download` | `{ gid: string }` | `Promise<void>` | 调 `aria2.pause`（暂停单个活动/等待中任务），成功后立即刷新一次缓存并 emit `download://updated` |
| `resume_download` | `{ gid: string }` | `Promise<void>` | 调 `aria2.unpause` 恢复单个 `paused`/`waiting` 任务。若任务已是 `error` 状态返回 `ERR_TASK_STATE:任务已失败，请点击重试以获取最新下载链接`（前端引导点 `retry_download`） |
| `remove_download` | `{ gid: string; deleteFiles?: boolean \| null }` | `Promise<void>` | 活动/等待/暂停任务先 `aria2.remove`（并尝试 `removeDownloadResult`），已停止状态直接 `aria2.removeDownloadResult`。**默认且强制只移除下载任务记录，不删除本地文件**（`deleteFiles` 即使传 true 首版也忽略不删本地文件，UI 安全提示见下方） |
| `retry_download` | `{ gid: string }` | `Promise<string>` | 重试失败/已停止任务：云盘来源根据 `remotePath`/`CloudRef` **重新解析最新直链**；固定复用原 `dir` 与原 `out` 文件名保证断点续传：`.aria2` 存在 -> `continue=true` 续传；`.aria2` 不在但本地部分文件在 -> `continue=true` + `allow-overwrite=true`（优先从已有文件大小续，无法续时覆盖重来不报错）；都无则全新下载。返回**新的 gid**，旧停止记录被清理/隐藏，前端经 `download://updated` 看到新任务。打包下载来源（`DownloadMeta.archive`）重试时重新调用 `/file/archiveFiles` 生成新 ZIP 直链（旧直链可能已过期），失败返回 `ERR_ARCHIVE_*`，仍复用原 `dir`/`out` |
| `pause_all_downloads` | 无 | `Promise<void>` | 调 `aria2.pauseAll` 全部暂停 |
| `resume_all_downloads` | 无 | `Promise<void>` | 调 `aria2.unpauseAll` 全部开始（恢复所有暂停任务） |
| `restart_aria2_engine` | 无 | `Promise<DownloadEngineStatus>` | **手动恢复入口**（也用于设置变更排障）：优雅关闭旧 aria2 子进程（`aria2.shutdown` 超时后 kill 兜底并 `wait`），重新拉起新进程（随机新端口与新随机 `rpc-secret`）、应用持久化的并发数/下载目录/限速，并恢复未完成任务队列。成功返回 `{ state: 'running', ... }` 并推送 `download://status` 与 `download://updated`；失败返回 `ERR_ARIA2_CONNECT:` |
| `get_download_engine_status` | 无 | `Promise<DownloadEngineStatus>` | 查询当前 aria2 引擎连接/运行状态（下载页挂载与重启按钮 loading 结束确认用；前端同时监听 `download://status` 自动刷新） |
| `get_download_dir` | 无 | `Promise<string>` | 返回当前默认保存目录（与 `get_transfer_settings().defaultDownloadDir` 一致；首次默认 `%USERPROFILE%\Downloads\139PanNext`） |
| `validate_download_dir` | `{ path: string }` | `Promise<DownloadDirValidation>` | **纯校验 + 报告，不修改持久化设置**。规则：去首尾引号与空白保留内部空格、统一斜杠；拒绝空、设备保留名、结尾点/空格、非绝对路径；不存在尝试 `create_dir_all`（如实报告结果）；必须目录；真实创建/写入/删除唯一探针 `.pannext-wtest-<pid>-<rand>.tmp` 验证可写；用 `GetDiskFreeSpaceExW` 填 `freeBytes`。校验失败返回 `Ok({ valid: false, ..., error: '中文原因' })` 供设置页内嵌展示，不抛异常 |
| `set_download_dir` | `{ path: string }` | `Promise<TransferSettings>` | 内部跑与 `validate_download_dir` 完全相同的校验逻辑：`valid=true` 才原子写 `settings.json` 保存并立即生效（后续未显式传 `dir` 的新下载一律用新目录，同时 `changeGlobalOption` 同步 aria2 默认 `dir`），返回最新 `TransferSettings`；`valid=false` 返回 `Err("ERR_PATH_INVALID:路径不可用：...")` 或 `Err("ERR_PATH_NOT_WRITABLE:下载路径不可写，请更换目录或以管理员权限运行（...）")`，且**绝不改变原有设置** |

下载删除的安全提示文案（前端弹确认框固定文案）：
> 仅移除下载任务记录，不会删除已下载到本地的文件；未完成的临时文件（.aria2 控制文件及已下载部分）也会保留在磁盘上，稍后重试可继续下载。

### 3.6 原生辅助命令

| 命令名 | 参数（TS 平铺 key 与类型） | 返回类型 | 语义说明 |
|---|---|---|---|
| `open_local_path` | `{ path: string }` | `Promise<void>` | 路径不存在返回 `ERR_NOT_FOUND:`。若为目录：调 `explorer.exe "<path>"` 打开文件夹；若为文件：调 `explorer.exe /select,"<path>"` 打开所在文件夹并选中该文件（**默认定位选中而非直接执行文件**，防止误运行下载的可执行文件）。后端调用不阻塞等待 explorer 退出 |
| `get_security_info` | 无 | `Promise<SecurityInfo>` | 返回 `{ storageMode: 'dpapi', credentialPath, legacyPlaintextExists }`（`legacyPlaintextExists` 仅检查 `~/.cmcc139.json` 是否存在） |
| `get_app_paths` | 无 | `Promise<AppPaths>` | 返回应用数据目录、凭据/配置文件路径、默认下载目录、旧配置只读路径与 aria2c 可执行文件解析路径（便于「打开配置目录」和诊断展示） |

## 4. 事件契约（Tauri `emit` / `listen`）

前端统一用 `import { listen } from '@tauri-apps/api/event'`，组件 `onUnmounted` 时必须调用返回的 unlisten 函数取消监听，避免重复订阅。

| 事件名（`emit`/`listen`） | Payload TS 类型 | 触发时机与消费规则 |
|---|---|---|
| `transfer://updated` | `TransferUpdatedPayload`（即 `{ task: TransferTask }`） | **每次只推一个发生变更的上传任务**（统一采用单任务增量模式，不再混推全量数组）。后端对纯进度更新按单任务 500ms 节流，状态变化（入队/开始/暂停/完成/失败/取消）立即推送。前端按 `task.id` 在本地数组里找到并替换（或插入）。页面初次挂载与 `clear_completed_transfers` 后先调 `list_transfers` 拉全量快照再增量合并 |
| `login://status` | `LoginProgress`（与 `get_login_progress` 返回类型完全一致） | 登录任务创建、阶段推进（`opening`/`waiting_browser`/`capturing`/`verifying`）、15s 等待提示、成功（`done:true, running:false`）、取消、失败时推送。前端在 `done === true` 时调 `get_status` 刷新顶部账号栏；`running === false && !done` 时停止 loading 并展示 `error` 或取消提示 |
| `native-drop` | `{ paths: string[] }`（`NativeDropPayload`） | 主窗口原生文件/文件夹拖入：Rust 在 `.on_window_event` 中监听 `tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. })`，把 `paths` 转成绝对路径字符串数组（去空）后 `emit("native-drop", { paths })`。前端上传页监听后调 `enqueue_upload({ localPaths: payload.paths, remoteDir: 当前目录 })`（拖拽到文件列表项上不自动改 `remoteDir`，统一上传到当前目录，交互可预期）。注意 Tauri 原生拖拽开启时 HTML5 `drop` 不触发，统一只监听 `native-drop` |
| `download://updated` | `DownloadUpdatedPayload`（即 `{ tasks: DownloadTask[] }`） | aria2 轮询循环每 1s 经一次 `system.multicall` 汇总任务，与上次推送快照比较**有变化才 emit**；`add/pause/resume/remove/retry` 等操作成功后会立即额外触发一次刷新。采用**全量快照** `{ tasks }`，前端收到后直接 `downloads.value = payload.tasks` 整体替换，无需按 gid 合并（因为状态迁移、重试换 gid、删除会在同一帧原子反映） |
| `download://status` | `DownloadEngineStatus` | aria2 引擎状态变化时推送（`starting`/`running`/`disconnected` 自动重启中/`error` 重启失败/`stopped`）。下载页顶部据此显示引擎运行徽标与「重启 aria2 引擎」按钮：当 `state` 为 `'error'` 或 `'disconnected'` 时显示醒目提示，前端执行下载命令若捕获 `ERR_ARIA2_CONNECT` 也提示点击该按钮 |

## 5. 前端可直接调用的现成插件命令（JS 封装与底层 IPC 名）

`package.json` 已安装以下 `@tauri-apps/plugin-*` 包，前端**推荐直接用官方 JS 封装函数**（它们内部就是调用右列的插件命令，参数序列化已处理对）：

| 用途 | 官方 JS 调用（推荐） | 底层 Tauri 插件命令名（`invoke` 字符串，仅供核对权限） | 参数示例 |
|---|---|---|---|
| 选择上传文件（多选） | `import { open } from '@tauri-apps/plugin-dialog'` -> `await open({ multiple: true, directory: false })` | `plugin:dialog\|open` | 返回 `string[]`（或单选时 `string \| null`）；TS 需按多选用法断言为 `string[]` |
| 选择上传目录 | `await open({ directory: true, multiple: true })` | `plugin:dialog\|open` | 选中的目录绝对路径数组，传给 `enqueue_upload.localPaths`（后端递归展开） |
| 选择下载保存路径（单文件另存） | `import { save } from '@tauri-apps/plugin-dialog'` -> `await save({ defaultPath: item.name })` | `plugin:dialog\|save` | 返回 `string \| null`；对应 `add_cloud_downloads` 单文件传 `dir` 或兼容 `enqueue_download.singleFileSavePath` |
| 复制直链到剪贴板 | `import { writeText } from '@tauri-apps/plugin-clipboard-manager'` -> `await writeText(url)` | `plugin:clipboard-manager\|write_text` | `{ text: url }`（JS 封装已传对） |
| 系统通知（下载完成等） | `import { isPermissionGranted, requestPermission, sendNotification } from '@tauri-apps/plugin-notification'` | `plugin:notification\|notify`、`plugin:notification\|is_permission_granted`、`plugin:notification\|request_permission` | 首次通知前先检查 `isPermissionGranted()`，未授予则 `await requestPermission()`；获准后 `sendNotification({ title: '139PanNext', body: '下载已完成：文件名' })` |

补充说明：`@tauri-apps/plugin-opener` 也已安装，但本地文件/目录打开统一走本应用的 `open_local_path` 命令（后端 `explorer` 定位文件且防执行可执行文件）；直链弹窗「在浏览器打开」可用官方封装 `import { openUrl } from '@tauri-apps/plugin-opener'` -> `await openUrl(url)`（底层 `plugin:opener|open_url`）。本契约已在 §6 capabilities 中加入经源码核实的 `opener:allow-open-url` 与 `opener:allow-default-urls`（scope 自带 `http://*`、`https://*` 等），`http/https` 直链开箱可用；前端保留复制链接兜底作为异常降级即可。

## 6. 已落地的 `src-tauri/capabilities/default.json`

已写入仓库并逐项核对 `tauri-plugin-dialog 2.9.0`、`notification 2.8.1`、`clipboard-manager 2.5.0` 的真实权限名；主窗口专用，远程登录窗口未列入：

```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "description": "Capabilities for main local window only. Remote login window is intentionally excluded.",
  "windows": ["main"],
  "permissions": [
    "core:default",
    "core:event:default",
    "core:window:default",
    "dialog:allow-open",
    "dialog:allow-save",
    "clipboard-manager:allow-write-text",
    "notification:allow-is-permission-granted",
    "notification:allow-request-permission",
    "notification:allow-notify",
    "opener:allow-open-url",
    "opener:allow-default-urls"
  ]
}
```

### 安全边界说明（硬约束）

1. **`windows` 数组里只能有 `"main"`，绝不能加 `"login"` 或 `"*"`**：内嵌登录窗口 `"login"` 加载的是远程 URL `https://yun.139.com/`。一旦把 `"login"` 加进 capability，远程页面（或其引入的第三方脚本/XSS）就能调用剪贴板写入、系统通知、原生文件选择框乃至本地自定义命令。排除在外后，登录窗没有任何 Tauri 插件权限，数据回传完全走 Rust 侧 `webview.title()` / `webview.cookies()` 被动读取，安全可靠。
2. **自定义 `#[tauri::command]` 默认可被主窗口前端调用**：本文定义的业务命令放在 `lib.rs` 的 `.invoke_handler(tauri::generate_handler![...])` 中即可从主窗口 `invoke`，无需在 `capabilities` 里逐个声明权限名（Tauri 2 自定义命令的 capability 条目仅在命令额外挂 ACL 权限时才用）。同时确保 Tauri 配置中**不要**为远程域开启 `app.security.remoteApiAccess` 之类的远程访问范围。
3. **剪贴板最小权限**：只开 `clipboard-manager:allow-write-text`（复制下载直链），不开 `allow-read-text`（防止应用或页面悄悄读取用户剪贴板里的密码/口令）。`clipboard-manager:default` 是**空集**，必须显式写 `allow-write-text`。
4. **不装文件系统插件（`tauri-plugin-fs`）**：前端不直接读写磁盘；上传文件由后端按用户对话框/拖拽给出的绝对路径读取，下载目录校验与探针由后端 `validate_download_dir`/`set_download_dir` 执行，避免给 Web 前端开任意目录 fs 权限。
5. **CSP 兼容**：现有 `tauri.conf.json` 的 CSP 保持不变（`connect-src 'self' ipc: http://ipc.localhost`）。所有云端 API、OBS PUT、aria2 RPC 请求全部由 **Rust reqwest** 发出，不经过 Webview fetch，因此不受 CSP `connect-src` 限制，也不需要给 CSP 开外网域名白名单。

## 7. 后端实现自检对照清单（提交前端联调前逐项打勾）

- [ ] 所有 `#[tauri::command]` 函数均带 `rename_all = "camelCase"`，且参数是**顶层平铺参数**（例如 `fn list_dir(path: Option<String>, folder_id: Option<String>, domain: Option<String>, cloud_id: Option<String>, link_id: Option<String>)`），与 §3 表格 key 一一对应。
- [ ] 所有返回 struct 带 `#[serde(rename_all = "camelCase")]`；`FileItem.isDir`（不是 `is_dir`）、`TransferTask.canceled`（不是 `cancelled`）、`DownloadStatus.complete`（不是 `completed`）逐个核对。
- [ ] 任意命令错误/事件 payload 不含 `authorization`、authToken、`mail_cookies`、`rpc-secret`；错误字符串走 §1.2 前缀格式（短信风控为 `SMS_REQUIRED:<code>`）。
- [ ] `transfer://updated` 推 `{ task }` 单任务；`download://updated` 推 `{ tasks }` 全量快照；`login://status` 字段与 `LoginProgress` 完全一致。
- [ ] `aria2c` `system.multicall` 外层 `params` 是 `[ [4 个 methodCall] ]`，`token:<secret>` 放在每个子调用 `params` 数组首位（不在最外层）；`tell*` keys 不含不存在的 `"progress"` 键，含 `"files"`。
- [ ] `set_transfer_settings` 修改并发后立即触发 `changeGlobalOption` 与上传 watch 调度器，并原子写 `settings.json`；`validate_download_dir` 与 `set_download_dir` 共用同一校验函数。
