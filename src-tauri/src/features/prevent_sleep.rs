//! F21：传输期间阻止 Windows 系统空闲休眠。
//!
//! 设计要点：
//! - 只使用 `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)`，刻意不含
//!   `ES_DISPLAY_REQUIRED`：只阻止空闲睡眠/休眠，不要求屏幕常亮。
//! - 该 Win32 API 按线程生效。所有平台调用都发生在名为 `pannext-prevent-sleep` 的专用管理线程内，
//!   复位也由同一线程完成（RAII 守卫在管理线程退出/panic unwind 时兜底复位）。
//! - 状态判定是纯函数：活动上传（Queued/Running）或活动下载（Active/Waiting，且 aria2 引擎处于
//!   Running）> 0 且用户开关开启时才阻止；全部暂停/完成/失败/取消/队列为空/引擎未运行时恢复。
//! - 不请求管理员权限、不修改电源计划/注册表/计划任务。
//! - 非 Windows 平台使用 no-op 桩（`supported() == false`）。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

use crate::protocol::now_ms;
use crate::types::{DownloadStatus, DownloadTask, TransferStatus, TransferTask};

/// 前端监听的状态变化事件（payload：`PreventSleepStatus`）。
pub const PREVENT_SLEEP_UPDATED_EVENT: &str = "prevent-sleep://updated";
/// 平台调用失败后的重试间隔；成功后管理线程空闲等待通知，不轮询。
pub const RETRY_INTERVAL: Duration = Duration::from_secs(1);
/// 单次同步等待平台调用落定的上限；仅在实际需要平台调用时等待（正常微秒级）。
pub const SETTLE_TIMEOUT: Duration = Duration::from_millis(250);
/// 退出时等待专用管理线程复位并退出的上限。
pub const RELEASE_TIMEOUT: Duration = Duration::from_millis(800);

fn lock_unpoisoned<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---------------------------------------------------------------------------
// 平台后端抽象（可注入，便于测试）
// ---------------------------------------------------------------------------

/// 电源请求后端。`apply` 必须由调用它的那个线程负责复位语义（Windows 线程亲和）。
pub trait PowerBackend: Send + 'static {
    /// 在当前线程上应用期望状态。
    /// 返回 `Ok(true)`：当前线程已保持系统不休眠；`Ok(false)`：未保持（已复位或平台 no-op）。
    fn apply(&mut self, inhibit: bool) -> Result<bool, String>;
    /// 当前平台是否支持阻止系统空闲睡眠。
    fn supported(&self) -> bool;
    /// 平台标识（状态可观测字段）。
    fn platform(&self) -> &'static str;
}

/// 真实 Windows 后端。
#[cfg(windows)]
#[derive(Debug, Default)]
pub struct WindowsPowerBackend;

#[cfg(windows)]
impl PowerBackend for WindowsPowerBackend {
    fn apply(&mut self, inhibit: bool) -> Result<bool, String> {
        use windows_sys::Win32::System::Power::{
            SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
        };
        // ES_CONTINUOUS + ES_SYSTEM_REQUIRED：阻止空闲睡眠/休眠。
        // 刻意不使用 ES_DISPLAY_REQUIRED：屏幕仍按用户电源设置正常熄灭/锁屏。
        let flags = ES_CONTINUOUS | if inhibit { ES_SYSTEM_REQUIRED } else { 0 };
        // SAFETY: 纯 FFI 调用，无指针参数；调用发生在 SleepInhibitor 的专用管理线程上。
        let previous = unsafe { SetThreadExecutionState(flags) };
        if previous == 0 {
            let code = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            Err(format!(
                "ERR_PREVENT_SLEEP:SetThreadExecutionState 调用失败（Win32 错误 {code}）"
            ))
        } else {
            Ok(inhibit)
        }
    }

    fn supported(&self) -> bool {
        true
    }

    fn platform(&self) -> &'static str {
        "windows"
    }
}

/// 非 Windows 平台（及测试）的 no-op 桩：不调用任何系统 API，也从不声称正在阻止。
#[derive(Debug, Default)]
pub struct NoopPowerBackend;

impl PowerBackend for NoopPowerBackend {
    fn apply(&mut self, _inhibit: bool) -> Result<bool, String> {
        Ok(false)
    }

    fn supported(&self) -> bool {
        false
    }

    fn platform(&self) -> &'static str {
        "noop"
    }
}

/// 当前平台默认后端：Windows 真实 API，其它平台 no-op 桩。
#[cfg(windows)]
pub type PlatformBackend = WindowsPowerBackend;
#[cfg(not(windows))]
pub type PlatformBackend = NoopPowerBackend;

// ---------------------------------------------------------------------------
// 纯状态判定
// ---------------------------------------------------------------------------

/// 上传任务是否属于“活动”：Queued（已入队，等待并发槽位/调度/重试）与 Running（正在传输）。
/// Paused / Completed / Failed / Canceled 均非活动。
pub fn is_active_upload_status(status: TransferStatus) -> bool {
    matches!(status, TransferStatus::Queued | TransferStatus::Running)
}

/// 下载任务是否属于“活动”：Active（运行中）与 Waiting（aria2 已受理并排队，可能因下载并发已满）。
/// Paused / Complete / Error / Removed 均非活动。
pub fn is_active_download_status(status: DownloadStatus) -> bool {
    matches!(status, DownloadStatus::Active | DownloadStatus::Waiting)
}

/// 活动传输计数（上传 + 下载）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TransferActivity {
    pub active_uploads: usize,
    pub active_downloads: usize,
}

impl TransferActivity {
    pub fn total(&self) -> usize {
        self.active_uploads + self.active_downloads
    }

    pub fn is_active(&self) -> bool {
        self.total() > 0
    }
}

/// 一次同步的判定结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SleepDecision {
    pub enabled: bool,
    pub activity: TransferActivity,
    pub download_engine_running: bool,
    /// 期望是否阻止系统空闲睡眠。
    pub should_inhibit: bool,
}

/// 纯函数：根据真实任务状态、引擎状态与用户开关决定是否阻止空闲睡眠。
///
/// 边界语义：
/// - **排队但并发已满**：上传 `Queued` / 下载 `Waiting` 仍计入活动——它们正在等待并发槽位，队列
///   非空就要保持阻止；并发已满只限制同时 `Running`/`Active` 的数量，不改变“仍有活要干”的事实。
/// - **全部暂停**：上传 `Paused`、下载 `Paused`（aria2 raw status= paused 映射而来）均不计入，
///   因此全部暂停 ⇒ 活动数为 0 ⇒ 不阻止。
/// - **完成/失败/取消**：`Completed`/`Failed`/`Canceled`、`Complete`/`Error`/`Removed` 均不计入。
/// - **引擎不可用**：仅当 aria2 引擎处于 `Running` 时缓存的下载任务才可信；`Starting` /
///   `Disconnected` / `Error` / `Stopped` 时 `Aria2Manager.tasks` 可能是陈旧的 Active/Waiting，
///   此时忽略下载任务（上传不受影响），避免引擎已停仍永久阻止休眠。
/// - **开关关闭**：`enabled == false` 时永不阻止（即使有活动任务）。
pub fn decide_sleep_inhibition(
    enabled: bool,
    uploads: &[TransferTask],
    downloads: &[DownloadTask],
    download_engine_running: bool,
) -> SleepDecision {
    let active_uploads = uploads
        .iter()
        .filter(|t| is_active_upload_status(t.status))
        .count();
    let active_downloads = if download_engine_running {
        downloads
            .iter()
            .filter(|t| is_active_download_status(t.status))
            .count()
    } else {
        0
    };
    let activity = TransferActivity {
        active_uploads,
        active_downloads,
    };
    SleepDecision {
        enabled,
        activity,
        download_engine_running,
        should_inhibit: enabled && activity.is_active(),
    }
}

