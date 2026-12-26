pub mod errors;
pub mod poll;
pub mod rpc;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tokio::process::Child;
use tokio_util::sync::CancellationToken;

use crate::protocol::client::CmccClient;
use crate::features::queue_recovery::{needs_signed_url_refresh, plan_download_recovery, DownloadRecoveryPlan};
use crate::features::queue_store::{
    prune_downloads, redact_sensitive, PersistUrgency, PersistedDownload, QueueStore, DEFAULT_MAX_HISTORY,
};
use crate::types::{
    DownloadEngineState, DownloadEngineStatus, DownloadSourceKind, DownloadStatus, DownloadTask, DownloadUpdatedPayload,
    FileItem, TransferSettings,
};
use rpc::Aria2RpcClient;

#[derive(Debug, Clone)]
pub struct DownloadMeta {
    pub source_kind: DownloadSourceKind,
    pub remote_path: Option<String>,
    pub cloud_item: Option<FileItem>,
    pub cloud_domain: Option<String>,
    pub url: String,
    pub dir: String,
    pub out: String,
    pub created_at_ms: i64,
    /// 文件夹打包下载（F03）的来源信息：失败重试/链接过期时据此重新向服务端申请 ZIP 直链。
    pub archive: Option<ArchiveRef>,
    /// F07：创建该下载任务时生效的账号 key（随持久化记录保存，用于识别任务归属）。
    pub account_key: String,
}

/// 一次打包下载的完整选择：多个 fileId + 目标 ZIP 文件名。
#[derive(Debug, Clone)]
pub struct ArchiveRef {
    pub file_ids: Vec<String>,
    pub zip_name: String,
}

struct EngineInner {
    child: Option<Child>,
    rpc: Option<Arc<Aria2RpcClient>>,
    cancel: Option<CancellationToken>,
    job: Option<JobHandleGuard>,
}

/// Windows Job Object handle wrapper. Closing the handle while `KILL_ON_JOB_CLOSE`
/// is active terminates every process in the job — including when the host app is
/// hard-killed (TerminateProcess / Task Manager / panic), so aria2 never orphans.
#[cfg(windows)]
pub struct JobHandleGuard(*mut core::ffi::c_void);

#[cfg(windows)]
unsafe impl Send for JobHandleGuard {}

#[cfg(windows)]
unsafe impl Sync for JobHandleGuard {}

#[cfg(windows)]
impl Drop for JobHandleGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
                self.0 = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(windows)]
fn assign_kill_on_close_job(child: &Child) -> Option<JobHandleGuard> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
    };

    let pid = child.id()?;
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return None;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &mut info as *mut _ as *mut core::ffi::c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if ok == 0 {
            CloseHandle(job);
            return None;
        }
        let proc_h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, pid);
        if proc_h.is_null() {
            CloseHandle(job);
            return None;
        }
        let assigned = AssignProcessToJobObject(job, proc_h);
        CloseHandle(proc_h);
        if assigned == 0 {
            CloseHandle(job);
            return None;
        }
        Some(JobHandleGuard(job))
    }
}

#[cfg(not(windows))]
pub struct JobHandleGuard;

#[cfg(not(windows))]
fn assign_kill_on_close_job(_child: &Child) -> Option<JobHandleGuard> {
    None
}

pub struct Aria2Manager {
    inner: tokio::sync::Mutex<EngineInner>,
    status: Mutex<DownloadEngineStatus>,
    pub tasks: Mutex<Vec<DownloadTask>>,
    pub metas: Mutex<HashMap<String, DownloadMeta>>,
    app: Mutex<Option<AppHandle>>,
    cloud_client: parking_lot::RwLock<Option<CmccClient>>,
    /// F07：当前生效账号 key；新下载任务写入 DownloadMeta 并随队列持久化。
    account_key: parking_lot::RwLock<String>,
    pub global_speed_bps: AtomicU64,
    intentional_stop: AtomicBool,
    operation_lock: tokio::sync::Mutex<()>,
    pub last_settings: Mutex<TransferSettings>,
    pub auto_restart_failures: std::sync::atomic::AtomicU32,
    /// F02：已结束（Complete/Error）且已不在 aria2 列表中的历史任务，仅用于展示与持久化。
    archived: Mutex<Vec<DownloadTask>>,
    /// F02：队列持久化存储（未接入时为 None，行为与旧版一致）。
    queue_store: Mutex<Option<Arc<QueueStore>>>,
    /// F02：恢复期间抑制中间态事件与落盘，恢复完成后统一派发一次。
    recovering: AtomicBool,
    /// F02：首次基于持久队列完成恢复后置 true；此前内存视图不代表磁盘队列，禁止拿空快照覆盖磁盘。
    queue_hydrated: AtomicBool,
    /// restart 在未接入 store 时传给 start_locked 的内存兜底恢复数据。
    restart_fallback: Mutex<Option<Vec<(String, DownloadMeta, bool)>>>,
    /// F02：串行化「生成快照 + 落盘」，避免并发刷新时旧快照覆盖新快照。
    persist_gate: Mutex<()>,
}

