use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};
use tauri::AppHandle;
use zeroize::Zeroize;

use crate::aria2::Aria2Manager;
use crate::features::float_window::{FloatWindowController, FloatWindowState};
use crate::credential::{
    delete_credential_at, load_credential_from, save_credential_to, StoredCredential, CREDENTIAL_FILENAME,
};
use crate::features::notifications::NotificationService;
use crate::features::prevent_sleep::{PreventSleepController, PreventSleepStatus};
use crate::features::queue_store::{QueueLoadReport, QueueStore, QUEUE_FILE_NAME};
use crate::login::LoginManager;
use crate::path_utils::validate_dir_common;
use crate::protocol::client::{CmccClient, HttpClients, SessionData};
use crate::protocol::sign::{auth_account, auth_expiry_ms};
use crate::settings::{load_settings_with_status, save_settings, PersistedSettings};
use crate::transfer::UploadManager;
use crate::types::{AppStatus, DownloadEngineState, TransferSettings};

pub struct AppState {
    pub app_data_dir: PathBuf,
    pub settings_path: PathBuf,
    pub credential_path: PathBuf,
    pub settings: Mutex<PersistedSettings>,
    /// settings.json 损坏并已备份回默认时置 true，供 get_security_info 大声告警。
    pub settings_corrupt_recovered: bool,
    pub client: parking_lot::RwLock<CmccClient>,
    pub http: Arc<HttpClients>,
    pub login: Arc<LoginManager>,
    pub uploads: Arc<UploadManager>,
    pub aria2: Arc<Aria2Manager>,
    pub notifications: Arc<NotificationService>,
    /// F21：传输期间阻止系统空闲休眠。
    pub prevent_sleep: Arc<PreventSleepController>,
    pub float_window: FloatWindowController,
    pub queue_store: Arc<QueueStore>,
    pub queue_load_report: QueueLoadReport,
}

impl AppState {
    pub fn init(app_data_dir: PathBuf) -> Arc<Self> {
        Self::init_inner(app_data_dir, false)
    }

    /// F16：附着模式下的只读/非队列客户端状态。
    ///
    /// 仍从同一数据目录读取设置与 DPAPI 会话，供 get_status/list_dir 等本进程能力使用；
    /// 但不打开队列文件、不恢复任务、不接入 QueueStore，也不覆盖归一化后的 settings.json。
    /// 唯一写者始终是持有命名管道的桌面 GUI 进程。
    pub fn init_client_only(app_data_dir: PathBuf) -> Arc<Self> {
        Self::init_inner(app_data_dir, true)
    }

    fn init_inner(app_data_dir: PathBuf, client_only: bool) -> Arc<Self> {
        if !client_only {
            std::fs::create_dir_all(&app_data_dir).ok();
        }
        let settings_path = app_data_dir.join("settings.json");
        let credential_path = app_data_dir.join(CREDENTIAL_FILENAME);
        let (mut persisted, settings_corrupt_recovered) = load_settings_with_status(&settings_path);
        let vd = validate_dir_common(&persisted.default_download_dir);
        if vd.valid {
            persisted.default_download_dir = vd.normalized_path;
        }
        persisted.normalize();
        if !client_only {
            let _ = save_settings(&settings_path, &persisted);
        }

        let http = Arc::new(HttpClients::new());
        let mut session = SessionData {
            domain_type: persisted.domain_type.clone(),
            cloud_id: persisted.cloud_id.clone(),
            client_type: persisted.client_type.clone(),
            link_id: persisted.link_id.clone(),
            provider_root: persisted.provider_root.clone(),
            username: persisted.last_account.clone(),
            ..SessionData::default()
        };
        if let Ok(Some(cred)) = load_credential_from(&app_data_dir) {
            session.authorization = cred.authorization;
            session.mail_cookies = cred.mail_cookies;
            session.user_domain_id = cred.user_domain_id;
            session.account = if !cred.account.is_empty() { cred.account } else { auth_account(&session.authorization) };
        }
        if session.account.is_empty() && !session.authorization.is_empty() {
            session.account = auth_account(&session.authorization);
        }

        let client = CmccClient::new(session, http.clone());
        let login = Arc::new(LoginManager::new(client.clone()));
        let uploads = UploadManager::new(client.clone(), persisted.transfer_settings());
        let aria2 = Arc::new(Aria2Manager::new());
        let prevent_sleep = PreventSleepController::new(persisted.prevent_sleep);
        // F02：打开队列持久化存储（损坏/版本问题存储层自行备份并重建）。
        let (queue_store, queue_load_report) = if client_only {
            QueueStore::detached()
        } else {
            QueueStore::open(app_data_dir.join(QUEUE_FILE_NAME))
        };
        if !client_only {
            uploads.attach_queue_store(queue_store.clone());
            uploads.restore_from_queue_store();
            aria2.attach_queue_store(queue_store.clone());
        }
        let aria2_weak = Arc::downgrade(&aria2);
        let float_window = FloatWindowController::new(persisted.float_widget_enabled);
        // 后台预热 aria2 时通过全局弱引用注册（AppState 在 install_app 中触发 start）

        let state = Arc::new(Self {
            app_data_dir,
            settings_path,
            credential_path,
            settings: Mutex::new(persisted),
            settings_corrupt_recovered,
            client: RwLock::new(client),
            http,
            login,
            uploads,
            aria2,
            notifications: Arc::new(NotificationService::new()),
            prevent_sleep,
            float_window,
            queue_store,
            queue_load_report,
        });
        let _ = aria2_weak;
        state
    }