/// 纯函数：生成面向用户/日志的状态说明（状态栏 tooltip、设置区摘要、命令返回值共用）。
pub fn describe_status(
    enabled: bool,
    supported: bool,
    activity: TransferActivity,
    inhibiting: bool,
    last_error: Option<&str>,
) -> String {
    if !enabled {
        return "已关闭「传输时阻止休眠」".to_string();
    }
    if !activity.is_active() {
        return "无活动传输".to_string();
    }
    if !supported {
        return "当前平台不支持阻止系统睡眠（仅 Windows 生效）".to_string();
    }
    if inhibiting {
        return format!(
            "传输中已阻止系统空闲睡眠（上传 {} 个、下载 {} 个）",
            activity.active_uploads, activity.active_downloads
        );
    }
    match last_error {
        Some(err) => format!("阻止系统睡眠失败：{err}"),
        None => "正在阻止系统睡眠…".to_string(),
    }
}

// ---------------------------------------------------------------------------
// 专用管理线程 + RAII 复位
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct SharedState {
    desired: bool,
    shutdown: bool,
    /// 最近一次成功应用的目标状态；`None` 仅构造期使用，实际初始为 `Some(false)`。
    applied: Option<bool>,
    /// 平台当前是否实际处于“阻止”状态（最近一次成功调用返回的 actual）。
    inhibiting: bool,
    /// 平台 `apply` 调用次数（成功失败都计），用于等待调用落定与测试断言。
    attempts: u64,
    last_error: Option<String>,
}

struct Shared {
    state: Mutex<SharedState>,
    cv: Condvar,
}

/// 管理线程状态快照（供控制器/测试/可观测性读取）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InhibitorSnapshot {
    pub desired: bool,
    pub applied: Option<bool>,
    pub inhibiting: bool,
    pub alive: bool,
    pub attempts: u64,
    pub last_error: Option<String>,
}

fn snapshot_of(st: &SharedState, alive: bool) -> InhibitorSnapshot {
    InhibitorSnapshot {
        desired: st.desired,
        applied: st.applied,
        inhibiting: st.inhibiting,
        alive,
        attempts: st.attempts,
        last_error: st.last_error.clone(),
    }
}

/// 管理线程退出守卫：正常 shutdown 或 panic unwind 时都在同一管理线程上复位一次，并标记线程已退出。
struct ManagerThread<B: PowerBackend> {
    backend: Option<B>,
    shared: Arc<Shared>,
    alive: Arc<AtomicBool>,
}

impl<B: PowerBackend> Drop for ManagerThread<B> {
    fn drop(&mut self) {
        let (need_reset, unexpected_exit) = {
            let st = lock_unpoisoned(&self.shared.state);
            (st.inhibiting || st.applied == Some(true), !st.shutdown)
        };
        if need_reset {
            if let Some(backend) = self.backend.as_mut() {
                let result = backend.apply(false);
                let mut st = lock_unpoisoned(&self.shared.state);
                st.attempts += 1;
                match result {
                    Ok(_) => {
                        st.applied = Some(false);
                        st.inhibiting = false;
                    }
                    Err(err) => {
                        // 复位失败：保留 inhibiting 原值如实上报，交由退出路径告警/线程结束兜底。
                        if st.last_error.is_none() {
                            st.last_error = Some(err);
                        }
                    }
                }
            }
        }
        {
            let mut st = lock_unpoisoned(&self.shared.state);
            if unexpected_exit && st.last_error.is_none() {
                st.last_error = Some("ERR_PREVENT_SLEEP:休眠管理线程意外退出".to_string());
            }
        }
        self.alive.store(false, Ordering::SeqCst);
        self.shared.cv.notify_all();
    }
}

fn manager_thread_main<B: PowerBackend>(
    backend: B,
    shared: Arc<Shared>,
    alive: Arc<AtomicBool>,
    retry_interval: Duration,
) {
    let mut owner = ManagerThread {
        backend: Some(backend),
        shared: shared.clone(),
        alive,
    };
    loop {
        let mut st = lock_unpoisoned(&shared.state);
        if st.shutdown {
            break;
        }
        let want = st.desired;
        if st.applied != Some(want) {
            // 平台调用很快；持状态锁执行，避免“读到旧 desired → 释放锁 → 应用旧值”的窗口，
            // 让 request()/release_blocking() 等待 attempts 变化时语义确定。
            let result = match owner.backend.as_mut() {
                Some(backend) => backend.apply(want),
                None => break,
            };
            st.attempts += 1;
            match result {
                Ok(actual) => {
                    st.applied = Some(want);
                    st.inhibiting = actual;
                    st.last_error = None;
                }
                Err(err) => {
                    // 失败不伪装成功：applied 保持旧值，管理线程按 retry_interval 重试；
                    // inhibiting 保留原值（阻止失败→仍为 false；复位失败→仍为 true 并继续重试）。
                    st.last_error = Some(err);
                    drop(st);
                    // 先唤醒等待落定的调用方（让其看到失败原因），再按 retry_interval 退避重试；
                    // desired 变化或 shutdown 会提前唤醒，不会忙等。
                    shared.cv.notify_all();
                    let waiting = lock_unpoisoned(&shared.state);
                    let (_guard, _) = shared
                        .cv
                        .wait_timeout(waiting, retry_interval)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    continue;
                }
            }
            drop(st);
            shared.cv.notify_all();
            continue;
        }
        // 已落定：阻塞等待通知（或失败重试定时）——无忙等待。
        let (guard, _) = shared
            .cv
            .wait_timeout(st, retry_interval)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drop(guard);
    }
    // 离开作用域前先释放状态锁，再触发 RAII 复位。
    drop(owner);
}

/// 传输防休眠的执行器：专用管理线程是唯一调用平台 API 的线程。
pub struct SleepInhibitor {
    shared: Arc<Shared>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    alive: Arc<AtomicBool>,
    supported: bool,
    platform: &'static str,
}

impl SleepInhibitor {
    pub const THREAD_NAME: &'static str = "pannext-prevent-sleep";