impl Aria2Manager {
    pub fn new() -> Self {
        Self {
            inner: tokio::sync::Mutex::new(EngineInner { child: None, rpc: None, cancel: None, job: None }),
            status: Mutex::new(DownloadEngineStatus {
                state: DownloadEngineState::Stopped,
                message: "下载引擎尚未启动".into(),
                updated_at_ms: crate::protocol::now_ms(),
            }),
            tasks: Mutex::new(Vec::new()),
            metas: Mutex::new(HashMap::new()),
            app: Mutex::new(None),
            cloud_client: parking_lot::RwLock::new(None),
            account_key: parking_lot::RwLock::new(String::new()),
            global_speed_bps: AtomicU64::new(0),
            intentional_stop: AtomicBool::new(true),
            operation_lock: tokio::sync::Mutex::new(()),
            last_settings: Mutex::new(TransferSettings::default()),
            auto_restart_failures: std::sync::atomic::AtomicU32::new(0),
            archived: Mutex::new(Vec::new()),
            queue_store: Mutex::new(None),
            recovering: AtomicBool::new(false),
            queue_hydrated: AtomicBool::new(false),
            restart_fallback: Mutex::new(None),
            persist_gate: Mutex::new(()),
        }
    }

    pub fn attach_app(&self, app: AppHandle, cloud_client: CmccClient) {
        *self.app.lock() = Some(app);
        *self.cloud_client.write() = Some(cloud_client);
    }

    pub fn set_cloud_client(&self, client: CmccClient) {
        *self.cloud_client.write() = Some(client);
    }

    /// F07：记录当前生效账号 key（与 `set_cloud_client` 配对；切换只在无未完成下载时发生）。
    pub fn set_account_key(&self, key: String) {
        *self.account_key.write() = key;
    }

    pub(crate) fn app_ref(&self) -> Option<AppHandle> {
        self.app.lock().clone()
    }

    // -----------------------------------------------------------------------
    // F02：队列持久化 / 恢复
    // -----------------------------------------------------------------------

    /// 接入持久化存储（由 AppState::init 在启动 aria2 之前调用一次）。
    pub fn attach_queue_store(&self, store: Arc<QueueStore>) {
        *self.queue_store.lock() = Some(store);
    }

    fn queue_store(&self) -> Option<Arc<QueueStore>> {
        self.queue_store.lock().clone()
    }

    /// 构造下载分区的持久化快照（错误信息脱敏 + 终态历史上限）。
    pub fn persisted_downloads_snapshot(&self) -> Vec<PersistedDownload> {
        let max_history = self.queue_store().map(|s| s.max_history()).unwrap_or(DEFAULT_MAX_HISTORY);
        let now = crate::protocol::now_ms();
        let tasks = self.tasks.lock().clone();
        let metas = self.metas.lock().clone();
        let mut out: Vec<PersistedDownload> = tasks
            .iter()
            .filter(|t| t.status != DownloadStatus::Removed)
            .filter_map(|t| {
                let meta = metas.get(&t.gid)?;
                Some(PersistedDownload {
                    gid: t.gid.clone(),
                    source_kind: meta.source_kind,
                    remote_path: meta.remote_path.clone(),
                    cloud_item: meta.cloud_item.clone(),
                    cloud_domain: meta.cloud_domain.clone(),
                    url: meta.url.clone(),
                    dir: meta.dir.clone(),
                    out: meta.out.clone(),
                    created_at: if meta.created_at_ms != 0 { meta.created_at_ms } else { t.created_at },
                    status: t.status,
                    paused: t.status == DownloadStatus::Paused,
                    completed_bytes: t.completed_bytes,
                    total_bytes: t.total_bytes,
                    error_code: t.error_code.clone(),
                    error_message: t.error_message.as_deref().map(redact_sensitive),
                    updated_at: now,
                    account_key: if meta.account_key.is_empty() { self.account_key.read().clone() } else { meta.account_key.clone() },
                })
            })
            .collect();
        prune_downloads(&mut out, max_history);
        out
    }

    /// 把当前下载队列落盘（`Throttled` 用于进度类高频刷新）。
    pub fn persist_downloads(&self, urgency: PersistUrgency) -> bool {
        let Some(store) = self.queue_store() else { return false };
        let _gate = self.persist_gate.lock();
        let snapshot = self.persisted_downloads_snapshot();
        // 尚未完成 aria2 就绪后的恢复（或引擎从未成功启动）：内存视图为空，
        // 不能把空快照写回磁盘覆盖待恢复队列（例如启动瞬间退出、aria2 启动失败后退出）。
        if !self.queue_hydrated.load(Ordering::SeqCst) && snapshot.is_empty() && self.metas.lock().is_empty() {
            return false;
        }
        matches!(store.replace_downloads(snapshot, urgency), Ok(true))
    }

    pub fn get_status(&self) -> DownloadEngineStatus {
        self.status.lock().clone()
    }

    fn set_status(&self, state: DownloadEngineState, message: impl Into<String>) {
        let st = DownloadEngineStatus {
            state,
            message: message.into(),
            updated_at_ms: crate::protocol::now_ms(),
        };
        *self.status.lock() = st.clone();
        if let Some(app) = self.app.lock().as_ref() {
            let _ = app.emit("download://status", &st);
        }
    }

