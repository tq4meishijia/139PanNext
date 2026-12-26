pub mod plan;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use parking_lot::Mutex;
use serde_json::Value;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::sync::CancellationToken;

use crate::protocol::client::CmccClient;
use crate::protocol::json_ext::{data_or_empty, v_bool, v_str, v_u64};
use crate::protocol::to_ipc_err;
use crate::features::queue_recovery::{is_valid_persisted_upload, recover_upload_task};
use crate::features::queue_store::{
    prune_uploads, redact_sensitive, PersistUrgency, PersistedUpload, QueueStore,
};
use crate::types::{
    TransferStatus, TransferSettings, TransferTask, TransferUpdatedPayload,
};
use plan::{part_spec_to_json, plan_parts, PartSpec, ThrottleReader};

const MAX_EXPAND_FILES: usize = 5000;

pub struct TaskControl {
    pub cancel: CancellationToken,
    pause_flag: AtomicBool,
    pub interrupt_tx: tokio::sync::watch::Sender<u64>,
}

impl TaskControl {
    pub fn cancel_all(&self) {
        self.cancel.cancel();
        let _ = self.interrupt_tx.send(0);
    }
}

struct TaskRecord {
    task: TransferTask,
    part_done: HashMap<u32, u64>,
    /// 当前上传会话的 fileId/uploadId；暂停恢复必须复用同一会话，否则 complete 缺分片。
    session: Option<(String, String)>,
    inflight: Arc<AtomicU64>,
    last_emit: Instant,
    /// F07：任务创建/恢复时生效的账号 key，随任务记录持久化，用于识别任务归属。
    account_key: String,
}

pub struct UploadManager {
    tasks: Mutex<IndexMap<String, TaskRecord>>,
    controls: Mutex<HashMap<String, Arc<TaskControl>>>,
    running_count: AtomicUsize,
    settings_tx: tokio::sync::watch::Sender<TransferSettings>,
    settings_rx: tokio::sync::watch::Receiver<TransferSettings>,
    wake: tokio::sync::Notify,
    app: Mutex<Option<AppHandle>>,
    client: parking_lot::RwLock<CmccClient>,
    /// F07：当前生效账号 key；新建任务时写入 TaskRecord 并随队列持久化。
    account_key: parking_lot::RwLock<String>,
    /// F02：队列持久化存储（未接入时为 None，行为与旧版一致）。
    queue_store: Mutex<Option<Arc<QueueStore>>>,
    /// 串行化「生成快照 + 落盘」，避免旧快照后写覆盖新快照。
    persist_gate: Mutex<()>,
}

impl UploadManager {
    pub fn new(client: CmccClient, initial: TransferSettings) -> Arc<Self> {
        let (tx, rx) = tokio::sync::watch::channel(initial);
        Arc::new(Self {
            tasks: Mutex::new(IndexMap::new()),
            controls: Mutex::new(HashMap::new()),
            running_count: AtomicUsize::new(0),
            settings_tx: tx,
            settings_rx: rx,
            wake: tokio::sync::Notify::new(),
            app: Mutex::new(None),
            client: parking_lot::RwLock::new(client),
            account_key: parking_lot::RwLock::new(String::new()),
            queue_store: Mutex::new(None),
            persist_gate: Mutex::new(()),
        })
    }

    pub fn attach_app(&self, app: AppHandle) {
        *self.app.lock() = Some(app);
    }

    pub fn set_client(&self, client: CmccClient) {
        *self.client.write() = client;
    }

    /// F07：记录当前生效账号 key（与 `set_client` 配对调用；切换只在无未完成任务时发生）。
    pub fn set_account_key(&self, key: String) {
        *self.account_key.write() = key;
    }

    /// F07 队列安全边界：任务带有归属账号 key 时，只允许在原账号（当前生效 key 相同）下恢复/重试。
    /// 这防止“A 账号上传失败 → 切换/移除后登录 B → 重试”时把 A 的本地文件用 B 的凭据发出去。
    fn ensure_task_account(&self, account_key: &str) -> Result<(), String> {
        let cur = self.account_key.read().clone();
        if !account_key.is_empty() && account_key != cur {
            return Err("ERR_ACCOUNT_MISMATCH:该上传任务属于另一个已保存账号，不能在当前账号下继续；请先切换到原账号".into());
        }
        Ok(())
    }

    pub fn update_settings(&self, s: &TransferSettings) {
        let _ = self.settings_tx.send(s.clone());
        self.wake.notify_one();
    }

    // -----------------------------------------------------------------------
    // F02：队列持久化 / 恢复
    // -----------------------------------------------------------------------

    /// 接入持久化存储（由 AppState::init 在调度器启动前调用一次）。
    pub fn attach_queue_store(&self, store: Arc<QueueStore>) {
        *self.queue_store.lock() = Some(store);
    }

    fn queue_store(&self) -> Option<Arc<QueueStore>> {
        self.queue_store.lock().clone()
    }

