//! F02：上传/下载队列的跨进程持久化存储层。
//!
//! 设计目标：
//! - 上传队列与下载队列各一个分区，写入应用数据目录下的 `transfer_queue.json`；
//! - 同目录临时文件 + `sync_all` + rename 的原子替换（Windows 上对杀毒/索引器短暂占用做重试）；
//! - 文件带 `schemaVersion` / `revision` / `updatedAt`，损坏、截断、未知版本时留备份、重建并写可读日志；
//! - 每次落盘前在跨进程锁文件保护下重读磁盘最新版本，只覆盖本进程修改过的分区（为 F16 多进程共享打基础）；
//! - 高频进度事件走 `PersistUrgency::Throttled`，按最小间隔合并写入，避免磁盘抖动；
//! - 日志与错误信息统一经过 [`redact_sensitive`]，不落 token / Cookie / 签名 URL / 密码。
//!
//! 该模块不依赖 tauri / aria2，只依赖 `crate::types` 与 serde，可被 F16 直接复用。

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::types::{DownloadSourceKind, DownloadStatus, FileItem, TransferStatus};

/// 队列状态文件名（位于应用数据目录下）。
pub const QUEUE_FILE_NAME: &str = "transfer_queue.json";
/// 持久化日志文件名（与队列文件同目录）。
pub const QUEUE_LOG_FILE_NAME: &str = "transfer_queue.log";
/// 跨进程锁文件名（与队列文件同目录）。
pub const QUEUE_LOCK_FILE_NAME: &str = "transfer_queue.lock";
/// 当前队列文件 schema 版本。
pub const QUEUE_SCHEMA_VERSION: u32 = 1;
/// 终态历史上限（上传与下载各自独立计算）。
pub const DEFAULT_MAX_HISTORY: usize = 200;
/// 高频进度事件的最小落盘间隔（毫秒）。
pub const DEFAULT_MIN_PROGRESS_INTERVAL_MS: u64 = 2000;
/// 跨进程锁等待上限（毫秒）。
pub const DEFAULT_LOCK_TIMEOUT_MS: u64 = 5000;
/// 日志超过该大小后轮转为 `.1`。
const LOG_MAX_BYTES: u64 = 256 * 1024;

// ---------------------------------------------------------------------------
// 持久化结构
// ---------------------------------------------------------------------------

/// 上传任务持久化记录。
///
/// 刻意不复用运行时 `TransferTask`：运行时字段（速度、session、part_done 等）不属于
/// 持久化契约，恢复时由 `queue_recovery` 重新推导。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedUpload {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub local_path: String,
    #[serde(default)]
    pub remote_path: String,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub transferred_bytes: u64,
    #[serde(default)]
    pub status: TransferStatus,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    /// F07：创建该任务时生效的稳定本地账号 key（旧队列记录缺省为空，读取时视作当前账号）。
    #[serde(default)]
    pub account_key: String,
}

/// 下载任务持久化记录。
///
/// aria2 的 GID 在 aria2 进程退出后失效，因此除 GID 外还要保存重新 `addUri` 所需的全部
/// 业务元数据：来源、云盘条目/远端路径/域、直链（可能为临时签名 URL）、输出目录/文件名。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedDownload {
    #[serde(default)]
    pub gid: String,
    #[serde(default = "default_download_source_kind")]
    pub source_kind: DownloadSourceKind,
    #[serde(default)]
    pub remote_path: Option<String>,
    #[serde(default)]
    pub cloud_item: Option<FileItem>,
    #[serde(default)]
    pub cloud_domain: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub dir: String,
    #[serde(default)]
    pub out: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default = "default_download_status")]
    pub status: DownloadStatus,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub completed_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
    #[serde(default)]
    pub updated_at: i64,
    /// F07：创建该任务时生效的稳定本地账号 key（旧队列记录缺省为空，读取时视作当前账号）。
    #[serde(default)]
    pub account_key: String,
}

fn default_download_source_kind() -> DownloadSourceKind {
    DownloadSourceKind::Url
}

/// 字段缺失时按“已移除的历史项”处理，避免未知旧条目被误当成活跃任务重新下载。
fn default_download_status() -> DownloadStatus {
    DownloadStatus::Removed
}

impl Default for PersistedDownload {
    fn default() -> Self {
        Self {
            gid: String::new(),
            // 缺省按直链下载处理（云盘条目通常带完整 cloudItem/remotePath，不依赖缺省值）。
            source_kind: DownloadSourceKind::Url,
            remote_path: None,
            cloud_item: None,
            cloud_domain: None,
            url: String::new(),
            dir: String::new(),
            out: String::new(),
            created_at: 0,
            // 缺省状态视为已结束的历史项，避免把字段缺失的旧条目误当成活跃任务重新下载。
            status: DownloadStatus::Removed,
            paused: false,
            completed_bytes: 0,
            total_bytes: 0,
            error_code: None,
            error_message: None,
            updated_at: 0,
            account_key: String::new(),
        }
    }
}