    pub fn install_app(self: &Arc<Self>, app: &AppHandle) {
        self.login.attach_app(app.clone());
        self.uploads.attach_app(app.clone());
        self.aria2.attach_app(app.clone(), self.client());
        // F18：悬浮窗控制器绑定应用句柄；窗口本身由 restore_float_on_startup / float_set_enabled 按偏好创建。
        self.float_window.attach_app(app.clone());
        self.login.set_on_success({
            let weak = Arc::downgrade(self);
            Arc::new(move |client: CmccClient| {
                let st = weak.upgrade().ok_or_else(|| "应用状态已释放".to_string())?;
                st.install_client(client)
            })
        });
        self.login.set_base_client(self.client());
        // F02：后台兜底刷盘（被节流的进度脏区）——需在 aria2 启动前挂好，保证队列恢复后的状态能落盘。
        self.queue_store.spawn_flush_task();
        self.uploads.spawn_scheduler();
        self.prevent_sleep.attach_app(app.clone());

        // 预热 aria2（不阻塞 setup，失败仅更新引擎状态，不影响文件浏览）
        let aria2 = self.aria2.clone();
        let ts = self.settings.lock().transfer_settings();
        tauri::async_runtime::spawn(async move {
            let _ = aria2.start(&ts).await;
        });

        // 启动后台会话校验与任务栏进度刷新
        let weak = Arc::downgrade(self);
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(st) = weak.upgrade() {
                if st.client().is_logged_in() {
                    let _ = st.client().refresh_session_flow().await;
                }
            }
            let mut taskbar_tracker =
                crate::features::taskbar_progress::TaskbarProgressTracker::default();
            let mut last_taskbar: Option<crate::features::taskbar_progress::TaskbarStatus> = None;
            let mut last_tooltip: Option<String> = None;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let Some(st) = weak.upgrade() else { break };
                refresh_background_status(
                    &st,
                    &app2,
                    &mut taskbar_tracker,
                    &mut last_taskbar,
                    &mut last_tooltip,
                );
                // F21：每秒按真实任务/引擎状态对账一次（UI 未打开也生效）。
                st.sync_prevent_sleep();
            }
        });
    }

    pub fn client(&self) -> CmccClient {
        self.client.read().clone()
    }

    pub fn transfer_settings(&self) -> TransferSettings {
        self.settings.lock().transfer_settings()
    }

    pub fn persist_settings(&self) -> Result<(), String> {
        save_settings(&self.settings_path, &self.settings.lock())
    }

    pub fn install_client(&self, new_client: CmccClient) -> Result<(), String> {
        {
            let d = new_client.data.read();
            let cred = StoredCredential {
                authorization: d.authorization.clone(),
                mail_cookies: d.mail_cookies.clone(),
                user_domain_id: d.user_domain_id.clone(),
                account: d.account.clone(),
            };
            save_credential_to(&self.app_data_dir, &cred)?;
        }
        {
            let d = new_client.data.read();
            let mut s = self.settings.lock();
            s.domain_type = d.domain_type.clone();
            s.cloud_id = d.cloud_id.clone();
            s.link_id = d.link_id.clone();
            s.client_type = d.client_type.clone();
            s.provider_root = d.provider_root.clone();
            s.last_account = d.account.clone();
        }
        self.persist_settings()?;
        *self.client.write() = new_client.clone();
        self.uploads.set_client(new_client.clone());
        self.aria2.set_cloud_client(new_client.clone());
        self.login.set_base_client(new_client);
        Ok(())
    }

    pub fn save_domain_settings_only(&self) {
        {
            let cur_client = self.client();
            let d = cur_client.data.read();
            let mut s = self.settings.lock();
            s.domain_type = d.domain_type.clone();
            s.cloud_id = d.cloud_id.clone();
            s.link_id = d.link_id.clone();
            s.client_type = d.client_type.clone();
            s.provider_root = d.provider_root.clone();
        }
        let _ = self.persist_settings();
    }

    pub fn status(&self) -> AppStatus {
        build_app_status(&self.client())
    }

    pub async fn logout_all(&self) -> Result<(), String> {
        self.login.cancel_current();
        // 登出开始时立即终止在途上传，避免凭据失效后的请求继续在途。
        for (_, ctrl) in self.uploads.controls_snapshot() {
            ctrl.cancel_all();
        }
        let login_app_opt = { let guard = self.login.app.lock(); guard.clone() };
        if let Some(app) = login_app_opt {
            let app2 = app.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let _ = app.run_on_main_thread(move || {
                    if let Some(w) = tauri::Manager::get_webview_window(&app2, "login") {
                        let _ = w.close();
                    }
                });
            }).await;
        }
        {
            let cur_client = self.client();
            let mut d = cur_client.data.write();
            d.authorization.zeroize();
            d.mail_cookies.zeroize();
            d.authorization.clear();
            d.mail_cookies.clear();
            d.user_domain_id.clear();
            d.personal_host.clear();
            d.family_host.clear();
            d.group_host.clear();
            d.invalidate_dir_cache();
            d.quota_cache = None;
            d.clear_share_session();
        }
        delete_credential_at(&self.app_data_dir)?;
        self.settings.lock().last_account.clear();
        self.persist_settings()?;
        let fresh = self.client().fresh_with_http(SessionData::default());
        *self.client.write() = fresh.clone();
        self.uploads.set_client(fresh.clone());
        self.aria2.set_cloud_client(fresh);
        Ok(())
    }

    /// F18：启动时按持久化偏好恢复悬浮窗。失败时回退偏好为 false 并落盘，
    /// 错误保留在 `float_window.state().last_error` 供主窗口查询显示；不影响主窗口启动。
    pub fn restore_float_on_startup(&self) {
        if !self.settings.lock().float_widget_enabled {
            return;
        }
        if self.float_window.enable().is_err() {
            self.settings.lock().float_widget_enabled = false;
            let _ = self.persist_settings();
        }
    }

    /// F18：开启/关闭桌面悬浮窗并持久化偏好。
    /// - 开启：按窗口配置新建或复用已有窗口；创建失败回退偏好为 false 并返回 `ERR_FLOAT_*`。
    /// - 关闭：仅销毁 `float` 窗口，绝不隐藏/退出主窗口（主窗口关闭到托盘由 lib.rs 的 WindowEvent 单独处理）。
    pub fn set_float_widget_enabled(&self, enabled: bool) -> Result<FloatWindowState, String> {
        if enabled {
            let result = self.float_window.enable();
            let effective = result.is_ok();
            self.settings.lock().float_widget_enabled = effective;
            if let Err(e) = self.persist_settings() {
                return Err(format!("ERR_FLOAT_SETTINGS:悬浮窗状态已变更，但保存偏好失败：{e}"));
            }
            result
        } else {
            self.float_window.disable();
            self.settings.lock().float_widget_enabled = false;
            self.persist_settings()
                .map_err(|e| format!("ERR_FLOAT_SETTINGS:悬浮窗已关闭，但保存偏好失败：{e}"))?;
            Ok(self.float_window.state())
        }
    }

    /// 当前持久化的悬浮窗开启偏好。
    pub fn float_widget_enabled(&self) -> bool {
        self.settings.lock().float_widget_enabled
    }

    pub fn update_transfer_settings(&self, ts: TransferSettings) -> Result<TransferSettings, String> {
        let merged = crate::settings::merge_transfer_settings(&self.settings.lock(), &ts)?;
        {
            *self.settings.lock() = merged.clone();
        }
        self.persist_settings()?;
        let effective = merged.transfer_settings();
        self.uploads.update_settings(&effective);
        Ok(effective)
    }

    /// F21：按当前真实任务与引擎状态立即对账一次，返回最新可观测状态（只读查询命令复用）。
    pub fn sync_prevent_sleep(&self) -> PreventSleepStatus {
        let uploads = self.uploads.list();
        let downloads = self.aria2.tasks.lock().clone();
        let engine_running = self.aria2.get_status().state == DownloadEngineState::Running;
        self.prevent_sleep.reconcile(&uploads, &downloads, engine_running)
    }

    /// F21：当前生效的「传输时阻止休眠」开关值。
    pub fn prevent_sleep_enabled(&self) -> bool {
        self.prevent_sleep.enabled()
    }

    /// F21：持久化开关（写盘失败回滚内存值并返回 ERR_），随后立即对账一次。
    pub fn set_prevent_sleep_enabled(&self, enabled: bool) -> Result<PreventSleepStatus, String> {
        {
            let mut s = self.settings.lock();
            let previous = s.prevent_sleep;
            s.prevent_sleep = enabled;
            if let Err(err) = save_settings(&self.settings_path, &s) {
                s.prevent_sleep = previous;
                return Err(err);
            }
        }
        self.prevent_sleep.set_enabled(enabled);
        Ok(self.sync_prevent_sleep())
    }
}