    /// 构造上传分区的持久化快照（脱敏 + 终态历史上限）。
    fn persisted_snapshot(&self) -> Vec<PersistedUpload> {
        let max_history = self.queue_store().map(|s| s.max_history()).unwrap_or(200);
        let current_key = self.account_key.read().clone();
        let tasks: Vec<(TransferTask, String)> = self
            .tasks
            .lock()
            .values()
            .map(|r| (r.task.clone(), r.account_key.clone()))
            .collect();
        let mut out: Vec<PersistedUpload> = tasks
            .into_iter()
            .map(|(t, task_account_key)| {
                let completed = t.status == TransferStatus::Completed;
                PersistedUpload {
                    id: t.id,
                    kind: if t.kind.is_empty() { "upload".to_string() } else { t.kind },
                    name: t.name,
                    local_path: t.local_path,
                    remote_path: t.remote_path,
                    total_bytes: t.total_bytes,
                    transferred_bytes: if completed { t.total_bytes.max(t.transferred_bytes) } else { t.transferred_bytes },
                    status: t.status,
                    error: t.error.as_deref().filter(|s| !s.is_empty()).map(redact_sensitive),
                    created_at: t.created_at,
                    updated_at: t.updated_at,
                    account_key: if task_account_key.is_empty() { current_key.clone() } else { task_account_key },
                }
            })
            .collect();
        prune_uploads(&mut out, max_history);
        out
    }

    /// 把当前上传队列落盘；`Throttled` 用于高频进度事件（按存储层最小间隔合并）。
    fn persist(&self, urgency: PersistUrgency) {
        let Some(store) = self.queue_store() else { return };
        let _gate = self.persist_gate.lock();
        let snapshot = self.persisted_snapshot();
        // 写入失败时存储层内部已记录脱敏日志并保留脏区，由后台刷盘任务/下一次写入重试。
        let _ = store.replace_uploads(snapshot, urgency);
    }

    /// 从持久队列恢复上传任务（应用启动时在调度器启动前调用一次；幂等）。
    ///
    /// 映射规则见 [`crate::features::queue_recovery::recover_upload_task`]：
    /// Running/Queued → Queued（重置分片与进度，由调度器自动续传），Paused 保持暂停，
    /// Completed/Canceled/Failed 原样保留（终态不复活，但取消/失败仍可被用户手动重试）。
    pub fn restore_from_queue_store(&self) -> usize {
        let Some(store) = self.queue_store() else { return 0 };
        let persisted = store.snapshot().uploads;
        let now = crate::protocol::now_ms();
        let mut restored: Vec<TransferTask> = Vec::new();
        {
            let mut map = self.tasks.lock();
            let mut controls = self.controls.lock();
            for p in persisted {
                if !is_valid_persisted_upload(&p) || map.contains_key(&p.id) {
                    continue;
                }
                let task_account_key = p.account_key.trim().to_string();
                let task = recover_upload_task(p, now);
                controls.insert(
                    task.id.clone(),
                    Arc::new(TaskControl {
                        cancel: CancellationToken::new(),
                        pause_flag: AtomicBool::new(false),
                        interrupt_tx: tokio::sync::watch::channel(0u64).0,
                    }),
                );
                map.insert(
                    task.id.clone(),
                    TaskRecord {
                        task: task.clone(),
                        part_done: HashMap::new(),
                        session: None,
                        inflight: Arc::new(AtomicU64::new(0)),
                        last_emit: Instant::now(),
                        account_key: task_account_key,
                    },
                );
                restored.push(task);
            }
        }
        for t in &restored {
            self.emit_task(t);
        }
        if !restored.is_empty() {
            // 把归一化后的状态（Running→Queued、进度清零）立即写回，避免崩溃前重复套用旧状态。
            self.persist(PersistUrgency::Now);
            self.wake.notify_one();
        }
        restored.len()
    }

    pub fn list(&self) -> Vec<TransferTask> {
        self.tasks.lock().values().map(|r| r.task.clone()).collect()
    }

