use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub total: u64,
    pub free: u64,
    pub used: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub logged_in: bool,
    pub account_masked: String,
    pub account: String,
    #[serde(rename = "type")]
    pub domain_type: String,
    pub client_type: String,
    pub cloud_id: String,
    pub has_mail_cookies: bool,
    pub personal_host: String,
    pub auth_expires_at_ms: Option<i64>,
    pub quota: Option<Quota>,
    /// F07：本机已保存的账号（仅脱敏摘要，不含任何凭据）。
    #[serde(default)]
    pub accounts: Vec<crate::accounts::AccountSummary>,
    /// F07：当前生效账号的稳定本地 key；未登录时为 None。
    #[serde(default)]
    pub current_account_key: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LoginMode {
    Embedded,
    External,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LoginStage {
    Idle,
    Opening,
    WaitingBrowser,
    Capturing,
    Verifying,
    Success,
    Canceled,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoginProgress {
    pub running: bool,
    pub mode: Option<LoginMode>,
    pub stage: LoginStage,
    pub message: String,
    pub done: bool,
    pub error: Option<String>,
}

impl Default for LoginProgress {
    fn default() -> Self {
        Self {
            running: false,
            mode: None,
            stage: LoginStage::Idle,
            message: String::new(),
            done: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileItem {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub created: String,
    pub updated: String,
    pub thumb: String,
    pub path: Option<String>,
    pub md5: Option<String>,
    /// 云端列表只读透传：是否被服务端标记为星标（本机收藏不写回、不合并）。
    #[serde(default)]
    pub starred: bool,
    /// 云端列表只读透传：服务端 starredAt（原样字符串，可能为空）。
    #[serde(default)]
    pub starred_at: Option<String>,
    /// 云端列表只读透传：服务端 userTags（只展示为“云端标签”，不写入本机标签存储）。
    #[serde(default)]
    pub user_tags: Vec<String>,
}

impl FileItem {
    pub fn virtual_root(id: String) -> Self {
        Self {
            id,
            name: "/".into(),
            size: 0,
            is_dir: true,
            created: String::new(),
            updated: String::new(),
            thumb: String::new(),
            path: None,
            md5: None,
            starred: false,
            starred_at: None,
            user_tags: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListDirResult {
    pub path: String,
    pub folder_id: String,
    pub domain: String,
    pub items: Vec<FileItem>,
    pub quota: Option<Quota>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TaskFailure {
    pub path: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchOpResult {
    pub total: usize,
    pub succeeded: usize,
    pub failed: Vec<TaskFailure>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TransferStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TransferTask {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub local_path: String,
    pub remote_path: String,
    pub total_bytes: u64,
    pub transferred_bytes: u64,
    pub status: TransferStatus,
    pub error: Option<String>,
    pub speed_bps: u64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnqueueUploadResult {
    pub task_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TransferSettings {
    pub download_concurrency: u32,
    pub upload_concurrency: u32,
    pub default_download_dir: String,
    pub max_upload_bps: u64,
    pub max_download_bps: u64,
    /// 任务进入完成/失败终态时是否发送系统通知；旧前端载荷缺省为 true。
    #[serde(default = "default_notify_on_complete")]
    pub notify_on_complete: bool,
}

/// 「任务完成通知」默认开启；旧 settings.json / 旧前端载荷缺少字段时回退到该值。
pub fn default_notify_on_complete() -> bool {
    true
}

impl Default for TransferSettings {
    fn default() -> Self {
        Self {
            download_concurrency: 4,
            upload_concurrency: 2,
            default_download_dir: String::new(),
            max_upload_bps: 0,
            max_download_bps: 0,
            notify_on_complete: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DownloadStatus {
    Active,
    Waiting,
    Paused,
    Complete,
    Error,
    Removed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DownloadSourceKind {
    Cloud,
    Url,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadTask {
    pub gid: String,
    pub name: String,
    pub status: DownloadStatus,
    pub progress: f64,
    pub total_bytes: u64,
    pub completed_bytes: u64,
    pub speed_bps: u64,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub dir: String,
    pub out: String,
    pub source_kind: DownloadSourceKind,
    pub remote_path: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddDownloadsResult {
    pub gids: Vec<String>,
    pub failed: Vec<TaskFailure>,
}

/// F20 跨窗口拖拽执行结果（单次会话消费后的动作回执）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteResult {
    pub action: String,
    pub succeeded: u32,
    pub failed: Vec<TaskFailure>,
    pub gids: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DownloadEngineState {
    Starting,
    Running,
    Disconnected,
    Error,
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DownloadEngineStatus {
    pub state: DownloadEngineState,
    pub message: String,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadUpdatedPayload {
    pub tasks: Vec<DownloadTask>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferUpdatedPayload {
    pub task: TransferTask,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadDirValidation {
    pub valid: bool,
    pub normalized_path: String,
    pub writable: bool,
    pub free_bytes: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecurityInfo {
    pub storage_mode: String,
    pub credential_path: String,
    pub legacy_plaintext_exists: bool,
    #[serde(default)]
    pub settings_corrupt_recovered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPaths {
    pub app_data_dir: String,
    pub config_dir: String,
    pub credential_path: String,
    pub settings_path: String,
    pub default_download_dir: String,
    pub legacy_config_path: String,
    pub aria2_bin_path: String,
}

// ── F01 回收站（personal_new）─────────────────────────────────────────────

/// 回收站条目。`fileId/name/type/size` 与文件列表同族，`trashedAt/trashedReason/remainingTime`
/// 为 `/hcy/recyclebin/list` 实测返回字段；缺失时用空串/0/None 容错。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecycleItem {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    pub trashed_at: String,
    pub trashed_reason: String,
    /// 服务端原始 `remainingTime` 文本（量纲未留证，仅作展示回退）。
    pub remaining_time: String,
    /// 由 `remainingTime` 启发式估算的剩余天数；无法识别为 None。
    pub remaining_days: Option<i64>,
    pub parent_id: String,
    pub trash_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecycleListResult {
    pub items: Vec<RecycleItem>,
    /// 下一页游标；为空表示没有更多。
    pub next_cursor: String,
}

/// 异步回收站任务的最终结果。`status` 为归一化终态（当前只可能是 `Succeed`）；
/// `failures` 非空表示任务整体成功但批内存在部分失败（`batchFileResults` 明细）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RecycleTaskResult {
    pub task_id: String,
    pub status: String,
    pub task_type: i64,
    pub failures: Vec<TaskFailure>,
}