    /// 创建并启动管理线程（线程名 `pannext-prevent-sleep`）。
    pub fn new<B: PowerBackend>(backend: B, retry_interval: Duration) -> Arc<Self> {
        let supported = backend.supported();
        let platform = backend.platform();
        let shared = Arc::new(Shared {
            state: Mutex::new(SharedState {
                desired: false,
                shutdown: false,
                applied: Some(false),
                inhibiting: false,
                attempts: 0,
                last_error: None,
            }),
            cv: Condvar::new(),
        });
        let alive = Arc::new(AtomicBool::new(true));
        let retry = retry_interval.max(Duration::from_millis(5));
        let spawned = {
            let shared = shared.clone();
            let alive = alive.clone();
            std::thread::Builder::new()
                .name(Self::THREAD_NAME.to_string())
                .spawn(move || manager_thread_main(backend, shared, alive, retry))
        };
        match spawned {
            Ok(handle) => Arc::new(Self {
                shared,
                thread: Mutex::new(Some(handle)),
                alive,
                supported,
                platform,
            }),
            Err(err) => {
                {
                    let mut st = lock_unpoisoned(&shared.state);
                    st.last_error = Some(format!("ERR_PREVENT_SLEEP:无法启动休眠管理线程：{err}"));
                }
                alive.store(false, Ordering::SeqCst);
                Arc::new(Self {
                    shared,
                    thread: Mutex::new(None),
                    alive,
                    supported: false,
                    platform,
                })
            }
        }
    }

    /// 使用当前平台默认后端创建（Windows 真实 API / 其它平台 no-op）。
    pub fn platform_default(retry_interval: Duration) -> Arc<Self> {
        Self::new(PlatformBackend::default(), retry_interval)
    }

    pub fn snapshot(&self) -> InhibitorSnapshot {
        let st = lock_unpoisoned(&self.shared.state);
        snapshot_of(&st, self.alive.load(Ordering::SeqCst))
    }

    pub fn supported(&self) -> bool {
        self.supported
    }

    pub fn platform(&self) -> &'static str {
        self.platform
    }

    /// 设置期望状态但不等待落定（不阻塞）。
    pub fn set_desired(&self, inhibit: bool) {
        let mut st = lock_unpoisoned(&self.shared.state);
        if st.desired != inhibit {
            st.desired = inhibit;
            self.shared.cv.notify_all();
        }
    }

    /// 设置期望状态并等待落定：若 `applied != Some(inhibit)`，唤醒管理线程并最多等待
    /// `settle_timeout` 直到一次新的平台调用尝试完成（成功或失败都算），返回快照。
    /// 幂等：目标已是 `applied` 时不会产生新的平台调用。
    pub fn request(&self, inhibit: bool, settle_timeout: Duration) -> InhibitorSnapshot {
        let mut st = lock_unpoisoned(&self.shared.state);
        st.desired = inhibit;
        let alive = self.alive.load(Ordering::SeqCst);
        if st.shutdown || !alive || st.applied == Some(inhibit) {
            drop(st);
            self.shared.cv.notify_all();
            return self.snapshot();
        }
        let attempts_before = st.attempts;
        self.shared.cv.notify_all();
        let deadline = Instant::now() + settle_timeout;
        loop {
            let attempt_done = st.attempts != attempts_before;
            if st.applied == Some(inhibit)
                || (attempt_done && st.last_error.is_some())
                || st.shutdown
                || !self.alive.load(Ordering::SeqCst)
            {
                let alive = self.alive.load(Ordering::SeqCst);
                return snapshot_of(&st, alive);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                let alive = self.alive.load(Ordering::SeqCst);
                return snapshot_of(&st, alive);
            }
            let (guard, _) = self
                .shared
                .cv
                .wait_timeout(st, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st = guard;
        }
    }

    /// 退出/关闭路径：无条件请求复位（与开关、任务状态无关）并等待（最多 `timeout`）。
    /// 返回 `true` 表示平台当前已不再阻止；`false` 表示复位未在超时内确认（已记录 last_error）。
    pub fn release_blocking(&self, timeout: Duration) -> bool {
        {
            let mut st = lock_unpoisoned(&self.shared.state);
            st.desired = false;
            self.shared.cv.notify_all();
        }
        let deadline = Instant::now() + timeout;
        let mut st = lock_unpoisoned(&self.shared.state);
        loop {
            if !st.inhibiting && st.applied == Some(false) {
                return true;
            }
            if !self.alive.load(Ordering::SeqCst) {
                return !st.inhibiting;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return !st.inhibiting;
            }
            let (guard, _) = self
                .shared
                .cv
                .wait_timeout(st, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            st = guard;
        }
    }

    /// 显式关闭：复位、等待管理线程退出并 join；可重复调用（幂等）。
    pub fn shutdown(&self) {
        let handle = { lock_unpoisoned(&self.thread).take() };
        let Some(handle) = handle else { return };
        {
            let mut st = lock_unpoisoned(&self.shared.state);
            st.desired = false;
            st.shutdown = true;
            self.shared.cv.notify_all();
        }
        if handle.thread().id() != std::thread::current().id() {
            let _ = handle.join();
        }
    }

}

impl Drop for SleepInhibitor {
    fn drop(&mut self) {
        // RAII：即使上层没有显式调用 release_blocking/shutdown，也会让管理线程在同线程复位并退出。
        self.shutdown();
    }
}

// ---------------------------------------------------------------------------
// 控制器：开关 + 状态发布 + 事件
// ---------------------------------------------------------------------------

/// 面向命令/前端/事件的可观测状态（camelCase JSON）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreventSleepStatus {
    /// 用户开关“传输时阻止空闲睡眠”。
    pub enabled: bool,
    /// 当前平台是否支持阻止系统空闲睡眠（仅 Windows 为 true）。
    pub supported: bool,
    pub platform: String,
    /// 根据任务状态与开关，期望是否阻止。
    pub desired: bool,
    /// 平台当前是否实际正在阻止（`desired && 管理线程实际 inhibiting`）。
    pub inhibiting: bool,
    pub active_uploads: usize,
    pub active_downloads: usize,
    pub active_total: usize,
    /// 面向用户的说明（含活动数量/关闭/不支持/失败原因）。
    pub reason: String,
    pub last_error: Option<String>,
    pub updated_at_ms: i64,
}

fn same_status(a: &PreventSleepStatus, b: &PreventSleepStatus) -> bool {
    a.enabled == b.enabled
        && a.supported == b.supported
        && a.platform == b.platform
        && a.desired == b.desired
        && a.inhibiting == b.inhibiting
        && a.active_uploads == b.active_uploads
        && a.active_downloads == b.active_downloads
        && a.active_total == b.active_total
        && a.reason == b.reason
        && a.last_error == b.last_error
}

pub struct PreventSleepController {
    inhibitor: Arc<SleepInhibitor>,
    enabled: AtomicBool,
    status: Mutex<PreventSleepStatus>,
    app: Mutex<Option<AppHandle>>,
    settle_timeout: Duration,
    /// 串行化 reconcile：后台循环/命令/事件并发调用时，把“判定→落定→发布”整体线性化，
    /// 避免两个冲突期望互相覆盖，导致某次调用返回的状态与它自己的判定不一致。
    reconcile_gate: Mutex<()>,
}