    pub fn emit_status(&self) {
        let st = self.get_status();
        if let Some(app) = self.app.lock().as_ref() {
            let _ = app.emit("download://status", &st);
        }
    }

    pub fn emit_tasks(&self) {
        let tasks = self.tasks.lock().clone();
        if let Some(app) = self.app.lock().as_ref() {
            let _ = app.emit("download://updated", DownloadUpdatedPayload { tasks });
        }
    }

    pub async fn child_pid(&self) -> Option<u32> {
        self.inner.lock().await.child.as_ref().and_then(|c| c.id())
    }

    pub async fn rpc(&self) -> Result<Arc<Aria2RpcClient>, String> {
        self.inner.lock().await.rpc.clone()
            .ok_or_else(|| "ERR_ARIA2_CONNECT:aria2 下载引擎未连接，请尝试重启下载引擎".to_string())
    }

    /// 判断给定 RPC 句柄是否仍是当前引擎世代的句柄（旧轮询任务/旧引擎世代返回 false）。
    pub(crate) async fn is_current_rpc(&self, rpc: &Arc<Aria2RpcClient>) -> bool {
        self.inner.lock().await.rpc.as_ref().map(|c| Arc::ptr_eq(c, rpc)).unwrap_or(false)
    }

    /// 仅当 rpc 仍属于当前引擎世代时才更新状态：旧世代的轮询任务不得把新引擎的
    /// Running 状态覆盖成 Disconnected/Error。检查与写入在同一把引擎锁内完成。
    pub(crate) async fn set_status_if_current(
        &self,
        rpc: &Arc<Aria2RpcClient>,
        state: DownloadEngineState,
        message: impl Into<String>,
    ) -> bool {
        let inner = self.inner.lock().await;
        if !inner.rpc.as_ref().map(|c| Arc::ptr_eq(c, rpc)).unwrap_or(false) {
            return false;
        }
        self.set_status(state, message);
        true
    }

    pub async fn resolve_binary(&self, app: Option<&AppHandle>) -> Result<PathBuf, String> {
        resolve_aria2_binary(app)
    }

    pub async fn start(self: &Arc<Self>, settings: &TransferSettings) -> Result<DownloadEngineStatus, String> {
        *self.last_settings.lock() = settings.clone();
        self.auto_restart_failures.store(0, Ordering::SeqCst);
        let _guard = self.operation_lock.lock().await;
        self.start_locked(settings).await
    }

    async fn start_locked(self: &Arc<Self>, settings: &TransferSettings) -> Result<DownloadEngineStatus, String> {
        self.intentional_stop.store(true, Ordering::SeqCst);
        self.stop_process_locked().await;
        self.intentional_stop.store(false, Ordering::SeqCst);
        self.set_status(DownloadEngineState::Starting, "正在启动 aria2 下载引擎...");

        let bin = resolve_aria2_binary(self.app.lock().as_ref()).map_err(|e| {
            let err = format!("ERR_ARIA2_CONNECT:{e}");
            self.set_status(DownloadEngineState::Error, &e);
            err
        })?;
        let dir = PathBuf::from(&settings.default_download_dir);
        if !dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(&dir);
        }
        let port = free_local_port().map_err(|e| format!("ERR_ARIA2_CONNECT:分配本地端口失败：{e}"))?;
        let secret = random_hex_secret(32);

        let mut cmd = tokio::process::Command::new(&bin);
        cmd.arg("--enable-rpc=true")
            .arg("--rpc-listen-all=false")
            .arg(format!("--rpc-listen-port={port}"))
            .arg(format!("--rpc-secret={secret}"))
            .arg(format!("--max-concurrent-downloads={}", settings.download_concurrency.clamp(1, 32)))
            .arg(format!("--dir={}", settings.default_download_dir))
            .arg("--continue=true")
            .arg("--auto-file-renaming=false")
            .arg("--file-allocation=none")
            .arg("--summary-interval=0")
            .arg("--no-conf=true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if settings.max_download_bps > 0 {
            cmd.arg(format!("--max-download-limit={}", settings.max_download_bps));
        }
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd.spawn().map_err(|e| {
            let msg = format!("启动 aria2 子进程失败：{e}");
            self.set_status(DownloadEngineState::Error, &msg);
            format!("ERR_ARIA2_CONNECT:{msg}")
        })?;
        let mut child = child;
        let job_guard = assign_kill_on_close_job(&child);
        let rpc = Arc::new(Aria2RpcClient::new(port, &secret));
        let mut ready = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some(st)) = child.try_wait() {
                self.set_status(DownloadEngineState::Error, format!("aria2 进程提前退出（{st}）"));
                return Err("ERR_ARIA2_CONNECT:aria2 下载引擎进程提前退出，请检查防火墙或端口占用".into());
            }
            if rpc.get_version().await.is_ok() {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if !ready {
            let _ = child.kill().await;
            let _ = child.wait().await;
            self.set_status(DownloadEngineState::Error, "aria2 RPC 启动超时");
            return Err("ERR_ARIA2_CONNECT:aria2 RPC 服务 10 秒内未就绪".into());
        }

        let conc = json!(settings.download_concurrency.clamp(1, 32).to_string());
        let mut opts = json!({"max-concurrent-downloads": conc});
        if !settings.default_download_dir.is_empty() {
            opts["dir"] = json!(settings.default_download_dir);
        }
        if settings.max_download_bps > 0 {
            opts["max-download-limit"] = json!(settings.max_download_bps.to_string());
        }
        let _ = rpc.call("changeGlobalOption", vec![opts]).await;

        let cancel = CancellationToken::new();
        {
            let mut inner = self.inner.lock().await;
            inner.child = Some(child);
            inner.rpc = Some(rpc.clone());
            inner.cancel = Some(cancel.clone());
            inner.job = job_guard;
        }
        self.set_status(DownloadEngineState::Running, "aria2 引擎运行正常");
        self.spawn_poll_loop(rpc, cancel);
        // F02：aria2 ready 之后再恢复队列（旧 GID 已失效，按持久化元数据重新 addUri）。
        // 恢复期间 recovering=true，中间态不派发事件也不落盘，结束后统一 refresh_and_emit 一次。
        let fallback = self.restart_fallback.lock().take();
        self.recover_after_ready(fallback).await;
        Ok(self.get_status())
    }
}