/// 队列文件顶层结构。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueState {
    pub schema_version: u32,
    pub revision: u64,
    pub updated_at: i64,
    pub uploads: Vec<PersistedUpload>,
    pub downloads: Vec<PersistedDownload>,
}

impl Default for QueueState {
    fn default() -> Self {
        Self {
            schema_version: QUEUE_SCHEMA_VERSION,
            revision: 0,
            updated_at: 0,
            uploads: Vec::new(),
            downloads: Vec::new(),
        }
    }
}

impl Default for TransferStatus {
    fn default() -> Self {
        TransferStatus::Queued
    }
}

/// 队列文件加载结果分类（用于日志/诊断，不参与控制流）。
#[derive(Debug, Clone, PartialEq)]
pub enum QueueLoadStatus {
    /// 首次启动，队列文件不存在，已创建空队列。
    Fresh,
    /// 正常加载（可能跳过了个别坏条目，见 `skipped_*`）。
    Loaded,
    /// 文件损坏/截断/顶层结构非法，已备份原文件并重建空队列。
    CorruptRebuilt { backup: Option<String> },
    /// schema 版本不受支持，已备份原文件并重建空队列。
    UnsupportedVersion { found: u32, backup: Option<String> },
    /// 读取队列文件失败（权限、路径被占用等），本次以空队列启动并保留原文件。
    ReadFailed,
}

impl QueueLoadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            QueueLoadStatus::Fresh => "fresh",
            QueueLoadStatus::Loaded => "loaded",
            QueueLoadStatus::CorruptRebuilt { .. } => "corrupt_rebuilt",
            QueueLoadStatus::UnsupportedVersion { .. } => "unsupported_version",
            QueueLoadStatus::ReadFailed => "read_failed",
        }
    }
}

/// 启动加载报告。
#[derive(Debug, Clone, PartialEq)]
pub struct QueueLoadReport {
    pub status: QueueLoadStatus,
    pub warnings: Vec<String>,
    pub skipped_uploads: usize,
    pub skipped_downloads: usize,
    pub revision: u64,
}

impl Default for QueueLoadReport {
    fn default() -> Self {
        Self {
            status: QueueLoadStatus::Fresh,
            warnings: Vec::new(),
            skipped_uploads: 0,
            skipped_downloads: 0,
            revision: 0,
        }
    }
}

/// 写入紧迫度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersistUrgency {
    /// 状态迁移/入队/取消/完成等关键变化：立即落盘。
    Now,
    /// 进度类高频事件：按 `min_progress_interval_ms` 节流合并落盘，未落盘的脏区由后台任务兜底刷盘。
    Throttled,
}

/// 存储层可调参数（测试可注入较小/较大的间隔）。
#[derive(Debug, Clone)]
pub struct QueueStoreOptions {
    pub min_progress_interval_ms: u64,
    pub lock_timeout_ms: u64,
    pub max_history: usize,
}

impl Default for QueueStoreOptions {
    fn default() -> Self {
        Self {
            min_progress_interval_ms: DEFAULT_MIN_PROGRESS_INTERVAL_MS,
            lock_timeout_ms: DEFAULT_LOCK_TIMEOUT_MS,
            max_history: DEFAULT_MAX_HISTORY,
        }
    }
}

// ---------------------------------------------------------------------------
// 脱敏
// ---------------------------------------------------------------------------

/// 去掉文本中的 URL 与凭据样式的 `key=value` / `key: value`，用于日志与持久化错误信息。
pub fn redact_sensitive(input: &str) -> String {
    static URL_RE: OnceLock<Regex> = OnceLock::new();
    static KV_RE: OnceLock<Regex> = OnceLock::new();
    let url_re = URL_RE.get_or_init(|| Regex::new(r#"(?i)https?://[^\s"'<>]+"#).expect("url regex"));
    let kv_re = KV_RE.get_or_init(|| {
        Regex::new(
            r#"(?i)\b(cookie|set-cookie|authorization|proxy-authorization|access[_-]?token|refresh[_-]?token|token|password|passwd|pwd|secret|signature|sign|upload[_-]?url|download[_-]?url|uploadurl|downloadurl)\b\s*[:=]\s*(?:bearer\s+|basic\s+)?[^\s;&,"'<>]+"#,
        )
        .expect("kv regex")
    });
    let step1 = url_re.replace_all(input, "<已脱敏链接>");
    let step2 = kv_re.replace_all(&step1, |caps: &regex::Captures| format!("{}=<已脱敏>", &caps[1]));
    step2.into_owned()
}

// ---------------------------------------------------------------------------
// 历史裁剪
// ---------------------------------------------------------------------------

/// 保留所有非终态上传 + 最近 `max_history` 条终态（按 updated_at、created_at 倒序），保持原顺序。
pub fn prune_uploads(uploads: &mut Vec<PersistedUpload>, max_history: usize) {
    let mut terminal_keys: Vec<(usize, i64, i64)> = uploads
        .iter()
        .enumerate()
        .filter(|(_, u)| is_terminal_upload_status(u.status))
        .map(|(i, u)| (i, u.updated_at, u.created_at))
        .collect();
    terminal_keys.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)).then_with(|| a.0.cmp(&b.0)));
    let keep: HashSet<usize> = terminal_keys.into_iter().take(max_history).map(|(i, _, _)| i).collect();
    let mut idx = 0usize;
    uploads.retain(|u| {
        let i = idx;
        idx += 1;
        !is_terminal_upload_status(u.status) || keep.contains(&i)
    });
}