pub fn build_app_status(client: &CmccClient) -> AppStatus {
    let d = client.data.read();
    let account = if d.account.is_empty() && !d.authorization.is_empty() {
        auth_account(&d.authorization)
    } else {
        d.account.clone()
    };
    AppStatus {
        logged_in: !d.authorization.is_empty(),
        account_masked: mask_account(&account),
        account,
        domain_type: d.domain_type.clone(),
        client_type: if d.client_type == "pc" { "pc".into() } else { "web".into() },
        cloud_id: d.cloud_id.clone(),
        has_mail_cookies: !d.mail_cookies.is_empty(),
        personal_host: d.personal_host.clone(),
        auth_expires_at_ms: if d.authorization.is_empty() { None } else { auth_expiry_ms(&d.authorization) },
        quota: d.quota_cache.clone(),
    }
}

pub fn mask_account(acct: &str) -> String {
    if acct.is_empty() { return String::new(); }
    let chars: Vec<char> = acct.chars().collect();
    if acct.contains('@') {
        if let Some((local, domain)) = acct.split_once('@') {
            let head: String = local.chars().take(2).collect();
            return format!("{head}***@{domain}");
        }
    }
    if chars.len() >= 11 && chars.iter().all(|c| c.is_ascii_digit()) {
        let first: String = chars[..3].iter().collect();
        let last: String = chars[chars.len() - 4..].iter().collect();
        return format!("{first}****{last}");
    }
    if chars.len() >= 7 {
        let first: String = chars[..3].iter().collect();
        let last: String = chars[chars.len() - 2..].iter().collect();
        return format!("{first}****{last}");
    }
    "****".into()
}