pub fn resolve_aria2_binary(app: Option<&AppHandle>) -> Result<PathBuf, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("aria2c.exe"));
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest.join("binaries/aria2c-x86_64-pc-windows-msvc.exe"));
    candidates.push(manifest.join("binaries/aria2c.exe"));
    if let Some(app) = app {
        if let Ok(res_dir) = app.path().resource_dir() {
            candidates.push(res_dir.join("aria2c.exe"));
            candidates.push(res_dir.join("binaries/aria2c.exe"));
        }
    }
    for c in candidates {
        if c.is_file() {
            return Ok(c);
        }
    }
    Err("未找到内建 aria2 下载程序（aria2c.exe），请检查程序安装目录".into())
}

pub fn free_local_port() -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

pub fn random_hex_secret(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    hex::encode(buf)
}

impl Aria2Manager {
    async fn stop_process_locked(&self) {
        let (child_opt, rpc_opt, cancel_opt, job_opt) = {
            let mut inner = self.inner.lock().await;
            (
                inner.child.take(),
                inner.rpc.take(),
                inner.cancel.take(),
                inner.job.take(),
            )
        };
        if let Some(cancel) = cancel_opt {
            cancel.cancel();
        }
        if let Some(rpc) = rpc_opt {
            let _ = rpc.call_with_timeout("shutdown", vec![], Duration::from_millis(1000)).await;
        }
        if let Some(mut child) = child_opt {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        // Close job handle only after child termination is confirmed.
        drop(job_opt);
    }

    pub async fn shutdown_clean(&self) {
        let _guard = self.operation_lock.lock().await;
        // F02：退出/清停前把最后的内存视图落盘（含暂停/完成等终态）。
        self.persist_downloads(PersistUrgency::Now);
        self.intentional_stop.store(true, Ordering::SeqCst);
        self.stop_process_locked().await;
        self.set_status(DownloadEngineState::Stopped, "下载引擎已停止");
    }

    pub async fn restart(self: &Arc<Self>, settings: &TransferSettings) -> Result<DownloadEngineStatus, String> {
        let _guard = self.operation_lock.lock().await;
        if self.intentional_stop.load(Ordering::SeqCst) {
            return Err("ERR_ARIA2_CONNECT:下载引擎已停止，请通过启动接口重新拉起".into());
        }
        *self.last_settings.lock() = settings.clone();
        // F02：重启前先固化当前视图（暂停意图、进度、归档历史），随后由 start_locked 基于持久队列恢复。
        self.persist_downloads(PersistUrgency::Now);
        let resumables = self.collect_resumables_with_paused();
        self.intentional_stop.store(true, Ordering::SeqCst);
        // 先进入 Starting 再拆旧引擎：避免清空 rpc 后 status 仍为 Running，
        // 让并发调用方（如 ensure_engine）把正在重启的引擎误判为可用。
        self.set_status(DownloadEngineState::Starting, "正在重启 aria2 下载引擎...");
        self.stop_process_locked().await;
        self.tasks.lock().clear();
        if self.queue_store().is_some() {
            self.archived.lock().clear();
        }
        // 未接入 store 时退回旧的内存恢复路径（保留原单测/独立使用行为）。
        let fallback = if self.queue_store().is_some() { None } else { Some(resumables) };
        self.start_with_fallback(settings, fallback).await?;
        Ok(self.get_status())
    }

    async fn start_with_fallback(
        self: &Arc<Self>,
        settings: &TransferSettings,
        fallback: Option<Vec<(String, DownloadMeta, bool)>>,
    ) -> Result<DownloadEngineStatus, String> {
        // 与 start_locked 相同的启动流程，但恢复阶段使用调用方提供的兜底数据。
        // 通过临时字段传递，避免复制整段启动逻辑。
        *self.restart_fallback.lock() = fallback;
        let res = self.start_locked(settings).await;
        *self.restart_fallback.lock() = None;
        res
    }

    pub async fn recover_incomplete(self: &Arc<Self>) {
        // F02：基于持久队列（而非内存 tasks）恢复；需在 aria2 就绪后调用。
        if self.rpc().await.is_err() {
            return;
        }
        self.recover_after_ready(None).await;
    }

    /// 同时捕获暂停意图，避免清空 tasks 后 was_paused 恒为 false。
    fn collect_resumables_with_paused(self: &Arc<Self>) -> Vec<(String, DownloadMeta, bool)> {
        let tasks = self.tasks.lock();
        let metas = self.metas.lock();
        tasks.iter()
            .filter(|t| matches!(t.status, crate::types::DownloadStatus::Active | crate::types::DownloadStatus::Waiting | crate::types::DownloadStatus::Paused))
            .filter_map(|t| metas.get(&t.gid).map(|m| (t.gid.clone(), m.clone(), t.status == crate::types::DownloadStatus::Paused)))
            .collect()
    }

    async fn restore_resumables_inner(self: &Arc<Self>, items: Vec<(String, DownloadMeta, bool)>, honor_paused: bool) {
        for (old_gid, meta, was_paused) in items {
            let paused_start = honor_paused && was_paused;
            match self.add_with_meta(&meta.url, &meta.dir, &meta.out, &meta, true, paused_start).await {
                Ok(new_gid) => {
                    self.metas.lock().remove(&old_gid);
                    self.metas.lock().remove(&new_gid);
                    self.metas.lock().insert(new_gid.clone(), meta.clone());
                    let _ = new_gid;
                }
                Err(_) => {}
            }
        }
        self.refresh_now().await;
    }

    /// F02：aria2 就绪后的统一恢复入口。
    ///
    /// - 已接入 store：以持久队列（内存快照，启动时来自磁盘）为准重建 metas/tasks 映射，
    ///   Active/Waiting/Paused 重新 addUri（continue + .aria2 控制文件续传），Complete/Error 仅归档；
    /// - 未接入 store：退回内存兜底（restart 场景）。
    /// 恢复期间 `recovering=true` 抑制中间派发与落盘；结束后统一刷新并派发一次完整列表。
    async fn recover_after_ready(
        self: &Arc<Self>,
        fallback: Option<Vec<(String, DownloadMeta, bool)>>,
    ) {
        self.recovering.store(true, Ordering::SeqCst);
        if self.queue_store().is_some() {
            self.recover_from_store().await;
        } else if let Some(items) = fallback {
            self.restore_resumables_inner(items, true).await;
        }
        self.recovering.store(false, Ordering::SeqCst);
        self.refresh_and_emit().await;
        self.queue_hydrated.store(true, Ordering::SeqCst);
        self.persist_downloads(PersistUrgency::Now);
    }

    fn meta_from_persisted(p: &PersistedDownload) -> DownloadMeta {
        DownloadMeta {
            source_kind: p.source_kind,
            remote_path: p.remote_path.clone(),
            cloud_item: p.cloud_item.clone(),
            cloud_domain: p.cloud_domain.clone(),
            url: p.url.clone(),
            dir: p.dir.clone(),
            out: p.out.clone(),
            created_at_ms: p.created_at,
            // F03 的打包直链是瞬时资源；F02 持久化格式不保存它，重启恢复后按普通 HTTP 直链续传/重试。
            archive: None,
            account_key: p.account_key.clone(),
        }
    }

    fn archived_task_from_persisted(
        p: &PersistedDownload,
        status: DownloadStatus,
        error: Option<(Option<String>, Option<String>)>,
    ) -> DownloadTask {
        let total = p.total_bytes;
        let completed = if status == DownloadStatus::Complete && total > 0 {
            total
        } else {
            p.completed_bytes.min(if total > 0 { total } else { p.completed_bytes })
        };
        let progress = if total > 0 {
            (completed as f64 / total as f64).clamp(0.0, 1.0)
        } else if status == DownloadStatus::Complete {
            1.0
        } else {
            0.0
        };
        let name = if p.out.is_empty() { format!("任务 {}", p.gid) } else { p.out.clone() };
        let (error_code, error_message) = match error {
            Some((code, message)) => (code, message.map(|m| redact_sensitive(&m))),
            None => (None, None),
        };
        DownloadTask {
            gid: p.gid.clone(),
            name,
            status,
            progress,
            total_bytes: total,
            completed_bytes: completed,
            speed_bps: 0,
            error_code,
            error_message,
            dir: p.dir.clone(),
            out: p.out.clone(),
            source_kind: p.source_kind,
            remote_path: p.remote_path.clone(),
            created_at: p.created_at,
        }
    }

    /// 基于持久队列重建下载任务：
    /// - Complete/Error → 归档历史（不重新 addUri，不产生假完成事件）；
    /// - Removed → 丢弃（不复活）；
    /// - Active/Waiting/Paused → 云盘任务先尝试刷新签名直链（失败回退持久化的 URL），
    ///   再用 out/dir/paused + continue + .aria2 控制文件重新添加；添加失败的转为可见的 Error 任务
    ///   并保留元数据以便用户点击重试。
    async fn recover_from_store(self: &Arc<Self>) {
        let Some(store) = self.queue_store() else { return };
        let persisted = store.snapshot().downloads;
        let cloud = self.cloud_client.read().clone();
        // 旧 aria2 世代的 GID 已失效；只有在当前运行的 aria2 仍认识的 GID 才视为存活
        // （例如引擎已运行时再次调用 recover_incomplete），这些条目不重复添加、元数据保留。
        let live_gids = self.live_aria2_gids().await;
        {
            let mut metas = self.metas.lock();
            metas.retain(|gid, _| live_gids.contains(gid));
        }
        let mut archived: Vec<DownloadTask> = Vec::new();
        let mut cloud_hosts_ready = false;
        for p in persisted {
            if live_gids.contains(&p.gid) {
                continue;
            }
            match plan_download_recovery(&p) {
                DownloadRecoveryPlan::Drop => continue,
                DownloadRecoveryPlan::Archive { status } => {
                    self.metas.lock().insert(p.gid.clone(), Self::meta_from_persisted(&p));
                    let error = if status == DownloadStatus::Error {
                        Some((p.error_code.clone(), p.error_message.clone()))
                    } else {
                        None
                    };
                    archived.push(Self::archived_task_from_persisted(&p, status, error));
                }
                DownloadRecoveryPlan::Readd { paused } => {
                    let mut meta = Self::meta_from_persisted(&p);
                    // F07：属于其他已保存账号的下载绝不用当前账号凭据换取新直链；一律以暂停态恢复，等待用户切回原账号。
                    let foreign_account = !meta.account_key.is_empty() && meta.account_key != *self.account_key.read();
                    let paused = paused || foreign_account;
                    let mut url = p.url.clone();
                    if !foreign_account && needs_signed_url_refresh(&p) {
                        if let Some(client) = &cloud {
                            if client.is_logged_in() {
                                if !cloud_hosts_ready {
                                    let _ = client.init_hosts().await;
                                    cloud_hosts_ready = true;
                                }
                                if let Some(fresh) = refresh_cloud_url(client, &p).await {
                                    url = fresh;
                                }
                            }
                        }
                    }
                    meta.url = url.clone();
                    if url.trim().is_empty() {
                        let msg = "缺少下载地址且无法重新获取链接，请点击重试";
                        self.metas.lock().insert(p.gid.clone(), meta);
                        archived.push(Self::archived_task_from_persisted(
                            &p,
                            DownloadStatus::Error,
                            Some((Some("ERR_TASK_START_FAILED".to_string()), Some(msg.to_string()))),
                        ));
                        continue;
                    }
                    match self.add_with_meta(&url, &meta.dir, &meta.out, &meta, true, paused).await {
                        Ok(new_gid) => {
                            if new_gid != p.gid {
                                self.metas.lock().remove(&p.gid);
                            }
                        }
                        Err(e) => {
                            let msg = format!("恢复下载任务失败（{e}），请点击重试");
                            self.metas.lock().insert(p.gid.clone(), meta);
                            archived.push(Self::archived_task_from_persisted(
                                &p,
                                DownloadStatus::Error,
                                Some((Some("ERR_TASK_START_FAILED".to_string()), Some(msg))),
                            ));
                        }
                    }
                }
            }
        }
        *self.archived.lock() = archived;
    }

    /// 查询当前运行的 aria2 已认识的 GID（active/waiting/stopped）。
    async fn live_aria2_gids(&self) -> std::collections::HashSet<String> {
        let mut out = std::collections::HashSet::new();
        let Ok(rpc) = self.rpc().await else { return out };
        let keys = vec![json!("gid")];
        let calls = vec![
            ("tellActive", vec![json!(keys)]),
            ("tellWaiting", vec![json!(0), json!(1000), json!(keys)]),
            ("tellStopped", vec![json!(0), json!(1000), json!(keys)]),
        ];
        let Ok(res) = rpc.multicall(&calls).await else { return out };
        for entry in res.iter().take(3) {
            if let Some(arr) = entry.as_array() {
                for item in arr {
                    if let Some(gid) = item.get("gid").and_then(Value::as_str) {
                        out.insert(gid.to_string());
                    }
                }
            }
        }
        out
    }

    pub async fn add_with_meta(
        &self,
        url: &str,
        dir: &str,
        out: &str,
        meta: &DownloadMeta,
        resume: bool,
        paused_start: bool,
    ) -> Result<String, String> {
        // F07：调用方未显式带 account_key 时，以当前生效账号给任务打标（恢复流程会带上原记录的 key）。
        let mut meta_owned;
        let meta = if meta.account_key.is_empty() {
            meta_owned = meta.clone();
            meta_owned.account_key = self.account_key.read().clone();
            &meta_owned
        } else {
            meta
        };
        let rpc = self.rpc().await?;
        if !dir.is_empty() {
            std::fs::create_dir_all(dir).map_err(|e| format!("创建下载目录失败：{e}"))?;
        }
        let mut opts = json!({
            "dir": dir,
            "out": out,
            "continue": "true",
            "auto-file-renaming": "false",
            "split": "4",
            "max-connection-per-server": "4",
        });
        if resume {
            let aria2_ctl = Path::new(dir).join(format!("{out}.aria2"));
            // 续传仅在 .aria2 控制文件存在时允许；否则必须覆盖，避免异源残留文件续写损坏。
            opts["allow-overwrite"] = json!(!aria2_ctl.exists());
        }
        if meta.source_kind == DownloadSourceKind::Cloud {
            opts["header"] = json!(["Origin: https://yun.139.com", "Referer: https://yun.139.com/"]);
        }
        if paused_start {
            opts["pause"] = json!("true");
        }
        let gid = rpc.add_uri(url, opts).await.map_err(map_rpc_err)?;
        self.metas.lock().insert(gid.clone(), meta.clone());
        Ok(gid)
    }

    pub async fn add_download(
        &self,
        url: &str,
        dir: &str,
        out: &str,
        source_kind: DownloadSourceKind,
        remote_path: Option<String>,
        cloud_item: Option<FileItem>,
        cloud_domain: Option<String>,
        now_ms: i64,
    ) -> Result<String, String> {
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err("仅支持 HTTP/HTTPS 直链地址".into());
        }
        let meta = DownloadMeta {
            source_kind,
            remote_path,
            cloud_item,
            cloud_domain,
            url: url.to_string(),
            dir: dir.to_string(),
            out: out.to_string(),
            created_at_ms: now_ms,
            archive: None,
            account_key: self.account_key.read().clone(),
        };
        self.add_with_meta(url, dir, out, &meta, false, false).await
    }