/// 保留所有未完成下载（Active/Waiting/Paused）+ 最近 `max_history` 条终态（Complete/Error），保持原顺序。
pub fn prune_downloads(downloads: &mut Vec<PersistedDownload>, max_history: usize) {
    let mut terminal_keys: Vec<(usize, i64, i64)> = downloads
        .iter()
        .enumerate()
        .filter(|(_, d)| matches!(d.status, DownloadStatus::Complete | DownloadStatus::Error | DownloadStatus::Removed))
        .map(|(i, d)| (i, d.updated_at, d.created_at))
        .collect();
    terminal_keys.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)).then_with(|| a.0.cmp(&b.0)));
    let keep: HashSet<usize> = terminal_keys.into_iter().take(max_history).map(|(i, _, _)| i).collect();
    let mut idx = 0usize;
    downloads.retain(|d| {
        let i = idx;
        idx += 1;
        !matches!(d.status, DownloadStatus::Complete | DownloadStatus::Error | DownloadStatus::Removed) || keep.contains(&i)
    });
}

fn is_terminal_upload_status(status: TransferStatus) -> bool {
    matches!(status, TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Canceled)
}

// ---------------------------------------------------------------------------
// 加载 / 解析
// ---------------------------------------------------------------------------

struct ParsedQueue {
    state: QueueState,
    skipped_uploads: usize,
    skipped_downloads: usize,
}

enum ParseErr {
    Corrupt(String),
    UnsupportedVersion(u32),
}

enum DiskLoad {
    Missing,
    Valid(QueueState),
    Invalid(String),
    Unsupported(u32),
    /// 读取本身失败（IO/权限/路径被占用），无法判断内容是否有效；写入方必须放弃本次写入。
    Unreadable(String),
}

