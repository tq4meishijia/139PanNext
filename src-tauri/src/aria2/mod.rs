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
use crate::types::{
    DownloadEngineState, DownloadEngineStatus, DownloadSourceKind, DownloadTask, DownloadUpdatedPayload,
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
    pub global_speed_bps: AtomicU64,
    intentional_stop: AtomicBool,
    operation_lock: tokio::sync::Mutex<()>,
    pub last_settings: Mutex<TransferSettings>,
    pub auto_restart_failures: std::sync::atomic::AtomicU32,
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
            global_speed_bps: AtomicU64::new(0),
            intentional_stop: AtomicBool::new(true),
            operation_lock: tokio::sync::Mutex::new(()),
            last_settings: Mutex::new(TransferSettings::default()),
            auto_restart_failures: std::sync::atomic::AtomicU32::new(0),
        }
    }

    pub fn attach_app(&self, app: AppHandle, cloud_client: CmccClient) {
        *self.app.lock() = Some(app);
        *self.cloud_client.write() = Some(cloud_client);
    }

    pub fn set_cloud_client(&self, client: CmccClient) {
        *self.cloud_client.write() = Some(client);
    }

    pub(crate) fn app_ref(&self) -> Option<AppHandle> {
        self.app.lock().clone()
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
        self.refresh_now().await;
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
        self.intentional_stop.store(true, Ordering::SeqCst);
        self.stop_process_locked().await;
        self.set_status(DownloadEngineState::Stopped, "下载引擎已停止");
    }

    pub async fn restart(self: &Arc<Self>, settings: &TransferSettings) -> Result<DownloadEngineStatus, String> {
        let _guard = self.operation_lock.lock().await;
        if self.intentional_stop.load(Ordering::SeqCst) {
            return Err("ERR_ARIA2_CONNECT:下载引擎已停止，请通过启动接口重新拉起".into());
        }
        let resumables = self.collect_resumables_with_paused();
        self.intentional_stop.store(true, Ordering::SeqCst);
        // 先进入 Starting 再拆旧引擎：避免清空 rpc 后 status 仍为 Running，
        // 让并发调用方（如 ensure_engine）把正在重启的引擎误判为可用。
        self.set_status(DownloadEngineState::Starting, "正在重启 aria2 下载引擎...");
        self.stop_process_locked().await;
        self.tasks.lock().clear();
        self.start_locked(settings).await?;
        self.restore_resumables(resumables).await;
        self.refresh_now().await;
        Ok(self.get_status())
    }

    pub async fn recover_incomplete(self: &Arc<Self>) {
        let resumables = self.collect_resumables_with_paused();
        if !resumables.is_empty() {
            self.restore_resumables_inner(resumables, false).await;
        }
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

    async fn restore_resumables(self: &Arc<Self>, items: Vec<(String, DownloadMeta, bool)>) {
        self.restore_resumables_inner(items, true).await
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

    pub async fn add_with_meta(
        &self,
        url: &str,
        dir: &str,
        out: &str,
        meta: &DownloadMeta,
        resume: bool,
        paused_start: bool,
    ) -> Result<String, String> {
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
        self.refresh_and_emit().await;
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
