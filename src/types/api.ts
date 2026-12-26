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
  accounts?: AccountSummary[];    // F07：已保存账号的脱敏列表（不含任何凭据）；旧后端/旧测试夹具可缺省
  currentAccountKey?: string | null; // F07：当前账号的稳定本地 key，未登录为 null
}

// ================= 多账号（F07） =================
export interface AccountSummary {
  accountKey: string;             // 稳定本地 account_key（acct_<16 hex>），非凭据
  accountMasked: string;          // 脱敏账号（手机号 138****8000 / 邮箱前 2 位）
  isCurrent: boolean;
  hasMailCookies: boolean;
  updatedAtMs: number;
  lastUsedAtMs: number;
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
  /** F13：云端列表返回的星标标记（只读提示，不代表本机收藏） */
  starred?: boolean;
  /** F13：云端星标时间（只读提示） */
  starredAt?: string | null;
  /** F13：云端列表返回的标签名（只读提示，不写入本机标签） */
  userTags?: string[];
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
  notifyOnComplete?: boolean;  // 任务完成/失败系统通知开关；旧载荷缺失时视为 true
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
  settingsCorruptRecovered?: boolean; // settings.json 损坏已备份并回退默认值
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

// ================= F05 全盘关键词搜索（search_files）=================
export type SearchTypeFilter = 'all' | 'folder' | 'file';

/** 服务端 SearchFile 响应 rows[] 的稳健映射结果（后端 `SearchFileItem`）。 */
export interface SearchFileItem {
  id: string;
  name: string;
  isDir: boolean;
  /** 服务端原始 type 字符串（目录为 "2"） */
  type: string;
  category: string;
  /** 父目录 ID；可能是 "root" 而非 "/" */
  parentFileId: string;
  /** 展示/定位用名称路径，如 "/照片/报告.pdf" */
  namePath: string;
  /** ID 路径，如 "/d1/f1" */
  idPath: string;
  /** 字节；服务端缺省/非法时为 0 */
  size: number;
  /** 更新时间原文；缺省为空串 */
  updated: string;
}

/** 后端 `search_files` 命令返回的一页结果（`SearchFilesResult`）。 */
export interface SearchFilesResult {
  keyword: string;
  page: number;
  pageSize: number;
  startNum: number;
  stopNum: number;
  /** 服务端 total/count 计数（不小于已返回条目数） */
  total: number;
  count: number;
  hasMore: boolean;
  /** 服务端是否真的返回了 total/count */
  totalExact: boolean;
  /** 生效的类型筛选 all/folder/file */
  typeFilter: string;
  /** 当前页条目（类型筛选已在后端对当前页应用） */
  items: SearchFileItem[];
}

export interface SearchFilesQuery {
  keyword: string;
  /** all/folder/file；all 时后端等价于不筛选 */
  fileType?: SearchTypeFilter | null;
  page?: number | null;
  pageSize?: number | null;
}

// ================= 回收站（F01 personal_new） =================
export interface RecycleItem {
  id: string;
  name: string;
  size: number | null;
  isDir: boolean;
  trashedAt: string | null;
  trashedReason: string | null;
  remainingTime: string | null;
  remainingDays: number | null;
  parentId: string | null;
  trashPath: string | null;
}

export interface RecycleListResult {
  items: RecycleItem[];
  nextCursor: string | null;
}

export interface RecycleTaskResult {
  taskId: string;
  status: string;
  taskType: string | null;
  failures: TaskFailure[];
}

// ================= 桌面自动更新（仅用户主动检查/确认安装） =================
export type UpdatePhase =
  | 'notConfigured'
  | 'idle'
  | 'checking'
  | 'upToDate'
  | 'available'
  | 'downloading'
  | 'readyToInstall'
  | 'installing'
  | 'installedPendingRestart'
  | 'failed';

export interface UpdateFailure {
  code: string;
  message: string;
  stage: string;
}

export interface UpdateInfo {
  currentVersion: string;
  version: string;
  notes?: string | null;
  publishedAt?: string | null;
}

export interface UpdateProgress {
  downloadedBytes: number;
  totalBytes?: number | null;
  percent?: number | null;
}

export interface UpdateSnapshot {
  currentVersion: string;
  configured: boolean;
  phase: UpdatePhase;
  update?: UpdateInfo | null;
  progress?: UpdateProgress | null;
  error?: UpdateFailure | null;
  canCancel: boolean;
}

export interface UpdateActivity {
  uploadIds: string[];
  downloadIds: string[];
  uploads: number;
  downloads: number;
  total: number;
}