fn parse_queue_root(root: Value) -> Result<ParsedQueue, ParseErr> {
    let obj = root
        .as_object()
        .ok_or_else(|| ParseErr::Corrupt("顶层不是 JSON 对象".to_string()))?;
    let version_value = obj
        .get("schemaVersion")
        .ok_or_else(|| ParseErr::Corrupt("缺少 schemaVersion 字段".to_string()))?;
    let version_u64 = version_value
        .as_u64()
        .ok_or_else(|| ParseErr::Corrupt("schemaVersion 不是非负整数".to_string()))?;
    if version_u64 != QUEUE_SCHEMA_VERSION as u64 {
        return Err(ParseErr::UnsupportedVersion(version_u64.min(u32::MAX as u64) as u32));
    }
    let revision = obj.get("revision").and_then(Value::as_u64).unwrap_or(0);
    let updated_at = obj.get("updatedAt").and_then(Value::as_i64).unwrap_or(0);
    let mut skipped_uploads = 0usize;
    let mut skipped_downloads = 0usize;

    let mut uploads: Vec<PersistedUpload> = Vec::new();
    let mut seen_uploads: HashSet<String> = HashSet::new();
    match obj.get("uploads") {
        Some(Value::Array(items)) => {
            for item in items {
                match serde_json::from_value::<PersistedUpload>(item.clone()) {
                    Ok(u) => {
                        if u.id.is_empty() || !seen_uploads.insert(u.id.clone()) {
                            skipped_uploads += 1;
                        } else {
                            uploads.push(u);
                        }
                    }
                    Err(_) => skipped_uploads += 1,
                }
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => skipped_uploads += 1,
    }

    let mut downloads: Vec<PersistedDownload> = Vec::new();
    let mut seen_downloads: HashSet<String> = HashSet::new();
    match obj.get("downloads") {
        Some(Value::Array(items)) => {
            for item in items {
                match serde_json::from_value::<PersistedDownload>(item.clone()) {
                    Ok(d) => {
                        if d.gid.is_empty() || !seen_downloads.insert(d.gid.clone()) {
                            skipped_downloads += 1;
                        } else {
                            downloads.push(d);
                        }
                    }
                    Err(_) => skipped_downloads += 1,
                }
            }
        }
        Some(Value::Null) | None => {}
        Some(_) => skipped_downloads += 1,
    }

    Ok(ParsedQueue {
        state: QueueState {
            schema_version: QUEUE_SCHEMA_VERSION,
            revision,
            updated_at,
            uploads,
            downloads,
        },
        skipped_uploads,
        skipped_downloads,
    })
}

fn parse_bytes(bytes: &[u8]) -> Result<ParsedQueue, ParseErr> {
    let root: Value = serde_json::from_slice(bytes).map_err(|e| ParseErr::Corrupt(format!("JSON 解析失败：{e}")))?;
    parse_queue_root(root)
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn backup_queue_file(path: &Path, suffix: &str) -> Option<PathBuf> {
    let file_name = path.file_name()?.to_string_lossy().to_string();
    let stamp = now_unix_ms();
    let mut target = None;
    for attempt in 0..100u32 {
        let candidate = path.with_file_name(format!("{file_name}.{suffix}-{stamp}-{attempt}"));
        if !candidate.exists() {
            target = Some(candidate);
            break;
        }
    }
    let target = target?;
    match fs::rename(path, &target) {
        Ok(()) => Some(target),
        Err(_) => {
            // 同一目录 rename 理论上不会跨设备失败；退化为复制后删除源文件（复制失败则保留原地）。
            if fs::copy(path, &target).is_ok() {
                let _ = fs::remove_file(path);
                Some(target)
            } else {
                let _ = fs::remove_file(&target);
                None
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 日志（可读、脱敏、轮转）
// ---------------------------------------------------------------------------

fn append_log_line(log_path: &Path, level: &str, msg: &str) {
    let line = format!("[{}] [{level}] {}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), redact_sensitive(msg));
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let size = fs::metadata(log_path).map(|m| m.len()).unwrap_or(0);
    if size > LOG_MAX_BYTES {
        let rotated = log_path.with_extension("log.1");
        let _ = fs::remove_file(&rotated);
        let _ = fs::rename(log_path, &rotated);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = f.write_all(line.as_bytes());
        let _ = f.flush();
    }
}

// ---------------------------------------------------------------------------
// 原子写 / 跨进程锁
// ---------------------------------------------------------------------------

fn atomic_write_json(path: &Path, state: &QueueState) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("ERR_QUEUE_STORE:创建队列目录失败：{e}"))?;
        }
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| format!("ERR_QUEUE_STORE:序列化队列失败：{e}"))?;
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| QUEUE_FILE_NAME.to_string());
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    let mut tmp_path: Option<PathBuf> = None;
    let mut tmp_file: Option<File> = None;
    for attempt in 0..8u32 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = path.with_file_name(format!(
            ".{file_name}.tmp-{}-{}-{}",
            std::process::id(),
            seq,
            attempt
        ));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(f) => {
                tmp_path = Some(candidate);
                tmp_file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("ERR_QUEUE_STORE:创建队列临时文件失败：{e}")),
        }
    }
    let (tmp, mut file) = match (tmp_path, tmp_file) {
        (Some(t), Some(f)) => (t, f),
        _ => return Err("ERR_QUEUE_STORE:创建队列临时文件失败：临时文件名冲突".to_string()),
    };

    let write_res = (|| -> std::io::Result<()> {
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        drop(file);
        let _ = fs::remove_file(&tmp);
        return Err(format!("ERR_QUEUE_STORE:写入队列临时文件失败：{e}"));
    }
    drop(file);

    // Windows 上目标文件被短暂占用时 rename 会返回共享冲突，重试几次。
    let mut last_err: Option<std::io::Error> = None;
    for attempt in 0..6u32 {
        match fs::rename(&tmp, path) {
            Ok(()) => {
                last_err = None;
                break;
            }
            Err(e) => {
                last_err = Some(e);
                if attempt < 5 {
                    std::thread::sleep(Duration::from_millis(10 * (attempt as u64 + 1)));
                }
            }
        }
    }
    if let Some(e) = last_err {
        let _ = fs::remove_file(&tmp);
        return Err(format!("ERR_QUEUE_STORE:替换队列文件失败：{e}"));
    }
    // 目录项刷盘：Unix 上对父目录 fsync；Windows 不支持目录句柄 fsync，忽略。
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

struct FileLockGuard {
    #[cfg(windows)]
    _file: Option<File>,
    #[cfg(not(windows))]
    path: Option<PathBuf>,
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            self._file = None;
        }
        #[cfg(not(windows))]
        {
            if let Some(path) = self.path.take() {
                let _ = fs::remove_file(path);
            }
        }
    }
}

#[cfg(windows)]
fn try_os_lock(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    // share_mode(0)：其他进程在本句柄关闭前无法再次打开该文件，起到跨进程互斥作用；
    // 进程崩溃退出时系统自动释放句柄，不会留下死锁文件。
    OpenOptions::new().read(true).write(true).create(true).share_mode(0).open(path)
}

#[cfg(not(windows))]
fn try_os_lock(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).create_new(true).open(path)
}

fn is_lock_contention(e: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(e.raw_os_error(), Some(32) | Some(33))
    }
    #[cfg(not(windows))]
    {
        e.kind() == std::io::ErrorKind::AlreadyExists
    }
}

// ---------------------------------------------------------------------------
// QueueStore
// ---------------------------------------------------------------------------

#[derive(Default, Clone, Copy)]
struct DirtySections {
    uploads: bool,
    downloads: bool,
}

impl DirtySections {
    fn any(&self) -> bool {
        self.uploads || self.downloads
    }
}