impl PreventSleepController {
    /// 默认构造：当前平台后端 + 默认重试/落定上限。
    pub fn new(enabled: bool) -> Arc<Self> {
        Self::with_inhibitor(
            enabled,
            SleepInhibitor::platform_default(RETRY_INTERVAL),
            SETTLE_TIMEOUT,
        )
    }

    /// 注入自定义执行器（测试用 fake 后端 / no-op 后端）。
    pub fn with_inhibitor(
        enabled: bool,
        inhibitor: Arc<SleepInhibitor>,
        settle_timeout: Duration,
    ) -> Arc<Self> {
        let snap = inhibitor.snapshot();
        let supported = inhibitor.supported();
        let status = PreventSleepStatus {
            enabled,
            supported,
            platform: inhibitor.platform().to_string(),
            desired: false,
            inhibiting: false,
            active_uploads: 0,
            active_downloads: 0,
            active_total: 0,
            reason: describe_status(enabled, supported, TransferActivity::default(), false, snap.last_error.as_deref()),
            last_error: snap.last_error,
            updated_at_ms: now_ms(),
        };
        Arc::new(Self {
            inhibitor,
            enabled: AtomicBool::new(enabled),
            status: Mutex::new(status),
            app: Mutex::new(None),
            settle_timeout,
            reconcile_gate: Mutex::new(()),
        })
    }

    /// 绑定 AppHandle 以发布 `prevent-sleep://updated` 事件（测试可不绑定）。
    pub fn attach_app(&self, app: AppHandle) {
        *lock_unpoisoned(&self.app) = Some(app);
    }

    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// 仅更新开关值；实际阻止状态在下一次 `reconcile` 落定（命令/后台循环都会立刻触发）。
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::SeqCst);
    }

    pub fn status(&self) -> PreventSleepStatus {
        lock_unpoisoned(&self.status).clone()
    }

    pub fn inhibitor(&self) -> &Arc<SleepInhibitor> {
        &self.inhibitor
    }

    /// 同步一次：纯判定 → 请求执行器 → 发布状态；仅当可观测字段变化时更新 `updated_at_ms` 并 emit 事件。
    pub fn reconcile(
        &self,
        uploads: &[TransferTask],
        downloads: &[DownloadTask],
        download_engine_running: bool,
    ) -> PreventSleepStatus {
        let _gate = lock_unpoisoned(&self.reconcile_gate);
        let enabled = self.enabled();
        let decision = decide_sleep_inhibition(enabled, uploads, downloads, download_engine_running);
        let snap = self
            .inhibitor
            .request(decision.should_inhibit, self.settle_timeout);
        let supported = self.inhibitor.supported();
        let inhibiting = decision.should_inhibit && snap.inhibiting && snap.alive;
        let mut last_error = snap.last_error.clone();
        if decision.should_inhibit && !snap.alive && last_error.is_none() {
            last_error = Some("ERR_PREVENT_SLEEP:休眠管理线程已退出".to_string());
        }
        let next = PreventSleepStatus {
            enabled,
            supported,
            platform: self.inhibitor.platform().to_string(),
            desired: decision.should_inhibit,
            inhibiting,
            active_uploads: decision.activity.active_uploads,
            active_downloads: decision.activity.active_downloads,
            active_total: decision.activity.total(),
            reason: describe_status(
                enabled,
                supported,
                decision.activity,
                inhibiting,
                last_error.as_deref(),
            ),
            last_error,
            updated_at_ms: 0,
        };
        let (to_emit, result) = {
            let mut cur = lock_unpoisoned(&self.status);
            if same_status(&cur, &next) {
                // 可观测字段未变化：不更新时间戳、不发事件，返回本次调用自己的判定结果。
                let mut same = next;
                same.updated_at_ms = cur.updated_at_ms;
                (None, same)
            } else {
                let mut stored = next;
                stored.updated_at_ms = now_ms();
                *cur = stored.clone();
                (Some(stored.clone()), stored)
            }
        };
        if let Some(published) = to_emit {
            if let Some(app) = lock_unpoisoned(&self.app).clone() {
                let _ = app.emit(PREVENT_SLEEP_UPDATED_EVENT, &published);
            }
        }
        result
    }

    /// 退出/关闭应用：无条件复位并等待，返回是否已确认不再阻止。
    pub fn release_blocking(&self, timeout: Duration) -> bool {
        let released = self.inhibitor.release_blocking(timeout);
        {
            let mut cur = lock_unpoisoned(&self.status);
            cur.desired = false;
            if released {
                cur.inhibiting = false;
                cur.active_uploads = 0;
                cur.active_downloads = 0;
                cur.active_total = 0;
            }
            let activity = TransferActivity {
                active_uploads: cur.active_uploads,
                active_downloads: cur.active_downloads,
            };
            cur.reason = describe_status(
                cur.enabled,
                cur.supported,
                activity,
                cur.inhibiting,
                cur.last_error.as_deref(),
            );
            cur.updated_at_ms = now_ms();
        }
        released
    }
}

impl Drop for PreventSleepController {
    fn drop(&mut self) {
        // 异常析构路径兜底：确保管理线程复位并退出。
        self.inhibitor.shutdown();
    }
}

// ---------------------------------------------------------------------------
// Tauri 命令（只读查询 + 开关）
// ---------------------------------------------------------------------------

#[tauri::command(rename_all = "camelCase")]
pub fn prevent_sleep_get_status(
    state: tauri::State<'_, Arc<crate::state::AppState>>,
) -> PreventSleepStatus {
    state.inner().sync_prevent_sleep()
}