    /// 仅测试使用：注入一个指向本地 Mock RPC 的句柄，从而在不启动 aria2、不联网的前提下
    /// 验证 `add_download` / `add_with_meta` 的真实入队路径。
    #[cfg(test)]
    pub(crate) async fn inject_rpc_for_test(&self, rpc: Arc<Aria2RpcClient>) {
        self.inner.lock().await.rpc = Some(rpc);
    }

    pub fn cached_task(&self, gid: &str) -> Option<DownloadTask> {
        self.tasks.lock().iter().find(|t| t.gid == gid).cloned()
    }

    pub async fn pause_gid(&self, gid: &str) -> Result<(), String> {
        let rpc = self.rpc().await?;
        rpc.call("pause", vec![json!(gid)]).await.map_err(map_rpc_err)?;
        self.refresh_and_emit().await;
        Ok(())
    }

    pub async fn resume_gid(&self, gid: &str) -> Result<(), String> {
        if let Some(t) = self.cached_task(gid) {
            if t.status == crate::types::DownloadStatus::Error {
                return Err("ERR_TASK_STATE:任务已失败，请点击重试以获取最新下载链接".into());
            }
        }
        let rpc = self.rpc().await?;
        rpc.call("unpause", vec![json!(gid)]).await.map_err(map_rpc_err)?;
        self.refresh_and_emit().await;
        Ok(())
    }