struct StoreInner {
    state: QueueState,
    revision: u64,
    dirty: DirtySections,
    last_write: Option<Instant>,
    last_error: Option<(Instant, String)>,
    writes_total: u64,
    skipped_throttled: u64,
}

/// 可复用的队列持久化存储。
///
/// 所有写入都经内部互斥锁串行化，并在跨进程锁保护下先读磁盘最新版本再合并，因此：
/// - 同一进程内多个线程并发 `replace_*` 不会丢更新；
/// - 多个 `QueueStore` 实例（或 F16 的多进程）各写各的分区时，未被修改的分区取磁盘最新值；
/// - 外部进程更新了磁盘时可用 [`QueueStore::refresh_from_disk`] 感知最新 `revision`。
pub struct QueueStore {
    path: PathBuf,
    log_path: PathBuf,
    lock_path: PathBuf,
    inner: Mutex<StoreInner>,
    options: QueueStoreOptions,
    load_report: QueueLoadReport,
    log_gate: Mutex<()>,
}

impl QueueStore {
    /// 以默认参数打开队列文件；任何错误都不会 panic，最坏情况退化为内存队列并继续重试落盘。
    pub fn open(path: PathBuf) -> (Arc<QueueStore>, QueueLoadReport) {
        Self::open_with_options(path, QueueStoreOptions::default())
    }

    /// F16：附着到桌面 GUI 的统一队列时，CLI/MCP 只需要一个不读写队列文件的空壳存储。
    ///
    /// 该实例不接入上传/下载管理器；任何意外的持久化调用都会因为路径为空而失败，
    /// 不会在用户数据目录、临时目录或队列日志中留下第二个写者。
    pub fn detached() -> (Arc<QueueStore>, QueueLoadReport) {
        let report = QueueLoadReport::default();
        let store = Arc::new(QueueStore {
            path: PathBuf::new(),
            log_path: PathBuf::new(),
            lock_path: PathBuf::new(),
            inner: Mutex::new(StoreInner {
                state: QueueState::default(),
                revision: 0,
                dirty: DirtySections::default(),
                last_write: None,
                last_error: None,
                writes_total: 0,
                skipped_throttled: 0,
            }),
            options: QueueStoreOptions::default(),
            load_report: report.clone(),
            log_gate: Mutex::new(()),
        });
        (store, report)
    }