/// 每秒刷新一次后台状态：任务完成通知、任务栏进度、托盘 tooltip。
///
/// 通知与进度失败都只记录日志，不允许影响传输任务与轮询本身。
fn refresh_background_status(
    st: &AppState,
    app: &AppHandle,
    taskbar_tracker: &mut crate::features::taskbar_progress::TaskbarProgressTracker,
    last_taskbar: &mut Option<crate::features::taskbar_progress::TaskbarStatus>,
    last_tooltip: &mut Option<String>,
) {
    use crate::features::taskbar_progress::{
        apply_taskbar_status, apply_tray_tooltip, tray_tooltip,
    };
    use tauri::Manager;

    let uploads = st.uploads.list();
    let downloads = st.aria2.tasks.lock().clone();
    let now_ms = crate::protocol::now_ms();
    let enabled = st.settings.lock().notify_on_complete;

    // 1) 上传/下载进入完成/失败终态：纯状态机合并 + 节流后发送系统通知。
    st.notifications.tick(app, &uploads, &downloads, enabled, now_ms);

    // 2) 任务栏进度：上传+下载按总字节合并，仅在状态变化时调用（避免每秒刷 API）。
    let status = taskbar_tracker.update(&uploads, &downloads, now_ms);
    if *last_taskbar != Some(status) {
        if let Some(win) = app.get_webview_window("main") {
            apply_taskbar_status(&win, status);
        }
        *last_taskbar = Some(status);
    }

    // 3) 托盘 tooltip：空闲时恢复基础文案，活动/暂停时补充数量与总进度。
    let tip = tray_tooltip(status, &uploads, &downloads);
    if last_tooltip.as_deref() != Some(tip.as_str()) {
        apply_tray_tooltip(app, &tip);
        *last_tooltip = Some(tip);
    }
}