    pub async fn remove_gid(&self, gid: &str) -> Result<(), String> {
        let rpc = self.rpc().await?;
        let status = self.cached_task(gid).map(|t| t.status);
        match status {
            Some(crate::types::DownloadStatus::Complete)
            | Some(crate::types::DownloadStatus::Error)
            | Some(crate::types::DownloadStatus::Removed)
            | None => {
                let _ = rpc.call("removeDownloadResult", vec![json!(gid)]).await;
            }
            Some(_) => {
                let _ = rpc.call("remove", vec![json!(gid)]).await;
                let _ = rpc.call("removeDownloadResult", vec![json!(gid)]).await;
            }
        }
        self.metas.lock().remove(gid);
        self.tasks.lock().retain(|t| t.gid != gid);
        self.archived.lock().retain(|t| t.gid != gid);
        self.persist_downloads(PersistUrgency::Now);
        self.emit_tasks();
        Ok(())
    }

    pub fn meta_of(&self, gid: &str) -> Option<DownloadMeta> {
        self.metas.lock().get(gid).cloned()
    }

    pub async fn replace_retry(&self, old_gid: &str, new_url: &str) -> Result<String, String> {
        let old_meta = self.meta_of(old_gid)
            .ok_or_else(|| "ERR_NOT_FOUND:未找到该下载任务的元数据，请重新添加下载".to_string())?;
        let mut new_meta = old_meta.clone();
        new_meta.url = new_url.to_string();
        let new_gid = self.add_with_meta(new_url, &old_meta.dir, &old_meta.out, &new_meta, true, false).await
            .map_err(|e| format!("ERR_TASK_START_FAILED:{e}"))?;
        if let Ok(rpc) = self.rpc().await {
            let _ = rpc.call("remove", vec![json!(old_gid)]).await;
            let _ = rpc.call("removeDownloadResult", vec![json!(old_gid)]).await;
        }
        self.metas.lock().remove(old_gid);
        self.archived.lock().retain(|t| t.gid != old_gid);
        self.refresh_and_emit().await;
        self.persist_downloads(PersistUrgency::Now);
        Ok(new_gid)
    }