    pub fn open_with_options(path: PathBuf, options: QueueStoreOptions) -> (Arc<QueueStore>, QueueLoadReport) {
        let log_path = path.with_file_name(QUEUE_LOG_FILE_NAME);
        let lock_path = path.with_file_name(QUEUE_LOCK_FILE_NAME);
        let mut report = QueueLoadReport::default();
        let mut state;
        let mut need_create = false;

        match fs::read(&path) {
            Ok(bytes) => match parse_bytes(&bytes) {
                Ok(parsed) => {
                    state = parsed.state;
                    report.skipped_uploads = parsed.skipped_uploads;
                    report.skipped_downloads = parsed.skipped_downloads;
                    if parsed.skipped_uploads + parsed.skipped_downloads > 0 {
                        let msg = format!(
                            "队列文件中有 {} 条上传 / {} 条下载记录格式非法或重复，已跳过这些记录并保留其余任务",
                            parsed.skipped_uploads, parsed.skipped_downloads
                        );
                        append_log_line(&log_path, "WARN", &msg);
                        report.warnings.push(msg);
                    }
                    report.status = QueueLoadStatus::Loaded;
                }
                Err(ParseErr::UnsupportedVersion(found)) => {
                    let backup = backup_queue_file(&path, &format!("unsupported-v{found}"));
                    let backup_name = backup.as_ref().map(|p| p.to_string_lossy().to_string());
                    let msg = format!(
                        "队列文件 schema 版本 v{found} 不受当前版本（v{QUEUE_SCHEMA_VERSION}）支持，已备份为 {}，并重建为空队列",
                        backup_name.clone().unwrap_or_else(|| "(备份失败，原文件未删除)".to_string())
                    );
                    append_log_line(&log_path, "WARN", &msg);
                    report.warnings.push(msg);
                    report.status = QueueLoadStatus::UnsupportedVersion { found, backup: backup_name };
                    state = QueueState::default();
                    need_create = true;
                }
                Err(ParseErr::Corrupt(detail)) => {
                    let detail = redact_sensitive(&detail);
                    let backup = backup_queue_file(&path, "corrupt");
                    let backup_name = backup.as_ref().map(|p| p.to_string_lossy().to_string());
                    let msg = format!(
                        "队列文件损坏或截断（{detail}），已备份为 {}，并重建为空队列；备份文件保留未删除",
                        backup_name.clone().unwrap_or_else(|| "(备份失败，原文件将被覆盖)".to_string())
                    );
                    append_log_line(&log_path, "WARN", &msg);
                    report.warnings.push(msg);
                    report.status = QueueLoadStatus::CorruptRebuilt { backup: backup_name };
                    state = QueueState::default();
                    need_create = true;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                report.status = QueueLoadStatus::Fresh;
                state = QueueState::default();
                need_create = true;
            }
            Err(e) => {
                let msg = format!("读取队列文件失败（{e}），本次以空队列启动并保留原文件；后续写入可能失败，将自动重试");
                append_log_line(&log_path, "WARN", &msg);
                report.warnings.push(msg);
                report.status = QueueLoadStatus::ReadFailed;
                state = QueueState::default();
            }
        }

        if need_create {
            state.revision = 1;
            state.updated_at = now_unix_ms();
            if let Err(e) = atomic_write_json(&path, &state) {
                let msg = format!("初始化队列文件失败（{e}），将仅在内存中维护队列并持续重试落盘");
                append_log_line(&log_path, "WARN", &msg);
                report.warnings.push(msg);
                state.revision = 0;
            }
        }
        report.revision = state.revision;

        let store = Arc::new(QueueStore {
            path,
            log_path,
            lock_path,
            inner: Mutex::new(StoreInner {
                state,
                revision: report.revision,
                dirty: DirtySections::default(),
                last_write: None,
                last_error: None,
                writes_total: 0,
                skipped_throttled: 0,
            }),
            options,
            load_report: report.clone(),
            log_gate: Mutex::new(()),
        });
        (store, report)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    pub fn load_report(&self) -> &QueueLoadReport {
        &self.load_report
    }

    pub fn max_history(&self) -> usize {
        self.options.max_history
    }

    pub fn options(&self) -> &QueueStoreOptions {
        &self.options
    }

    /// 当前内存中的完整状态快照（不访问磁盘）。
    pub fn snapshot(&self) -> QueueState {
        self.inner.lock().state.clone()
    }

    /// 最近一次成功落盘或从磁盘加载的 revision。
    pub fn revision(&self) -> u64 {
        self.inner.lock().revision
    }

    pub fn has_pending(&self) -> bool {
        self.inner.lock().dirty.any()
    }

    /// 成功写盘次数（不含被节流跳过与失败的写）。
    pub fn writes_total(&self) -> u64 {
        self.inner.lock().writes_total
    }

    /// 被节流跳过（延迟到后台刷盘）的次数。
    pub fn throttled_skips(&self) -> u64 {
        self.inner.lock().skipped_throttled
    }

    /// 替换上传分区（整表快照）并按紧迫度落盘。
    pub fn replace_uploads(&self, uploads: Vec<PersistedUpload>, urgency: PersistUrgency) -> Result<bool, String> {
        let mut inner = self.inner.lock();
        inner.state.uploads = uploads;
        inner.dirty.uploads = true;
        self.flush_by_urgency(&mut inner, urgency)
    }

    /// 替换下载分区（整表快照）并按紧迫度落盘。
    pub fn replace_downloads(&self, downloads: Vec<PersistedDownload>, urgency: PersistUrgency) -> Result<bool, String> {
        let mut inner = self.inner.lock();
        inner.state.downloads = downloads;
        inner.dirty.downloads = true;
        self.flush_by_urgency(&mut inner, urgency)
    }

    /// 通用更新入口（F16 扩展点）：在内部锁内修改整份状态并把两个分区都标记为脏。
    pub fn update_all<F: FnOnce(&mut QueueState)>(&self, f: F, urgency: PersistUrgency) -> Result<bool, String> {
        let mut inner = self.inner.lock();
        f(&mut inner.state);
        inner.dirty.uploads = true;
        inner.dirty.downloads = true;
        self.flush_by_urgency(&mut inner, urgency)
    }

    /// 把未落盘的脏区写盘（供后台任务/退出钩子调用）；没有脏区时返回 `Ok(false)` 且不写盘。
    pub fn flush_pending(&self) -> Result<bool, String> {
        let mut inner = self.inner.lock();
        if !inner.dirty.any() {
            return Ok(false);
        }
        self.flush_locked(&mut inner, false)
    }

    /// 感知磁盘上是否有其他进程写入的更新版本。
    ///
    /// - 本实例没有未落盘修改且磁盘 revision 更大时，返回 `Some(最新状态)` 并同步内存缓存；
    /// - 否则返回 `None`（本实例有脏区时不会用磁盘覆盖内存，下一次落盘会以磁盘为基线合并）。
    pub fn refresh_from_disk(&self) -> Result<Option<QueueState>, String> {
        let mut inner = self.inner.lock();
        if inner.dirty.any() {
            return Ok(None);
        }
        let _guard = self.acquire_lock()?;
        match read_disk_for_update(&self.path) {
            DiskLoad::Valid(state) => {
                if state.revision > inner.revision {
                    inner.state = state.clone();
                    inner.revision = state.revision;
                    Ok(Some(state))
                } else {
                    Ok(None)
                }
            }
            _ => Ok(None),
        }
    }

    /// 后台兜底刷盘任务（1s 检查一次脏区），确保被节流跳过的进度最终落盘。
    pub fn spawn_flush_task(self: &Arc<Self>) {
        let store = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(1000));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                if store.has_pending() {
                    // 落盘含文件 IO 与跨进程锁等待，放到阻塞线程池，避免占用异步运行时工作线程。
                    let s = store.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = s.flush_pending();
                    })
                    .await;
                }
            }
        });
    }

    // ----- 内部实现 -----

    fn log(&self, level: &str, msg: &str) {
        let _gate = self.log_gate.lock();
        append_log_line(&self.log_path, level, msg);
    }

    fn log_error_throttled(&self, inner: &mut StoreInner, err: &str) {
        let safe = redact_sensitive(err);
        let now = Instant::now();
        let should_log = match &inner.last_error {
            Some((t, prev)) => now.duration_since(*t) >= Duration::from_secs(30) || prev != &safe,
            None => true,
        };
        if should_log {
            inner.last_error = Some((now, safe.clone()));
            self.log("ERROR", &safe);
        }
    }

    fn flush_by_urgency(&self, inner: &mut StoreInner, urgency: PersistUrgency) -> Result<bool, String> {
        match urgency {
            PersistUrgency::Now => self.flush_locked(inner, true),
            PersistUrgency::Throttled => {
                let due = inner
                    .last_write
                    .map(|t| t.elapsed() >= Duration::from_millis(self.options.min_progress_interval_ms))
                    .unwrap_or(true);
                if due {
                    self.flush_locked(inner, false)
                } else {
                    inner.skipped_throttled += 1;
                    Ok(false)
                }
            }
        }
    }

    fn acquire_lock(&self) -> Result<FileLockGuard, String> {
        if let Some(parent) = self.lock_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| format!("ERR_QUEUE_STORE:创建队列目录失败：{e}"))?;
            }
        }
        let deadline = Instant::now() + Duration::from_millis(self.options.lock_timeout_ms);
        loop {
            match try_os_lock(&self.lock_path) {
                Ok(file) => {
                    #[cfg(windows)]
                    {
                        return Ok(FileLockGuard { _file: Some(file) });
                    }
                    #[cfg(not(windows))]
                    {
                        drop(file);
                        return Ok(FileLockGuard { path: Some(self.lock_path.clone()) });
                    }
                }
                Err(e) if is_lock_contention(&e) => {
                    #[cfg(not(windows))]
                    {
                        // 非 Windows 兜底锁文件：清理超过 30s 未更新的陈旧锁（持锁进程崩溃遗留）。
                        if let Ok(meta) = fs::metadata(&self.lock_path) {
                            if meta.modified().ok().and_then(|t| t.elapsed().ok()).map(|d| d > Duration::from_secs(30)).unwrap_or(false) {
                                let _ = fs::remove_file(&self.lock_path);
                                continue;
                            }
                        }
                    }
                    if Instant::now() >= deadline {
                        return Err("ERR_QUEUE_LOCK_TIMEOUT:等待队列持久化文件锁超时，另一进程正在写入队列".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(format!("ERR_QUEUE_STORE:无法打开队列锁文件：{e}")),
            }
        }
    }

    /// 持锁写入：以磁盘最新版本为基线，只覆盖本进程脏分区，成功后提交内存状态。
    fn flush_locked(&self, inner: &mut StoreInner, force: bool) -> Result<bool, String> {
        if !force && !inner.dirty.any() {
            return Ok(false);
        }
        let guard = match self.acquire_lock() {
            Ok(g) => g,
            Err(e) => {
                self.log_error_throttled(inner, &e);
                return Err(e);
            }
        };
        let disk = read_disk_for_update(&self.path);
        let mut overlay_uploads = inner.dirty.uploads;
        let mut overlay_downloads = inner.dirty.downloads;
        let disk_rev: u64;
        let mut base: QueueState;

        match disk {
            DiskLoad::Missing => {
                base = inner.state.clone();
                disk_rev = 0;
                overlay_uploads = true;
                overlay_downloads = true;
            }
            DiskLoad::Valid(state) => {
                disk_rev = state.revision;
                if disk_rev == inner.revision {
                    base = inner.state.clone();
                } else if disk_rev > inner.revision {
                    base = state;
                    // 保持本进程未落盘的脏分区；未被本进程修改的分区采用磁盘最新值。
                    if overlay_uploads {
                        base.uploads = inner.state.uploads.clone();
                    } else {
                        inner.state.uploads = base.uploads.clone();
                    }
                    if overlay_downloads {
                        base.downloads = inner.state.downloads.clone();
                    } else {
                        inner.state.downloads = base.downloads.clone();
                    }
                    if !overlay_uploads && !overlay_downloads {
                        inner.state.revision = disk_rev;
                        inner.revision = disk_rev;
                        drop(guard);
                        return Ok(false);
                    }
                } else {
                    // 极端回滚场景：内存版本比磁盘新，以内存为基线全量写回。
                    base = inner.state.clone();
                    overlay_uploads = true;
                    overlay_downloads = true;
                }
            }
            DiskLoad::Unreadable(detail) => {
                let err = format!("ERR_QUEUE_STORE:无法读取现有队列文件，本次暂不写入以保护原文件：{detail}");
                self.log_error_throttled(inner, &err);
                drop(guard);
                return Err(err);
            }
            DiskLoad::Invalid(detail) => {
                let msg = format!(
                    "写入前发现磁盘队列文件损坏（{}），已备份并以内存在内存中的队列重建",
                    redact_sensitive(&detail)
                );
                let _ = backup_queue_file(&self.path, "corrupt");
                self.log_error_throttled(inner, &msg);
                base = inner.state.clone();
                disk_rev = 0;
                overlay_uploads = true;
                overlay_downloads = true;
            }
            DiskLoad::Unsupported(found) => {
                let err = format!(
                    "ERR_QUEUE_STORE:磁盘队列文件版本 v{found} 高于当前支持的 v{QUEUE_SCHEMA_VERSION}，拒绝覆盖以避免破坏新版本数据"
                );
                self.log_error_throttled(inner, &err);
                drop(guard);
                return Err(err);
            }
        }
        let _ = (overlay_uploads, overlay_downloads);

        let new_rev = disk_rev.max(inner.revision) + 1;
        base.schema_version = QUEUE_SCHEMA_VERSION;
        base.revision = new_rev;
        base.updated_at = now_unix_ms();
        match atomic_write_json(&self.path, &base) {
            Ok(()) => {
                inner.state = base;
                inner.revision = new_rev;
                inner.dirty = DirtySections::default();
                inner.last_write = Some(Instant::now());
                inner.writes_total += 1;
                inner.last_error = None;
                drop(guard);
                Ok(true)
            }
            Err(e) => {
                self.log_error_throttled(inner, &e);
                drop(guard);
                Err(e)
            }
        }
    }
}

fn read_disk_for_update(path: &Path) -> DiskLoad {
    match fs::read(path) {
        Ok(bytes) => match parse_bytes(&bytes) {
            Ok(parsed) => DiskLoad::Valid(parsed.state),
            Err(ParseErr::UnsupportedVersion(v)) => DiskLoad::Unsupported(v),
            Err(ParseErr::Corrupt(detail)) => DiskLoad::Invalid(detail),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DiskLoad::Missing,
        // 读取失败（权限、被占用、路径被目录占用等）不等同于内容损坏：绝不能把用户的队列文件当损坏文件改名后覆盖。
        Err(e) => DiskLoad::Unreadable(format!("{e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::TransferStatus;

    #[test]
    fn redact_strips_urls_and_credentials() {
        let raw = "下载失败 普通文本保留 url=https://d.example.com/file?sign=abc123&token=secret Token:Bearer xyz.999 Cookie: sid=hexvalue password=p@ss sign=deadbeef Authorization: Basic dXNlcjpwYXNz 普通文本保留";
        let out = redact_sensitive(raw);
        for leaked in ["https://", "abc123", "secret", "xyz.999", "hexvalue", "p@ss", "deadbeef", "dXNlcjpwYXNz"] {
            assert!(!out.contains(leaked), "leaked {leaked}: {out}");
        }
        assert!(out.contains("普通文本保留"));
        assert!(out.contains("下载失败"));
    }

    #[test]
    fn redact_keeps_plain_error_text() {
        let raw = "ERR_API:分片 1 上传失败 HTTP 403";
        assert_eq!(redact_sensitive(raw), raw);
    }

    #[test]
    fn prune_uploads_keeps_active_and_recent_terminal() {
        let mk = |id: &str, status: TransferStatus, updated: i64| PersistedUpload {
            id: id.to_string(),
            status,
            updated_at: updated,
            ..Default::default()
        };
        let mut v = vec![
            mk("q", TransferStatus::Queued, 1),
            mk("p", TransferStatus::Paused, 2),
            mk("c1", TransferStatus::Completed, 10),
            mk("c2", TransferStatus::Canceled, 30),
            mk("c3", TransferStatus::Failed, 20),
            mk("c4", TransferStatus::Completed, 40),
        ];
        prune_uploads(&mut v, 2);
        let ids: Vec<&str> = v.iter().map(|u| u.id.as_str()).collect();
        assert_eq!(ids, vec!["q", "p", "c2", "c4"]);
    }

    #[test]
    fn prune_downloads_keeps_unfinished_and_recent_terminal() {
        let mk = |gid: &str, status: DownloadStatus, updated: i64| PersistedDownload {
            gid: gid.to_string(),
            status,
            updated_at: updated,
            ..Default::default()
        };
        let mut v = vec![
            mk("a", DownloadStatus::Active, 1),
            mk("w", DownloadStatus::Waiting, 2),
            mk("p", DownloadStatus::Paused, 3),
            mk("c1", DownloadStatus::Complete, 10),
            mk("e1", DownloadStatus::Error, 30),
            mk("c2", DownloadStatus::Complete, 20),
            mk("c3", DownloadStatus::Complete, 40),
        ];
        prune_downloads(&mut v, 2);
        let ids: Vec<&str> = v.iter().map(|d| d.gid.as_str()).collect();
        assert_eq!(ids, vec!["a", "w", "p", "e1", "c3"]);
    }
}