#[tauri::command(rename_all = "camelCase")]
pub fn prevent_sleep_set_enabled(
    enabled: bool,
    state: tauri::State<'_, Arc<crate::state::AppState>>,
) -> Result<PreventSleepStatus, String> {
    state.inner().set_prevent_sleep_enabled(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::DownloadSourceKind;
    use std::collections::VecDeque;
    use std::thread::ThreadId;

    // ---- 真实结构体构造辅助 ----

    fn upload(id: &str, status: TransferStatus) -> TransferTask {
        TransferTask {
            id: id.to_string(),
            kind: "file".to_string(),
            name: format!("{id}.bin"),
            local_path: format!("C:/tmp/{id}.bin"),
            remote_path: format!("/remote/{id}.bin"),
            total_bytes: 1024,
            transferred_bytes: 0,
            status,
            error: None,
            speed_bps: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn download(gid: &str, status: DownloadStatus) -> DownloadTask {
        DownloadTask {
            gid: gid.to_string(),
            name: format!("{gid}.bin"),
            status,
            progress: 0.0,
            total_bytes: 1024,
            completed_bytes: 0,
            speed_bps: 0,
            error_code: None,
            error_message: None,
            dir: "C:/tmp".to_string(),
            out: format!("{gid}.bin"),
            source_kind: DownloadSourceKind::Url,
            remote_path: None,
            created_at: 0,
        }
    }

    const ALL_UPLOAD: [TransferStatus; 6] = [
        TransferStatus::Queued,
        TransferStatus::Running,
        TransferStatus::Paused,
        TransferStatus::Completed,
        TransferStatus::Failed,
        TransferStatus::Canceled,
    ];
    const ALL_DOWNLOAD: [DownloadStatus; 6] = [
        DownloadStatus::Active,
        DownloadStatus::Waiting,
        DownloadStatus::Paused,
        DownloadStatus::Complete,
        DownloadStatus::Error,
        DownloadStatus::Removed,
    ];

    // ---- 可注入 fake 后端 ----

    #[derive(Debug, Clone)]
    struct FakeCall {
        thread: ThreadId,
        name: String,
        inhibit: bool,
        failed: bool,
    }

    #[derive(Default)]
    struct FakeInner {
        log: Mutex<Vec<FakeCall>>,
        fail_next: Mutex<VecDeque<bool>>,
        panic_next: Mutex<VecDeque<bool>>,
    }

    #[derive(Clone, Default)]
    struct FakeBackend {
        inner: Arc<FakeInner>,
    }

    impl FakeBackend {
        fn new() -> Self {
            Self::default()
        }
        fn fail_next(&self) {
            self.inner.fail_next.lock().unwrap().push_back(true);
        }
        fn panic_next(&self) {
            self.inner.panic_next.lock().unwrap().push_back(true);
        }
        /// (inhibit, succeeded)
        fn calls(&self) -> Vec<(bool, bool)> {
            self.inner
                .log
                .lock()
                .unwrap()
                .iter()
                .map(|c| (c.inhibit, !c.failed))
                .collect()
        }
        fn thread_ids(&self) -> Vec<ThreadId> {
            self.inner.log.lock().unwrap().iter().map(|c| c.thread).collect()
        }
        fn thread_names(&self) -> Vec<String> {
            self.inner.log.lock().unwrap().iter().map(|c| c.name.clone()).collect()
        }
        fn call_count(&self) -> usize {
            self.inner.log.lock().unwrap().len()
        }
    }

    impl PowerBackend for FakeBackend {
        fn apply(&mut self, inhibit: bool) -> Result<bool, String> {
            let should_panic = self
                .inner
                .panic_next
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(false);
            let should_fail = self
                .inner
                .fail_next
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(false);
            let current = std::thread::current();
            self.inner.log.lock().unwrap().push(FakeCall {
                thread: current.id(),
                name: current.name().unwrap_or("").to_string(),
                inhibit,
                failed: should_panic || should_fail,
            });
            if should_panic {
                panic!("fake backend panic");
            }
            if should_fail {
                Err("ERR_PREVENT_SLEEP:fake backend failure".to_string())
            } else {
                Ok(inhibit)
            }
        }
        fn supported(&self) -> bool {
            true
        }
        fn platform(&self) -> &'static str {
            "fake"
        }
    }

    const FAST_RETRY: Duration = Duration::from_millis(10);
    const FAST_SETTLE: Duration = Duration::from_millis(1000);

    fn fake_inhibitor(backend: &FakeBackend) -> Arc<SleepInhibitor> {
        SleepInhibitor::new(backend.clone(), FAST_RETRY)
    }

    fn fake_controller(enabled: bool, inhibitor: &Arc<SleepInhibitor>) -> Arc<PreventSleepController> {
        PreventSleepController::with_inhibitor(enabled, inhibitor.clone(), FAST_SETTLE)
    }

    fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if cond() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // ---- 1. 纯状态判定 ----

    #[test]
    fn upload_status_boundaries() {
        for status in ALL_UPLOAD {
            let active = matches!(status, TransferStatus::Queued | TransferStatus::Running);
            assert_eq!(is_active_upload_status(status), active, "upload {status:?}");
        }
        assert!(is_active_upload_status(TransferStatus::Queued));
        assert!(is_active_upload_status(TransferStatus::Running));
        assert!(!is_active_upload_status(TransferStatus::Paused));
        assert!(!is_active_upload_status(TransferStatus::Completed));
        assert!(!is_active_upload_status(TransferStatus::Failed));
        assert!(!is_active_upload_status(TransferStatus::Canceled));
    }

    #[test]
    fn download_status_boundaries() {
        for status in ALL_DOWNLOAD {
            let active = matches!(status, DownloadStatus::Active | DownloadStatus::Waiting);
            assert_eq!(is_active_download_status(status), active, "download {status:?}");
        }
        assert!(is_active_download_status(DownloadStatus::Active));
        assert!(is_active_download_status(DownloadStatus::Waiting));
        assert!(!is_active_download_status(DownloadStatus::Paused));
        assert!(!is_active_download_status(DownloadStatus::Complete));
        assert!(!is_active_download_status(DownloadStatus::Error));
        assert!(!is_active_download_status(DownloadStatus::Removed));
    }

    #[test]
    fn empty_queues_never_inhibit() {
        for engine_running in [true, false] {
            let d = decide_sleep_inhibition(true, &[], &[], engine_running);
            assert!(!d.should_inhibit);
            assert_eq!(d.activity.total(), 0);
            assert_eq!(d.download_engine_running, engine_running);
        }
    }

    #[test]
    fn mixed_states_count_only_active_tasks() {
        let uploads: Vec<TransferTask> = vec![
            upload("u1", TransferStatus::Running),
            upload("u2", TransferStatus::Queued),
            upload("u3", TransferStatus::Paused),
            upload("u4", TransferStatus::Completed),
            upload("u5", TransferStatus::Failed),
            upload("u6", TransferStatus::Canceled),
            upload("u7", TransferStatus::Queued),
        ];
        let downloads: Vec<DownloadTask> = vec![
            download("d1", DownloadStatus::Active),
            download("d2", DownloadStatus::Waiting),
            download("d3", DownloadStatus::Paused),
            download("d4", DownloadStatus::Complete),
            download("d5", DownloadStatus::Error),
            download("d6", DownloadStatus::Removed),
        ];
        let d = decide_sleep_inhibition(true, &uploads, &downloads, true);
        assert_eq!(d.activity.active_uploads, 3);
        assert_eq!(d.activity.active_downloads, 2);
        assert_eq!(d.activity.total(), 5);
        assert!(d.should_inhibit);
    }

    #[test]
    fn all_paused_releases_even_when_enabled() {
        // 上传全部 Paused；下载全部 Paused（aria2 raw status= paused 映射成 Paused）。
        let uploads: Vec<TransferTask> = (0..3)
            .map(|i| upload(&format!("u{i}"), TransferStatus::Paused))
            .collect();
        let downloads: Vec<DownloadTask> = (0..4)
            .map(|i| download(&format!("d{i}"), DownloadStatus::Paused))
            .collect();
        let d = decide_sleep_inhibition(true, &uploads, &downloads, true);
        assert_eq!(d.activity.total(), 0);
        assert!(!d.should_inhibit);
    }

    #[test]
    fn all_completed_failed_canceled_or_removed_releases() {
        let uploads: Vec<TransferTask> = vec![
            upload("u1", TransferStatus::Completed),
            upload("u2", TransferStatus::Failed),
            upload("u3", TransferStatus::Canceled),
        ];
        let downloads: Vec<DownloadTask> = vec![
            download("d1", DownloadStatus::Complete),
            download("d2", DownloadStatus::Error),
            download("d3", DownloadStatus::Removed),
        ];
        let d = decide_sleep_inhibition(true, &uploads, &downloads, true);
        assert_eq!(d.activity.total(), 0);
        assert!(!d.should_inhibit);
    }

    #[test]
    fn queued_uploads_when_concurrency_is_full_still_inhibit() {
        // 上传并发上限 2：2 个 Running + 5 个 Queued（等待并发槽位）→ 队列非空，仍算活动。
        let upload_concurrency = 2usize;
        let mut uploads: Vec<TransferTask> = (0..upload_concurrency)
            .map(|i| upload(&format!("run{i}"), TransferStatus::Running))
            .collect();
        uploads.extend((0..5).map(|i| upload(&format!("queue{i}"), TransferStatus::Queued)));
        let running = uploads
            .iter()
            .filter(|t| t.status == TransferStatus::Running)
            .count();
        assert_eq!(running, upload_concurrency);
        let d = decide_sleep_inhibition(true, &uploads, &[], true);
        assert_eq!(d.activity.active_uploads, 7);
        assert!(d.should_inhibit);
        // 只剩 Queued 也算活动。
        let only_queued = vec![upload("q1", TransferStatus::Queued), upload("q2", TransferStatus::Queued)];
        let d = decide_sleep_inhibition(true, &only_queued, &[], false);
        assert_eq!(d.activity.active_uploads, 2);
        assert!(d.should_inhibit);
    }

    #[test]
    fn waiting_downloads_when_download_concurrency_is_full_still_inhibit() {
        // 下载并发已满：1 个 Active + 4 个 Waiting（aria2 已受理排队）→ 仍算活动。
        let mut downloads = vec![download("a1", DownloadStatus::Active)];
        downloads.extend((0..4).map(|i| download(&format!("w{i}"), DownloadStatus::Waiting)));
        let d = decide_sleep_inhibition(true, &[], &downloads, true);
        assert_eq!(d.activity.active_downloads, 5);
        assert!(d.should_inhibit);
        // 只有 Waiting。
        let only_waiting = vec![download("w1", DownloadStatus::Waiting)];
        let d = decide_sleep_inhibition(true, &[], &only_waiting, true);
        assert!(d.should_inhibit);
    }

    #[test]
    fn disabled_setting_never_inhibits() {
        let uploads = vec![upload("u1", TransferStatus::Running)];
        let downloads = vec![download("d1", DownloadStatus::Active)];
        let d = decide_sleep_inhibition(false, &uploads, &downloads, true);
        assert!(!d.enabled);
        assert_eq!(d.activity.total(), 2); // 仍如实统计活动数量
        assert!(!d.should_inhibit);
    }

    #[test]
    fn downloads_ignored_when_engine_not_running_but_uploads_still_count() {
        let downloads = vec![download("d1", DownloadStatus::Active), download("d2", DownloadStatus::Waiting)];
        for engine_running in [false] {
            let d = decide_sleep_inhibition(true, &[], &downloads, engine_running);
            assert_eq!(d.activity.active_downloads, 0);
            assert_eq!(d.activity.total(), 0);
            assert!(!d.should_inhibit);
        }
        // 引擎 Running 时才计入下载。
        let d = decide_sleep_inhibition(true, &[], &downloads, true);
        assert_eq!(d.activity.active_downloads, 2);
        assert!(d.should_inhibit);
        // 引擎未运行时上传仍然独立生效。
        let uploads = vec![upload("u1", TransferStatus::Running)];
        let d = decide_sleep_inhibition(true, &uploads, &downloads, false);
        assert_eq!(d.activity.active_uploads, 1);
        assert_eq!(d.activity.active_downloads, 0);
        assert!(d.should_inhibit);
    }

    #[test]
    fn describe_status_covers_each_state() {
        let none = TransferActivity::default();
        let two = TransferActivity { active_uploads: 2, active_downloads: 1 };
        assert!(describe_status(false, true, two, false, None).contains("已关闭"));
        assert_eq!(describe_status(true, true, none, false, None), "无活动传输");
        assert!(describe_status(true, false, two, false, None).contains("当前平台不支持"));
        let holding = describe_status(true, true, two, true, None);
        assert!(holding.contains("传输中已阻止系统空闲睡眠"));
        assert!(holding.contains("上传 2 个"));
        assert!(holding.contains("下载 1 个"));
        let failed = describe_status(true, true, two, false, Some("ERR_PREVENT_SLEEP:boom"));
        assert!(failed.starts_with("阻止系统睡眠失败：ERR_PREVENT_SLEEP:boom"));
        assert_eq!(describe_status(true, true, two, false, None), "正在阻止系统睡眠…");
    }

    // ---- 2. 专用管理线程 / 幂等 / RAII ----

    #[test]
    fn inhibitor_switches_on_dedicated_thread_and_is_idempotent() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);

        let snap = inhibitor.request(true, FAST_SETTLE);
        assert!(snap.alive);
        assert!(snap.inhibiting);
        assert_eq!(snap.applied, Some(true));
        assert_eq!(snap.attempts, 1);
        assert_eq!(backend.calls(), vec![(true, true)]);

        // 幂等：目标已是 applied 时不产生新的平台调用。
        let snap = inhibitor.request(true, FAST_SETTLE);
        assert_eq!(snap.attempts, 1);
        assert_eq!(backend.call_count(), 1);
        inhibitor.set_desired(true);
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(backend.call_count(), 1);

        let snap = inhibitor.request(false, FAST_SETTLE);
        assert!(!snap.inhibiting);
        assert_eq!(snap.applied, Some(false));
        assert_eq!(snap.attempts, 2);
        assert_eq!(backend.calls(), vec![(true, true), (false, true)]);

        // 重复复位同样幂等。
        let snap = inhibitor.request(false, FAST_SETTLE);
        assert_eq!(snap.attempts, 2);
        assert_eq!(backend.call_count(), 2);

        // 所有平台调用都发生在同一个专用管理线程上。
        let ids = backend.thread_ids();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], ids[1]);
        assert_ne!(ids[0], std::thread::current().id());
        assert!(backend.thread_names().iter().all(|n| n == SleepInhibitor::THREAD_NAME));

        drop(inhibitor);
        // 已复位后析构不再产生多余的平台调用。
        assert_eq!(backend.call_count(), 2);
    }

    #[test]
    fn inhibitor_drop_resets_on_same_thread() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);
        assert!(inhibitor.request(true, FAST_SETTLE).inhibiting);
        assert_eq!(backend.calls(), vec![(true, true)]);

        drop(inhibitor);
        // RAII：Drop 时在同一个管理线程上补一次复位。
        assert_eq!(backend.calls(), vec![(true, true), (false, true)]);
        let ids = backend.thread_ids();
        assert_eq!(ids[0], ids[1]);
        assert_ne!(ids[0], std::thread::current().id());
    }

    #[test]
    fn inhibitor_shutdown_releases_and_is_idempotent() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);
        assert!(inhibitor.request(true, FAST_SETTLE).inhibiting);

        inhibitor.shutdown();
        let snap = inhibitor.snapshot();
        assert!(!snap.alive);
        assert!(!snap.inhibiting);
        assert_eq!(snap.applied, Some(false));
        assert_eq!(snap.last_error, None);
        assert_eq!(backend.calls(), vec![(true, true), (false, true)]);

        inhibitor.shutdown();
        assert_eq!(backend.call_count(), 2);
        assert!(inhibitor.release_blocking(Duration::from_millis(200)));
        assert_eq!(backend.call_count(), 2);
        drop(inhibitor);
        assert_eq!(backend.call_count(), 2);
    }

    #[test]
    fn manager_thread_panic_unwinds_and_resets_on_same_thread() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);
        assert!(inhibitor.request(true, FAST_SETTLE).inhibiting);

        // 下一次 apply（复位）在管理线程内 panic → unwind 时 RAII 守卫补一次复位。
        backend.panic_next();
        let snap = inhibitor.request(false, FAST_SETTLE);
        assert!(!snap.alive, "管理线程应已退出");
        assert!(!snap.inhibiting);
        assert_eq!(snap.applied, Some(false));
        let err = snap.last_error.clone().expect("意外退出应有可观测错误");
        assert!(err.contains("ERR_PREVENT_SLEEP"));
        assert!(err.contains("意外退出"));

        // 调用顺序：inhibit 成功、复位 panic、unwind 中复位成功 —— 都在同一管理线程。
        let calls = backend.calls();
        assert_eq!(calls, vec![(true, true), (false, false), (false, true)]);
        let ids = backend.thread_ids();
        assert!(ids.iter().all(|id| *id == ids[0]));
        assert_ne!(ids[0], std::thread::current().id());

        // 线程已退出后 request 不再无限等待。
        let snap = inhibitor.request(true, Duration::from_millis(200));
        assert!(!snap.alive);
        assert!(!snap.inhibiting);
        // 线程已死但平台已释放：release_blocking 返回 true。
        assert!(inhibitor.release_blocking(Duration::from_millis(200)));
    }

    // ---- 3. 控制器：状态发布 / 退出复位 / 重试 / 开关 ----

    #[test]
    fn controller_follows_task_state_transitions() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);
        let controller = fake_controller(true, &inhibitor);

        // 初始：无活动传输，不阻止。
        let s0 = controller.status();
        assert!(s0.enabled);
        assert!(!s0.inhibiting);
        assert_eq!(s0.active_total, 0);
        assert_eq!(s0.reason, "无活动传输");
        assert_eq!(backend.call_count(), 0, "无活动时不应调用平台 API");

        // 上传入队 → 阻止。
        let s = controller.reconcile(&[upload("u1", TransferStatus::Queued)], &[], true);
        assert!(s.desired);
        assert!(s.inhibiting);
        assert_eq!(s.active_uploads, 1);
        assert_eq!(s.active_total, 1);
        assert!(s.reason.contains("传输中已阻止系统空闲睡眠"));
        assert_eq!(backend.calls(), vec![(true, true)]);
        let first_updated = s.updated_at_ms;

        // 同一状态重复 reconcile：幂等，不新增平台调用，不刷新 updated_at_ms。
        let again = controller.reconcile(&[upload("u1", TransferStatus::Queued)], &[], true);
        assert_eq!(again.updated_at_ms, first_updated);
        assert_eq!(backend.call_count(), 1);

        // 下载 Active 也计入（引擎 Running）。
        let s = controller.reconcile(&[], &[download("d1", DownloadStatus::Active)], true);
        assert!(s.inhibiting);
        assert_eq!(s.active_downloads, 1);
        assert_eq!(backend.call_count(), 1, "已在阻止中，不重复调用平台 API");

        // 全部暂停（aria2 paused）→ 恢复。
        let s = controller.reconcile(&[], &[download("d1", DownloadStatus::Paused)], true);
        assert!(!s.desired);
        assert!(!s.inhibiting);
        assert_eq!(s.active_total, 0);
        assert_eq!(s.reason, "无活动传输");
        assert_eq!(backend.calls(), vec![(true, true), (false, true)]);

        // 完成/失败/取消 → 保持不阻止（幂等）。
        let uploads = vec![upload("u1", TransferStatus::Completed), upload("u2", TransferStatus::Failed), upload("u3", TransferStatus::Canceled)];
        let downloads = vec![download("d1", DownloadStatus::Complete), download("d2", DownloadStatus::Error), download("d3", DownloadStatus::Removed)];
        let s = controller.reconcile(&uploads, &downloads, true);
        assert!(!s.inhibiting);
        assert_eq!(backend.call_count(), 2);

        drop(controller);
        drop(inhibitor);
        assert_eq!(backend.call_count(), 2);
    }

    #[test]
    fn controller_drop_releases_active_inhibit() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);
        let controller = fake_controller(true, &inhibitor);
        assert!(controller.reconcile(&[upload("u1", TransferStatus::Running)], &[], true).inhibiting);

        drop(controller);
        assert_eq!(backend.calls(), vec![(true, true), (false, true)]);
        drop(inhibitor);
        assert_eq!(backend.call_count(), 2);
    }

    #[test]
    fn controller_release_blocking_forces_reset_even_when_enabled_and_active() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);
        let controller = fake_controller(true, &inhibitor);
        let s = controller.reconcile(
            &[upload("u1", TransferStatus::Running), upload("u2", TransferStatus::Queued)],
            &[download("d1", DownloadStatus::Active)],
            true,
        );
        assert!(s.inhibiting);
        assert_eq!(s.active_total, 3);

        // 退出路径：即使开关仍开、任务仍活动，也无条件复位并等待落定。
        assert!(controller.release_blocking(Duration::from_secs(1)));
        assert_eq!(backend.calls(), vec![(true, true), (false, true)]);
        let snap = inhibitor.snapshot();
        assert!(!snap.inhibiting);
        assert_eq!(snap.applied, Some(false));
        assert!(!snap.desired);

        let s = controller.status();
        assert!(!s.desired);
        assert!(!s.inhibiting);
        assert_eq!(s.active_total, 0);
        assert_eq!(s.reason, "无活动传输");
        // 幂等。
        assert!(controller.release_blocking(Duration::from_secs(1)));
        assert_eq!(backend.call_count(), 2);
    }

    #[test]
    fn controller_retries_failed_inhibit_then_succeeds() {
        let backend = FakeBackend::new();
        backend.fail_next();
        let inhibitor = fake_inhibitor(&backend);
        let controller = fake_controller(true, &inhibitor);

        // 第一次平台调用失败：不伪装成已阻止，错误可见。
        let s = controller.reconcile(&[upload("u1", TransferStatus::Running)], &[], true);
        assert!(s.desired);
        assert!(!s.inhibiting);
        assert_eq!(s.active_total, 1);
        let err = s.last_error.clone().expect("应记录平台错误");
        assert!(err.starts_with("ERR_PREVENT_SLEEP"));
        assert!(s.reason.contains("阻止系统睡眠失败"));
        assert_eq!(backend.calls(), vec![(true, false)]);

        // 管理线程按 retry_interval 自动重试并成功（不依赖前端轮询）。
        assert!(wait_until(Duration::from_secs(2), || inhibitor.snapshot().inhibiting));
        let s = controller.reconcile(&[upload("u1", TransferStatus::Running)], &[], true);
        assert!(s.inhibiting);
        assert_eq!(s.last_error, None);
        assert!(s.reason.contains("传输中已阻止系统空闲睡眠"));
        assert_eq!(backend.calls(), vec![(true, false), (true, true)]);
    }

    #[test]
    fn controller_disabled_setting_releases_even_with_active_tasks() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);
        let controller = fake_controller(true, &inhibitor);
        let active = vec![upload("u1", TransferStatus::Running)];

        assert!(controller.reconcile(&active, &[], true).inhibiting);
        controller.set_enabled(false);
        let s = controller.reconcile(&active, &[], true);
        assert!(!s.enabled);
        assert!(!s.desired);
        assert!(!s.inhibiting);
        assert_eq!(s.active_total, 1);
        assert!(s.reason.contains("已关闭"));
        assert_eq!(backend.calls(), vec![(true, true), (false, true)]);

        // 重新开启后立刻恢复阻止。
        controller.set_enabled(true);
        let s = controller.reconcile(&active, &[], true);
        assert!(s.inhibiting);
        assert_eq!(backend.calls(), vec![(true, true), (false, true), (true, true)]);
    }

    #[test]
    fn noop_backend_reports_unsupported_and_never_claims_inhibiting() {
        let inhibitor = SleepInhibitor::new(NoopPowerBackend::default(), FAST_RETRY);
        let controller = fake_controller(true, &inhibitor);
        let s = controller.reconcile(&[upload("u1", TransferStatus::Running)], &[], true);
        assert!(s.desired);
        assert!(!s.supported);
        assert!(!s.inhibiting);
        assert_eq!(s.platform, "noop");
        assert!(s.reason.contains("当前平台不支持"));
        assert!(controller.release_blocking(Duration::from_millis(500)));
        assert!(!controller.status().inhibiting);
        assert!(!controller.status().desired);
    }

    #[test]
    fn concurrent_reconcile_calls_are_serialized_and_consistent() {
        let backend = FakeBackend::new();
        let inhibitor = fake_inhibitor(&backend);
        let controller = fake_controller(true, &inhibitor);
        let mut handles = Vec::new();
        for t in 0..4 {
            let c = controller.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..40 {
                    let active = (i + t) % 2 == 0;
                    let status = if active { TransferStatus::Running } else { TransferStatus::Paused };
                    let dl_status = if active { DownloadStatus::Waiting } else { DownloadStatus::Paused };
                    let s = c.reconcile(&[upload("u", status)], &[download("d", dl_status)], true);
                    assert_eq!(s.inhibiting, active);
                    assert_eq!(s.active_total, if active { 2 } else { 0 });
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        // 收尾到“全部暂停”，确认最终不阻止且所有平台调用都在管理线程上。
        let s = controller.reconcile(&[], &[], true);
        assert!(!s.inhibiting);
        let ids = backend.thread_ids();
        assert!(ids.len() >= 2);
        assert!(ids.iter().all(|id| *id == ids[0]));
        assert_ne!(ids[0], std::thread::current().id());
        controller.release_blocking(Duration::from_secs(1));
        drop(controller);
        drop(inhibitor);
    }

    // ---- 4. 设置持久化 ----

    #[test]
    fn settings_prevent_sleep_defaults_true_and_roundtrips() {
        use crate::settings::{load_settings_with_status, save_settings, PersistedSettings};

        let mut settings = PersistedSettings::default();
        assert!(settings.prevent_sleep, "默认应开启「传输时阻止休眠」");

        let name = format!("pannext-f21-settings-{}-{}", std::process::id(), now_ms());
        let base = std::env::temp_dir();
        // 与仓库既有测试一致：受控环境若禁止在系统临时目录建目录，则回退到当前目录（测试结束清理）。
        let dir = match std::fs::create_dir_all(base.join(&name)) {
            Ok(()) => base.join(&name),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                let fb = std::env::current_dir().unwrap().join(name);
                std::fs::create_dir_all(&fb).unwrap();
                fb
            }
            Err(e) => panic!("create test dir: {e}"),
        };
        let path = dir.join("settings.json");

        settings.prevent_sleep = false;
        save_settings(&path, &settings).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"preventSleep\": false"), "JSON 字段应为 preventSleep: {raw}");
        let (loaded, corrupt) = load_settings_with_status(&path);
        assert!(!corrupt);
        assert!(!loaded.prevent_sleep);

        // 旧版 settings.json 没有该字段 → 默认开启。
        std::fs::write(
            &path,
            r#"{"type":"personal_new","downloadConcurrency":4,"uploadConcurrency":2}"#,
        )
        .unwrap();
        let (legacy, corrupt) = load_settings_with_status(&path);
        assert!(!corrupt);
        assert!(legacy.prevent_sleep, "旧配置缺省时应默认开启");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---- 5. Windows 真实 API（只影响本测试线程；设置后立即同线程复位） ----

    #[cfg(windows)]
    #[test]
    fn windows_real_api_set_and_reset_on_own_thread() {
        use windows_sys::Win32::System::Power::{
            SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
        };
        let joined = std::thread::Builder::new()
            .name("f21-real-api-probe".to_string())
            .spawn(|| {
                // 只在本线程上请求，并立即在同一线程复位；线程随后退出。
                let set = unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
                assert_ne!(set, 0, "SetThreadExecutionState(ES_CONTINUOUS|ES_SYSTEM_REQUIRED) 失败");
                let reset = unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                assert_ne!(reset, 0, "SetThreadExecutionState(ES_CONTINUOUS) 复位失败");
            })
            .unwrap();
        assert!(joined.join().is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn windows_backend_roundtrip_via_dedicated_thread_is_released() {
        let inhibitor = SleepInhibitor::new(
            WindowsPowerBackend,
            Duration::from_millis(50),
        );
        assert!(inhibitor.supported());
        assert_eq!(inhibitor.platform(), "windows");

        let snap = inhibitor.request(true, Duration::from_secs(2));
        assert!(snap.alive);
        assert!(snap.inhibiting, "真实 Windows 后端应成功进入阻止状态");
        assert_eq!(snap.last_error, None);

        let snap = inhibitor.request(false, Duration::from_secs(2));
        assert!(!snap.inhibiting);
        assert_eq!(snap.applied, Some(false));
        assert_eq!(snap.last_error, None);

        // 再次进入阻止后直接 shutdown：管理线程在同线程复位并退出。
        assert!(inhibitor.request(true, Duration::from_secs(2)).inhibiting);
        inhibitor.shutdown();
        let snap = inhibitor.snapshot();
        assert!(!snap.alive);
        assert!(!snap.inhibiting);
        assert_eq!(snap.applied, Some(false));
        assert!(inhibitor.release_blocking(Duration::from_millis(500)));
    }
}