    pub async fn pause_all(&self) -> Result<(), String> {
        self.rpc().await?.call("pauseAll", vec![]).await.map_err(map_rpc_err)?;
        self.refresh_and_emit().await;
        Ok(())
    }

    pub async fn resume_all(&self) -> Result<(), String> {
        self.rpc().await?.call("unpauseAll", vec![]).await.map_err(map_rpc_err)?;
        self.refresh_and_emit().await;
        Ok(())
    }

    pub async fn change_global_options(&self, opts: Value) -> Result<(), String> {
        self.rpc().await?.call("changeGlobalOption", vec![opts]).await.map_err(map_rpc_err)?;
        Ok(())
    }

    pub async fn get_global_option(&self, key: &str) -> Result<Value, String> {
        let r = self.rpc().await?.call("getGlobalOption", vec![]).await.map_err(map_rpc_err)?;
        Ok(r.get(key).cloned().unwrap_or(Value::Null))
    }

    pub async fn apply_download_settings(&self, settings: &TransferSettings) -> Result<(), String> {
        // 记录最新的限速/并发设置，供 aria2 异常退出后的自动重启沿用（F02）。
        *self.last_settings.lock() = settings.clone();
        if self.rpc().await.is_err() {
            return Ok(());
        }
        let mut opts = json!({"max-concurrent-downloads": settings.download_concurrency.clamp(1, 32).to_string()});
        opts["max-download-limit"] = json!(if settings.max_download_bps > 0 { settings.max_download_bps.to_string() } else { "0".into() });
        self.change_global_options(opts).await
    }