    /// 返回所有任务控制句柄（供登出时强制终止在途上传）。
    pub fn controls_snapshot(&self) -> Vec<(String, Arc<TaskControl>)> {
        self.controls.lock().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    pub fn get_task(&self, id: &str) -> Option<TransferTask> {
        self.tasks.lock().get(id).map(|r| r.task.clone())
    }

    pub fn active_summary(&self) -> (usize, u64, u64, u64) {
        let tasks = self.tasks.lock();
        let mut active = 0usize;
        let mut total = 0u64;
        let mut done = 0u64;
        for r in tasks.values() {
            if r.task.status == TransferStatus::Running || r.task.status == TransferStatus::Queued {
                active += 1;
                total += r.task.total_bytes;
                done += r.task.transferred_bytes;
            }
        }
        let dl_speed = 0u64;
        (active, total, done, dl_speed)
    }

    fn emit_task(&self, task: &TransferTask) {
        if let Some(app) = self.app.lock().as_ref() {
            let _ = app.emit("transfer://updated", TransferUpdatedPayload { task: task.clone() });
        }
    }

    fn emit_progress_throttled(&self, id: &str) {
        let out = {
            let mut m = self.tasks.lock();
            let Some(rec) = m.get_mut(id) else { return };
            if rec.last_emit.elapsed() < Duration::from_millis(500) {
                return;
            }
            rec.last_emit = Instant::now();
            let base: u64 = rec.part_done.values().sum();
            let cur = (base + rec.inflight.load(Ordering::Relaxed)).min(rec.task.total_bytes);
            rec.task.transferred_bytes = cur;
            rec.task.updated_at = crate::protocol::now_ms();
            rec.task.clone()
        };
        self.emit_task(&out);
        self.persist(PersistUrgency::Throttled);
    }

    pub fn enqueue(&self, local_paths: Vec<String>, remote_dir: String) -> Result<Vec<String>, String> {
        if local_paths.is_empty() {
            return Err("ERR_NOT_FOUND:未选择要上传的文件".into());
        }
        let mut expanded: Vec<PathBuf> = Vec::new();
        for p in &local_paths {
            let pb = PathBuf::from(p);
            if !pb.exists() {
                return Err(format!("ERR_NOT_FOUND:本地路径不存在：{p}"));
            }
            collect_files(&pb, &mut expanded)?;
        }
        if expanded.is_empty() {
            return Err("所选目录中没有可上传的普通文件".into());
        }
        let remote = if remote_dir.trim().is_empty() { "/" } else { remote_dir.trim() }.to_string();
        let now = crate::protocol::now_ms();
        static NEXT_SEQ: AtomicU64 = AtomicU64::new(1);
        let mut ids = Vec::with_capacity(expanded.len());
        let mut created_tasks = Vec::new();
        {
            let mut map = self.tasks.lock();
            for (idx, path) in expanded.iter().enumerate() {
                let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "upload".into());
                let seq = NEXT_SEQ.fetch_add(1, Ordering::Relaxed);
                let id = format!("up-{}-{}-{}-{}", now, std::process::id(), idx, seq);
                let local_str = path.to_string_lossy().to_string();
                let task = TransferTask {
                    id: id.clone(),
                    kind: "upload".into(),
                    name: name.clone(),
                    local_path: local_str,
                    remote_path: format!("{}/{}", remote.trim_end_matches('/'), name),
                    total_bytes: size,
                    transferred_bytes: 0,
                    status: TransferStatus::Queued,
                    error: None,
                    speed_bps: 0,
                    created_at: now,
                    updated_at: now,
                };
                let ctrl = Arc::new(TaskControl {
                    cancel: CancellationToken::new(),
                    pause_flag: AtomicBool::new(false),
                    interrupt_tx: tokio::sync::watch::channel(0u64).0,
                });
                map.insert(id.clone(), TaskRecord {
                    task: task.clone(),
                    part_done: HashMap::new(),
                    session: None,
                    inflight: Arc::new(AtomicU64::new(0)),
                    last_emit: Instant::now(),
                    account_key: self.account_key.read().clone(),
                });
                self.controls.lock().insert(id.clone(), ctrl);
                ids.push(id);
                created_tasks.push(task);
            }
        }
        for t in &created_tasks { self.emit_task(t); }
        self.persist(PersistUrgency::Now);
        self.wake.notify_one();
        Ok(ids)
    }
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let md = std::fs::symlink_metadata(dir).map_err(|e| format!("读取路径失败 {}：{e}", dir.display()))?;
    if md.file_type().is_symlink() { return Ok(()); }
    if md.is_file() {
        out.push(dir.to_path_buf());
        if out.len() > MAX_EXPAND_FILES {
            return Err(format!("文件数量超过上限 {MAX_EXPAND_FILES}，请缩小选择范围"));
        }
        return Ok(());
    }
    let rd = std::fs::read_dir(dir).map_err(|e| format!("读取目录失败 {}：{e}", dir.display()))?;
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if ft.is_symlink() { continue; }
        if ft.is_dir() {
            collect_files(&entry.path(), out)?;
        } else if ft.is_file() {
            out.push(entry.path());
            if out.len() > MAX_EXPAND_FILES {
                return Err(format!("文件数量超过上限 {MAX_EXPAND_FILES}，请缩小选择范围"));
            }
        }
    }
    Ok(())
}

impl UploadManager {
    fn set_status_internal(&self, id: &str, status: TransferStatus, error: Option<String>) -> Option<TransferTask> {
        let out = {
            let mut m = self.tasks.lock();
            let rec = m.get_mut(id)?;
            rec.task.status = status;
            rec.task.error = error;
            rec.task.updated_at = crate::protocol::now_ms();
            if status != TransferStatus::Running {
                rec.task.speed_bps = 0;
            }
            rec.task.clone()
        };
        self.emit_task(&out);
        self.persist(PersistUrgency::Now);
        Some(out)
    }