    fn spawn_poll_loop(self: &Arc<Self>, rpc: Arc<Aria2RpcClient>, cancel: CancellationToken) {
        let weak = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break,
                    _ = tick.tick() => {
                        if let Some(manager) = weak.upgrade() {
                            manager.poll_tick(&rpc).await;
                        } else {
                            break;
                        }
                    }
                }
            }
        });
    }

}

/// 云盘下载的签名直链可能已过期：恢复时尽量用持久化的云盘条目/远端路径重新换取直链。
async fn refresh_cloud_url(client: &CmccClient, p: &PersistedDownload) -> Option<String> {
    let domain = p.cloud_domain.clone().unwrap_or_else(|| client.domain_type());
    let item = match &p.cloud_item {
        Some(it) => Some(it.clone()),
        None => match &p.remote_path {
            Some(rp) => client.resolve(rp).await.ok(),
            None => None,
        },
    }?;
    match client.download_url_for(&item, &domain).await {
        Ok(url) if !url.trim().is_empty() => Some(url),
        _ => None,
    }
}

fn map_rpc_err(e: String) -> String {
    if e.starts_with("ERR_") {
        e
    } else if e.contains("无法连接 aria2") || e.contains("超时") {
        format!("ERR_ARIA2_CONNECT:{e}")
    } else {
        format!("ERR_TASK_STATE:{e}")
    }
}

#[cfg(test)]
mod stale_rpc_generation_tests {
    use super::*;

    fn client() -> Arc<Aria2RpcClient> {
        Arc::new(Aria2RpcClient::new(1, "test-secret"))
    }

    /// 回归：旧引擎世代的轮询任务不得覆盖新引擎的状态（aria2 重启/重新拉起竞态）。
    #[tokio::test]
    async fn stale_poll_generation_cannot_mutate_current_engine_status() {
        let mgr = Arc::new(Aria2Manager::new());
        let old = client();
        {
            let mut inner = mgr.inner.lock().await;
            inner.rpc = Some(old.clone());
        }
        mgr.set_status(DownloadEngineState::Running, "old engine ok");
        assert!(mgr.is_current_rpc(&old).await);
        // 当前世代的连接中断：允许写入 Disconnected。
        assert!(mgr
            .set_status_if_current(&old, DownloadEngineState::Disconnected, "old engine interrupted")
            .await);
        assert_eq!(mgr.get_status().state, DownloadEngineState::Disconnected);

        // 模拟重启完成：新引擎接管 inner.rpc 并进入 Running。
        let new = client();
        {
            let mut inner = mgr.inner.lock().await;
            inner.rpc = Some(new.clone());
        }
        mgr.set_status(DownloadEngineState::Running, "new engine ok");
        // 旧世代在 collect_and_compare 之后才回到错误分支：不得把新引擎写成 Disconnected/Error。
        assert!(!mgr.is_current_rpc(&old).await);
        assert!(mgr.is_current_rpc(&new).await);
        assert!(!mgr
            .set_status_if_current(&old, DownloadEngineState::Disconnected, "stale interrupt")
            .await);
        assert!(!mgr
            .set_status_if_current(&old, DownloadEngineState::Error, "stale error")
            .await);
        let st = mgr.get_status();
        assert_eq!(st.state, DownloadEngineState::Running);
        assert_eq!(st.message, "new engine ok");
        assert!(mgr
            .set_status_if_current(&new, DownloadEngineState::Starting, "restarting")
            .await);
        assert_eq!(mgr.get_status().state, DownloadEngineState::Starting);
    }
}