    pub fn pause(&self, id: &str) -> Result<(), String> {
        let cur = self.get_task(id).ok_or_else(|| format!("ERR_NOT_FOUND:未找到传输任务 {id}"))?;
        match cur.status {
            TransferStatus::Queued => {
                let ctrl_opt = self.controls.lock().get(id).cloned();
                if let Some(ctrl) = ctrl_opt {
                    ctrl.pause_flag.store(true, Ordering::SeqCst);
                }
                self.set_status_internal(id, TransferStatus::Paused, None);
                Ok(())
            }
            TransferStatus::Running => {
                let ctrl_opt = self.controls.lock().get(id).cloned();
                if let Some(ctrl) = ctrl_opt {
                    ctrl.pause_flag.store(true, Ordering::SeqCst);
                    let _ = ctrl.interrupt_tx.send(0);
                }
                // 工作线程退出循环后释放槽位；此处立即更新展示状态并释放并发计数由 worker 收尾保证
                self.set_status_internal(id, TransferStatus::Paused, None);
                self.wake.notify_one();
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub fn resume(&self, id: &str) -> Result<(), String> {
        let cur = self.get_task(id).ok_or_else(|| format!("ERR_NOT_FOUND:未找到传输任务 {id}"))?;
        if let Some(rec) = self.tasks.lock().get(id) {
            self.ensure_task_account(&rec.account_key)?;
        }
        if cur.status == TransferStatus::Paused {
            if let Some(ctrl) = self.controls.lock().get(id) {
                ctrl.pause_flag.store(false, Ordering::SeqCst);
            }
            {
                let mut m = self.tasks.lock();
                if let Some(rec) = m.get_mut(id) {
                    rec.inflight.store(0, Ordering::Relaxed);
                }
            }
            self.set_status_internal(id, TransferStatus::Queued, None);
            self.wake.notify_one();
        }
        Ok(())
    }

    pub fn cancel(&self, id: &str) -> Result<(), String> {
        let _ = self.get_task(id).ok_or_else(|| format!("ERR_NOT_FOUND:未找到传输任务 {id}"))?;
        if let Some(ctrl) = self.controls.lock().get(id) {
            ctrl.cancel.cancel();
            let _ = ctrl.interrupt_tx.send(0);
        }
        self.set_status_internal(id, TransferStatus::Canceled, None);
        self.wake.notify_one();
        Ok(())
    }

    pub fn retry(&self, id: &str) -> Result<(), String> {
        let cur = self.get_task(id).ok_or_else(|| format!("ERR_NOT_FOUND:未找到传输任务 {id}"))?;
        if let Some(rec) = self.tasks.lock().get(id) {
            self.ensure_task_account(&rec.account_key)?;
        }
        if !matches!(cur.status, TransferStatus::Failed | TransferStatus::Canceled) {
            return Ok(());
        }
        self.controls.lock().insert(id.to_string(), Arc::new(TaskControl {
            cancel: CancellationToken::new(),
            pause_flag: AtomicBool::new(false),
            interrupt_tx: tokio::sync::watch::channel(0u64).0,
        }));
        {
            let mut m = self.tasks.lock();
            if let Some(rec) = m.get_mut(id) {
                rec.part_done.clear();
                rec.session = None;
                rec.inflight.store(0, Ordering::Relaxed);
            }
        }
        self.set_status_internal(id, TransferStatus::Queued, Some(String::new()).filter(|s| !s.is_empty()));
        {
            let mut m = self.tasks.lock();
            if let Some(rec) = m.get_mut(id) {
                rec.task.transferred_bytes = 0;
            }
        }
        self.persist(PersistUrgency::Now);
        self.wake.notify_one();
        Ok(())
    }

    pub fn clear_completed(&self) {
        {
            let mut controls = self.controls.lock();
            self.tasks.lock().retain(|id, r| {
                let keep = !matches!(r.task.status, TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Canceled);
                if !keep { controls.remove(id); }
                keep
            });
        }
        self.persist(PersistUrgency::Now);
    }

    pub fn spawn_scheduler(self: &Arc<Self>) {
        let mut settings_rx = self.settings_rx.clone();
        tauri::async_runtime::spawn({
            let this = self.clone();
            async move {
                let mut interval = tokio::time::interval(Duration::from_millis(300));
                loop {
                    tokio::select! {
                        _ = interval.tick() => {}
                        _ = this.wake.notified() => {}
                        _ = settings_rx.changed() => {}
                    }
                    loop {
                        let limit = this.settings_rx.borrow().upload_concurrency.clamp(1, 16) as usize;
                        if this.running_count.load(Ordering::SeqCst) >= limit { break; }
                        // 选择第一个仍处于 queued 的任务（已派发但 worker 未启动的也会先标为 running 防重入）
                        let next_id = {
                            let cur_key = this.account_key.read().clone();
                            let m = this.tasks.lock();
                            m.iter()
                                .find(|(_, r)| {
                                    r.task.status == TransferStatus::Queued
                                        && (r.account_key.is_empty() || r.account_key == cur_key)
                                })
                                .map(|(k, _)| k.clone())
                        };
                        let Some(id) = next_id else { break };
                        this.running_count.fetch_add(1, Ordering::SeqCst);
                        if let Some(t) = this.set_status_internal(&id, TransferStatus::Running, None) {
                            let _ = t;
                        } else {
                            this.running_count.fetch_sub(1, Ordering::SeqCst);
                            break;
                        }
                        let this2 = this.clone();
                        tauri::async_runtime::spawn(async move {
                            this2.run_task(&id).await;
                            this2.running_count.fetch_sub(1, Ordering::SeqCst);
                            this2.wake.notify_one();
                        });
                    }
                }
            }
        });
    }

    fn control_for(&self, id: &str) -> Arc<TaskControl> {
        self.controls.lock().entry(id.to_string()).or_insert_with(|| Arc::new(TaskControl {
            cancel: CancellationToken::new(),
            pause_flag: AtomicBool::new(false),
            interrupt_tx: tokio::sync::watch::channel(0u64).0,
        })).clone()
    }

    async fn run_task(&self, id: &str) {
        let res = self.upload_one(id).await;
        match res {
            Ok(()) => {
                let cur = self.get_task(id).map(|t| t.status);
                if cur == Some(TransferStatus::Running) {
                    self.finish_status(id, TransferStatus::Completed, None);
                }
            }
            Err(reason) => {
                let cur = self.get_task(id).map(|t| t.status);
                let ctrl = self.controls.lock().get(id).cloned();
                let is_cancel = ctrl.as_ref().map(|c| c.cancel.is_cancelled()).unwrap_or(false);
                let is_pause = ctrl.as_ref().map(|c| c.pause_flag.load(Ordering::SeqCst)).unwrap_or(false);
                if is_cancel || cur == Some(TransferStatus::Canceled) {
                    self.finish_status(id, TransferStatus::Canceled, None);
                } else if is_pause || cur == Some(TransferStatus::Paused) || reason == "PAUSED" {
                    self.finish_status(id, TransferStatus::Paused, None);
                } else {
                    let clean = sanitize_upload_error(&reason);
                    self.finish_status(id, TransferStatus::Failed, Some(clean));
                }
            }
        }
        self.wake.notify_one();
    }

    fn finish_status(&self, id: &str, status: TransferStatus, error: Option<String>) {
        let out = {
            let mut m = self.tasks.lock();
            let Some(rec) = m.get_mut(id) else { return };
            // 状态并发保护：若 worker 完成时用户已取消或暂停，以用户指令为准
            let final_st = match (status, rec.task.status) {
                (TransferStatus::Completed, TransferStatus::Canceled) => TransferStatus::Canceled,
                (TransferStatus::Completed, TransferStatus::Paused) => TransferStatus::Paused,
                _ => status,
            };
            rec.task.status = final_st;
            rec.task.error = if final_st == TransferStatus::Completed { None } else { error };
            rec.task.updated_at = crate::protocol::now_ms();
            if final_st == TransferStatus::Completed {
                rec.task.transferred_bytes = rec.task.total_bytes;
            }
            rec.task.speed_bps = 0;
            rec.task.clone()
        };
        self.emit_task(&out);
        self.persist(PersistUrgency::Now);
    }

    pub fn upload_concurrency(&self) -> u32 {
        self.settings_rx.borrow().upload_concurrency
    }
}

fn sanitize_upload_error(s: &str) -> String {
    if s == "PAUSED" || s.starts_with("ERR_") { return s.to_string(); }
    let cleaned = regex::Regex::new(r"https?://[^\s]+").unwrap().replace_all(s, "远端地址").to_string();
    format!("ERR_API:{cleaned}")
}

impl UploadManager {
    async fn upload_one(&self, id: &str) -> Result<(), String> {
        let (local_path, remote_dir) = {
            let m = self.tasks.lock();
            let t = &m.get(id).ok_or_else(|| "任务不存在".to_string())?.task;
            let parent = t.remote_path.rsplit_once('/').map(|(p, _)| if p.is_empty() { "/" } else { p }).unwrap_or("/");
            (t.local_path.clone(), parent.to_string())
        };
        let pb = PathBuf::from(&local_path);
        let meta = tokio::fs::metadata(&pb).await.map_err(|e| format!("读取本地文件失败：{e}"))?;
        if !meta.is_file() { return Err("本地路径不是普通文件".into()); }
        let total_size = meta.len();
        {
            let mut m = self.tasks.lock();
            if let Some(r) = m.get_mut(id) { r.task.total_bytes = total_size; }
        }
        let ctrl = self.control_for(id);
        let check_abort = || -> Result<(), String> {
            if ctrl.cancel.is_cancelled() { Err("CANCELED".into()) }
            else if ctrl.pause_flag.load(Ordering::SeqCst) { Err("PAUSED".into()) }
            else { Ok(()) }
        };
        check_abort()?;

        let client = self.client.read().clone();
        client.need_personal_new("upload").map_err(|e| to_ipc_err(e))?;
        client.init_hosts().await.map_err(|e| to_ipc_err(e))?;
        let parent_item = client.resolve(&remote_dir).await.map_err(|e| to_ipc_err(e))?;
        if !parent_item.is_dir { return Err("目标远端目录不是文件夹".into()); }

        let digest = sha256_file(&pb, &ctrl).await?;
        check_abort()?;
        let parts = plan_parts(total_size);
        let host = client.personal_host();
        let file_name = pb.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "upload".into());
        let existing_session = self.tasks.lock().get(id).and_then(|r| r.session.clone());
        let (file_id, upload_id, mut urls) = if let Some((fid, uid)) = existing_session {
            // 暂停/恢复复用原 fileId/uploadId，防止已传分片属于旧会话导致 complete 失败或文件残缺。
            let first_batch: Vec<PartSpec> = parts.iter().take(100).cloned().collect();
            let urls = fetch_part_urls(&client, &host, &fid, &uid, &first_batch).await?;
            (fid, uid, urls)
        } else {
            let first_batch: Vec<Value> = parts.iter().take(100).map(part_spec_to_json).collect();
            let create_body = serde_json::json!({
                "contentHash": digest, "contentHashAlgorithm": "SHA256",
                "contentType": "application/octet-stream", "parallelUpload": false,
                "partInfos": first_batch, "size": total_size,
                "parentFileId": parent_item.id, "name": file_name,
                "type": "file", "fileRenameMode": "auto_rename",
            });
            let create_resp = client.signed_post(&format!("{host}/file/create"), Some(create_body), "创建上传任务", 60)
                .await.map_err(|e| to_ipc_err(e))?;
            let data = data_or_empty(&create_resp).clone();
            match parse_create_upload(&data) {
                Ok(ParsedCreate::AlreadyDone) => {
                    // `exist: true` or `partInfos: null` (秒传命中): server already
                    // created the file instantly without uploadId; clear cache so UI
                    // reflects the new file on next listing.
                    client.clear_dir_cache();
                    return Ok(());
                }
                Ok(ParsedCreate::Multipart { file_id, upload_id, urls }) => {
                    let mut m = self.tasks.lock();
                    if let Some(rec) = m.get_mut(id) {
                        rec.session = Some((file_id.clone(), upload_id.clone()));
                    }
                    (file_id, upload_id, urls)
                }
                Err(msg) => return Err(msg),
            }
        };

        let mut last_sample = (Instant::now(), 0u64);
        for (batch_idx, batch) in parts.chunks(100).enumerate() {
            check_abort()?;
            if batch_idx > 0 || batch_urls_missing(batch, &urls) {
                urls = fetch_part_urls(&client, &host, &file_id, &upload_id, batch).await?;
            }
            for part in batch {
                check_abort()?;
                let already = self.tasks.lock().get(id).map(|r| r.part_done.contains_key(&part.part_number)).unwrap_or(false);
                if already { continue; }
                let mut url_opt = find_part_url(&urls, part.part_number);
                if url_opt.is_none() {
                    urls = fetch_part_urls(&client, &host, &file_id, &upload_id, batch).await?;
                    url_opt = find_part_url(&urls, part.part_number);
                }
                let url = url_opt.ok_or_else(|| format!("ERR_API:分片 {} 缺少上传地址", part.part_number))?;
                let inflight = self.tasks.lock().get(id).map(|r| r.inflight.clone()).unwrap_or_default();
                inflight.store(0, Ordering::Relaxed);

                match self.put_one_part(&url, part.offset, part.part_size, part.part_number, &ctrl, &inflight, id, &mut last_sample).await {
                    Ok(()) => {}
                    Err(PutError::Expired) => {
                        let refreshed = fetch_part_urls(&client, &host, &file_id, &upload_id, batch).await?;
                        urls = refreshed.clone();
                        let new_url = find_part_url(&refreshed, part.part_number)
                            .ok_or_else(|| format!("ERR_API:换链响应缺少分片 {} 地址", part.part_number))?;
                        inflight.store(0, Ordering::Relaxed);
                        if let Err(e2) = self.put_one_part(&new_url, part.offset, part.part_size, part.part_number, &ctrl, &inflight, id, &mut last_sample).await {
                            return match e2 {
                                PutError::Expired => Err(format!("ERR_API:分片 {} 换链后仍过期（RequestExpired）", part.part_number)),
                                PutError::Other(m) => Err(m),
                            };
                        }
                    }
                    Err(PutError::Other(m)) => return Err(m),
                }

                {
                    let mut m = self.tasks.lock();
                    if let Some(rec) = m.get_mut(id) {
                        rec.part_done.insert(part.part_number, part.part_size);
                        rec.inflight.store(0, Ordering::Relaxed);
                        rec.task.transferred_bytes = rec.part_done.values().sum::<u64>().min(total_size);
                    }
                }
                self.persist(PersistUrgency::Throttled);
                self.update_speed(id, &mut last_sample, true);
            }
        }

        check_abort()?;
        client.signed_post(&format!("{host}/file/complete"), Some(serde_json::json!({
            "contentHash": digest, "contentHashAlgorithm": "SHA256",
            "fileId": file_id, "uploadId": upload_id,
        })), "完成上传", 60).await.map_err(|e| to_ipc_err(e))?;
        client.clear_dir_cache();
        Ok(())
    }

    fn update_speed(&self, id: &str, last: &mut (Instant, u64), force: bool) {
        let done: u64 = {
            let m = self.tasks.lock();
            m.get(id).map(|r| r.part_done.values().sum()).unwrap_or(0)
        };
        let elapsed = last.0.elapsed().as_secs_f64();
        let speed = if elapsed >= 0.3 {
            ((done.saturating_sub(last.1)) as f64 / elapsed) as u64
        } else { 0 };
        if elapsed >= 0.3 {
            *last = (Instant::now(), done);
        }
        let rec_snapshot = {
            let mut m = self.tasks.lock();
            m.get_mut(id).map(|r| {
                r.task.speed_bps = speed;
                r.task.clone()
            })
        };
        if let Some(snap) = rec_snapshot {
            if force {
                self.emit_progress_throttled(id);
            } else {
                self.emit_task(&snap);
            }
        }
    }

    async fn put_one_part(
        &self,
        url: &str,
        offset: u64,
        part_size: u64,
        part_number: u32,
        ctrl: &Arc<TaskControl>,
        inflight: &Arc<AtomicU64>,
        task_id: &str,
        _last: &mut (Instant, u64),
    ) -> Result<(), PutError> {
        if ctrl.cancel.is_cancelled() { return Err(PutError::Other("CANCELED".into())); }
        let file = tokio::fs::File::open(self.local_path_of(task_id)).await.map_err(|e| PutError::Other(format!("打开本地文件失败：{e}")))?;
        let mut seek_file = file;
        seek_file.seek(std::io::SeekFrom::Start(offset)).await.map_err(|e| PutError::Other(format!("定位文件分片失败：{e}")))?;
        let take_reader = tokio::io::AsyncReadExt::take(seek_file, part_size);
        let body = if part_size == 0 {
            reqwest::Body::from(Vec::new())
        } else {
            let tr = ThrottleReader::new(take_reader, self.settings_rx.clone(), inflight.clone());
            let stream = tokio_util::io::ReaderStream::with_capacity(tr, 256 * 1024);
            reqwest::Body::wrap_stream(stream)
        };
        let obs_client = self.client.read().http.obs.clone();
        let req = obs_client.put(url)
            .header("Content-Type", "application/octet-stream")
            .header("Origin", "https://yun.139.com")
            .header("Referer", "https://yun.139.com/")
            .header("Content-Length", part_size.to_string())
            .timeout(Duration::from_secs(600))
            .body(body);
        let send_fut = req.send();
        let mut interrupt_rx = ctrl.interrupt_tx.subscribe();
        let resp = tokio::select! {
            _ = ctrl.cancel.cancelled() => return Err(PutError::Other("CANCELED".into())),
            _ = interrupt_rx.changed() => return Err(PutError::Other("PAUSED".into())),
            r = send_fut => r.map_err(|e| PutError::Other(if e.is_timeout() { "ERR_NETWORK:分片上传超时".into() } else { "ERR_NETWORK:分片上传连接中断".into() }))?,
        };
        let status = resp.status().as_u16();
        let body_text = String::from_utf8_lossy(&resp.bytes().await.unwrap_or_default()).into_owned();
        if (200..300).contains(&status) {
            return Ok(());
        }
        if status == 403 && (body_text.contains("RequestExpired") || body_text.contains("Request has expired")) {
            return Err(PutError::Expired);
        }
        self.emit_progress_throttled(task_id);
        Err(PutError::Other(format!("ERR_API:分片 {part_number} 上传失败 HTTP {status}")))
    }

    fn local_path_of(&self, id: &str) -> PathBuf {
        self.tasks.lock().get(id).map(|r| PathBuf::from(&r.task.local_path)).unwrap_or_default()
    }
}

enum PutError {
    Expired,
    Other(String),
}

fn batch_urls_missing(batch: &[PartSpec], urls: &[Value]) -> bool {
    batch.iter().any(|p| find_part_url(urls, p.part_number).is_none())
}

fn find_part_url(urls: &[Value], part_num: u32) -> Option<String> {
    urls.iter().find(|u| v_u64(u.get("partNumber")) == part_num as u64)
        .map(|u| v_str(u.get("uploadUrl"))).filter(|s| !s.is_empty())
}

async fn fetch_part_urls(client: &CmccClient, host: &str, file_id: &str, upload_id: &str, batch: &[PartSpec]) -> Result<Vec<Value>, String> {
    let resp = client.signed_post(&format!("{host}/file/getUploadUrl"), Some(serde_json::json!({
        "fileId": file_id, "uploadId": upload_id,
        "partInfos": batch.iter().map(part_spec_to_json).collect::<Vec<_>>(),
        "commonAccountInfo": client.common_account(),
    })), "获取分片上传地址", 60).await.map_err(|e| to_ipc_err(e))?;
    let mut arr = data_or_empty(&resp).get("partInfos").and_then(Value::as_array).cloned().unwrap_or_default();
    arr.sort_by_key(|u| v_u64(u.get("partNumber")));
    Ok(arr)
}

async fn sha256_file(path: &Path, ctrl: &TaskControl) -> Result<String, String> {
    use sha2::Digest;
    let mut f = tokio::fs::File::open(path).await.map_err(|e| format!("读取文件计算哈希失败：{e}"))?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        if ctrl.cancel.is_cancelled() { return Err("CANCELED".into()); }
        if ctrl.pause_flag.load(Ordering::SeqCst) { return Err("PAUSED".into()); }
        let n = f.read(&mut buf).await.map_err(|e| format!("读取文件失败：{e}"))?;
        if n == 0 { break; }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[derive(Debug)]
enum ParsedCreate {
    AlreadyDone,
    Multipart {
        file_id: String,
        upload_id: String,
        urls: Vec<Value>,
    },
}

/// Parse `/file/create` response following the verified Python reference client:
///   - `exist: true` -> file already exists in cloud
///   - `partInfos` absent or `null` -> rapid upload (秒传) completed server-side;
///     `uploadId` is intentionally absent in this branch, so it MUST NOT be
///     required before checking `partInfos`.
///   - `partInfos` array -> normal multipart upload requiring fileId + uploadId.
fn parse_create_upload(data: &Value) -> Result<ParsedCreate, String> {
    if v_bool(data.get("exist")) {
        return Ok(ParsedCreate::AlreadyDone);
    }
    let part_infos = data.get("partInfos");
    if part_infos.is_none() || part_infos.is_some_and(Value::is_null) {
        return Ok(ParsedCreate::AlreadyDone);
    }
    let Some(urls) = part_infos.and_then(Value::as_array).cloned() else {
        return Err("ERR_API:创建上传响应 partInfos 格式非法".into());
    };
    let file_id = v_str(data.get("fileId"));
    let upload_id = v_str(data.get("uploadId"));
    if file_id.is_empty() || upload_id.is_empty() {
        return Err("ERR_API:创建上传响应缺少 fileId 或 uploadId".into());
    }
    Ok(ParsedCreate::Multipart { file_id, upload_id, urls })
}

#[cfg(test)]
mod create_response_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exist_true_is_done() {
        assert!(matches!(parse_create_upload(&json!({"exist": true})), Ok(ParsedCreate::AlreadyDone)));
    }

    #[test]
    fn rapid_upload_without_upload_id_is_done() {
        // Exact round-3 response shape: partInfos=null, uploadId absent.
        let resp = json!({"fileId": "f-123", "uploadId": null, "partInfos": null});
        assert!(matches!(parse_create_upload(&resp), Ok(ParsedCreate::AlreadyDone)));
    }

    #[test]
    fn rapid_upload_missing_part_infos_is_done() {
        let resp = json!({"fileId": "f-123"});
        assert!(matches!(parse_create_upload(&resp), Ok(ParsedCreate::AlreadyDone)));
    }

    #[test]
    fn normal_multipart_requires_file_id_and_upload_id() {
        let resp = json!({"fileId": "f-123", "uploadId": "u-456", "partInfos": [{"partNumber": 1, "uploadUrl": "https://example.invalid/p1"}]});
        match parse_create_upload(&resp) {
            Ok(ParsedCreate::Multipart { file_id, upload_id, urls }) => {
                assert_eq!(file_id, "f-123");
                assert_eq!(upload_id, "u-456");
                assert_eq!(urls.len(), 1);
            }
            other => panic!("expected multipart, got {:?}", other),
        }
        let bad = json!({"fileId": "f-123", "partInfos": [{"partNumber": 1}]});
        assert!(parse_create_upload(&bad).unwrap_err().contains("缺少 fileId 或 uploadId"));
    }

    #[test]
    fn malformed_part_infos_is_rejected() {
        let bad = json!({"fileId": "f-123", "uploadId": "u-456", "partInfos": "oops"});
        assert!(parse_create_upload(&bad).unwrap_err().contains("partInfos 格式非法"));
    }
}
