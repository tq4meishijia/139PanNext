use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};
use tauri::AppHandle;

use crate::accounts::{self, AccountCredential, AccountOverrides, AccountSummary};
use crate::aria2::Aria2Manager;
use crate::features::float_window::{FloatWindowController, FloatWindowState};
use crate::credential::{delete_credential_at, CREDENTIAL_FILENAME};
use crate::protocol::{QUOTA_URL, ROUTE_URL};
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
    /// F07：多账号操作（登录安装/切换/移除/登出）串行化闸门。
    account_gate: Mutex<()>,
    /// F07：当前生效账号的稳定本地 key；未登录时为空串。
    account_key: RwLock<String>,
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
        // F07：先把旧版单账号 credential.bin 平滑迁移进多账号存储，再按索引 current 装载该账号的会话覆盖。
        let legacy_overrides = AccountOverrides {
            domain_type: persisted.domain_type.clone(),
            cloud_id: persisted.cloud_id.clone(),
            link_id: persisted.link_id.clone(),
            client_type: persisted.client_type.clone(),
            provider_root: persisted.provider_root.clone(),
        }
        .normalized();
        let mut current_key = match accounts::migrate_legacy_credential(&app_data_dir, &legacy_overrides) {
            Ok(cur) => cur,
            Err(e) => {
                // 旧文件损坏或无法解密：保留原文件、不阻断启动；退回读取已有多账号索引。
                eprintln!("[accounts] {e}");
                accounts::current_account_key(&app_data_dir).ok().flatten()
            }
        };
        if let Some(key) = current_key.clone() {
            let loaded = accounts::load_account(&app_data_dir, &key);
            match loaded {
                Ok(Some(cred)) if cred.has_authorization() => {
                    let o = cred.overrides().normalized();
                    session.authorization = cred.authorization.clone();
                    session.mail_cookies = cred.mail_cookies.clone();
                    session.user_domain_id = cred.user_domain_id.clone();
                    session.account = if !cred.account.trim().is_empty() {
                        cred.account.trim().to_string()
                    } else {
                        auth_account(&session.authorization)
                    };
                    session.domain_type = o.domain_type;
                    session.cloud_id = o.cloud_id;
                    session.link_id = o.link_id;
                    session.client_type = o.client_type;
                    session.provider_root = o.provider_root;
                }
                _ => {
                    // 当前账号文件缺失/损坏：索引退回未登录，避免半截会话生效。
                    let _ = accounts::set_current_account(&app_data_dir, None);
                    current_key = None;
                }
            }
        }
        if session.account.is_empty() && !session.authorization.is_empty() {
            session.account = auth_account(&session.authorization);
        }
        let initial_account_key = current_key.unwrap_or_default();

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
            account_gate: Mutex::new(()),
            account_key: RwLock::new(initial_account_key),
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

    /// F07：安装登录流程验证通过的新会话（新增账号，或重新登录/刷新已有账号）。
    /// 若会替换掉当前正在使用的另一个账号且仍有未完成任务，直接拒绝，避免任务凭据串号。
    pub fn install_client(&self, new_client: CmccClient) -> Result<(), String> {
        let _gate = self.account_gate.lock();
        let cred = {
            let d = new_client.data.read();
            AccountCredential {
                authorization: d.authorization.clone(),
                mail_cookies: d.mail_cookies.clone(),
                user_domain_id: d.user_domain_id.clone(),
                account: d.account.clone(),
                domain_type: d.domain_type.clone(),
                cloud_id: d.cloud_id.clone(),
                link_id: d.link_id.clone(),
                client_type: d.client_type.clone(),
                provider_root: d.provider_root.clone(),
            }
        };
        if cred.effective_account().is_empty() || !cred.has_authorization() {
            return Err("ERR_ACCOUNT_EMPTY:登录结果缺少授权或账号标识，未保存".into());
        }
        let new_key = accounts::account_key_for(&cred.effective_account());
        let switching = match self.current_account_key() {
            Some(cur) => cur != new_key,
            None => self.client().is_logged_in(),
        };
        if switching {
            self.ensure_no_blocking_tasks("切换或添加其他账号")?;
        }
        let stored_key = accounts::store_account(&self.app_data_dir, &cred, true)?;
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
        // F07：登录候选客户端由旧客户端派生，会继承上一账号已发现的路由/额度缓存地址；
        // 新增或切换账号时一律复位为默认常量，避免把 A 账号的域路由带到 B 账号。
        *new_client.route_url.write() = ROUTE_URL.to_string();
        *new_client.quota_url.write() = QUOTA_URL.to_string();
        self.apply_active_client(new_client, &stored_key);
        Ok(())
    }

    /// 把“已验证的活动客户端”原子地同步到所有使用凭据的组件，并记录其账号 key/基线。
    fn apply_active_client(&self, client: CmccClient, key: &str) {
        *self.account_key.write() = key.to_string();
        *self.client.write() = client.clone();
        self.uploads.set_account_key(key.to_string());
        self.uploads.set_client(client.clone());
        self.aria2.set_account_key(key.to_string());
        self.aria2.set_cloud_client(client.clone());
        self.login.set_base_client(client);
    }

    /// F07：当前生效账号的稳定本地 key；未登录时为 None。
    pub fn current_account_key(&self) -> Option<String> {
        let k = self.account_key.read().clone();
        if k.is_empty() { None } else { Some(k) }
    }

    pub fn list_accounts(&self) -> Vec<AccountSummary> {
        accounts::list_accounts(&self.app_data_dir).unwrap_or_default()
    }

    /// F07 队列安全边界：带归属账号 key 的下载任务只能在原账号下继续（暂停恢复/失败重试）。
    pub fn ensure_download_account(&self, gid: &str) -> Result<(), String> {
        if let Some(meta) = self.aria2.meta_of(gid) {
            if !meta.account_key.is_empty() && Some(meta.account_key.as_str()) != self.current_account_key().as_deref() {
                return Err("ERR_ACCOUNT_MISMATCH:该下载任务属于另一个已保存账号，不能在当前账号下继续；请先切换到原账号".into());
            }
        }
        Ok(())
    }

    /// 会阻止账号切换的未完成/待清理任务计数：(上传, 下载)。
    ///
    /// 保守策略（F07，不做按账号队列隔离）：
    /// - 上传：只要存在不是 `Completed` 的记录就阻止（Queued/Running/Paused/Failed/Canceled）；
    ///   Failed/Canceled 仍可被“重试”复用原任务，所以必须由用户先清空记录；
    /// - 下载：内存任务中状态为 Active/Waiting/Paused 的阻止切换（已暂停也阻止）。
    pub fn blocking_transfer_counts(&self) -> (usize, usize) {
        let uploads = self
            .uploads
            .list()
            .into_iter()
            .filter(|t| t.status != crate::types::TransferStatus::Completed)
            .count();
        let downloads = self
            .aria2
            .tasks
            .lock()
            .iter()
            .filter(|t| {
                matches!(
                    t.status,
                    crate::types::DownloadStatus::Active
                        | crate::types::DownloadStatus::Waiting
                        | crate::types::DownloadStatus::Paused
                )
            })
            .count();
        (uploads, downloads)
    }

    fn ensure_no_blocking_tasks(&self, action: &str) -> Result<(), String> {
        let (u, d) = self.blocking_transfer_counts();
        if u == 0 && d == 0 {
            return Ok(());
        }
        let mut parts: Vec<String> = Vec::new();
        if u > 0 {
            parts.push(format!("{u} 个未完成的上传任务（含已暂停/失败/取消待清理）"));
        }
        if d > 0 {
            parts.push(format!("{d} 个未完成的下载任务（含已暂停）"));
        }
        Err(format!(
            "ERR_ACCOUNT_TASKS_ACTIVE:无法{action}：当前仍有 {}。为避免把该账号的任务用另一个账号的凭据继续，请先在传输列表中等待任务完成，或取消并移除任务、清空已完成/失败记录后再试。",
            parts.join("、")
        ))
    }

    /// 会话刷新（refresh_token 轮换）后把最新密文写回当前账号自己的文件；绝不落回旧单账号文件。
    pub fn persist_client_to_current_account(&self, client: &CmccClient) -> Result<String, String> {
        let cred = {
            let d = client.data.read();
            AccountCredential {
                authorization: d.authorization.clone(),
                mail_cookies: d.mail_cookies.clone(),
                user_domain_id: d.user_domain_id.clone(),
                account: if d.account.trim().is_empty() { auth_account(&d.authorization) } else { d.account.clone() },
                domain_type: d.domain_type.clone(),
                cloud_id: d.cloud_id.clone(),
                link_id: d.link_id.clone(),
                client_type: d.client_type.clone(),
                provider_root: d.provider_root.clone(),
            }
        };
        let cur = self.current_account_key().ok_or_else(|| "ERR_ACCOUNT_NOT_FOUND:当前没有生效的账号".to_string())?;
        if accounts::account_key_for(&cred.effective_account()) != cur {
            return Err("ERR_ACCOUNT_MISMATCH:会话账号与当前账号不一致，未写入凭据".into());
        }
        accounts::update_account(&self.app_data_dir, &cred)
    }

    pub fn save_domain_settings_only(&self) {
        let (overrides, account) = {
            let cur_client = self.client();
            let d = cur_client.data.read();
            let o = AccountOverrides {
                domain_type: d.domain_type.clone(),
                cloud_id: d.cloud_id.clone(),
                link_id: d.link_id.clone(),
                client_type: d.client_type.clone(),
                provider_root: d.provider_root.clone(),
            };
            {
                let mut s = self.settings.lock();
                s.domain_type = o.domain_type.clone();
                s.cloud_id = o.cloud_id.clone();
                s.link_id = o.link_id.clone();
                s.client_type = o.client_type.clone();
                s.provider_root = o.provider_root.clone();
            }
            (o, d.account.clone())
        };
        let _ = self.persist_settings();
        // F07：域切换（如 个人云→家庭云/群组）属于该账号自己的会话覆盖，写回该账号的密文文件。
        if let Some(key) = self.current_account_key() {
            match accounts::load_account(&self.app_data_dir, &key) {
                Ok(Some(mut cred)) => {
                    cred.domain_type = overrides.domain_type;
                    cred.cloud_id = overrides.cloud_id;
                    cred.link_id = overrides.link_id;
                    cred.client_type = overrides.client_type;
                    cred.provider_root = overrides.provider_root;
                    if cred.account.trim().is_empty() {
                        cred.account = account;
                    }
                    if let Err(e) = accounts::update_account(&self.app_data_dir, &cred) {
                        eprintln!("[accounts] 更新账号域覆盖失败：{e}");
                    }
                }
                Ok(None) => {}
                Err(e) => eprintln!("[accounts] {e}"),
            }
        }
    }

    pub fn status(&self) -> AppStatus {
        let mut st = build_app_status(&self.client());
        st.current_account_key = self.current_account_key();
        st.accounts = self.list_accounts();
        st
    }

    /// F07：切换到另一个已保存账号。
    ///
    /// 安全边界（保守策略，不做按账号队列隔离）：
    /// 1. 登录流程进行中拒绝切换；
    /// 2. 存在未完成上传/下载（含已暂停、失败/取消待清理的上传记录）时拒绝并返回 `ERR_ACCOUNT_TASKS_ACTIVE`；
    /// 3. 目标账号从 DPAPI 密文重新装载，构建全新 CmccClient（空 dir_cache/quota_cache/hosts/share_session，
    ///    route_url/quota_url 复位为默认常量），再替换 client/uploads/aria2/login 的引用与其 account_key；
    /// 4. 索引 current 与 settings 覆盖先落盘，全部成功后才替换内存中的活动客户端。
    pub fn switch_account(&self, key: &str) -> Result<AppStatus, String> {
        accounts::validate_account_key(key)?;
        let _gate = self.account_gate.lock();
        self.switch_account_locked(key)?;
        Ok(self.status())
    }

    fn switch_account_locked(&self, key: &str) -> Result<(), String> {
        if self.login.is_running() {
            return Err("ERR_ACCOUNT_LOGIN_BUSY:正在登录流程中，请先完成或取消登录后再切换账号".into());
        }
        let Some(cred) = accounts::load_account(&self.app_data_dir, key)? else {
            return Err("ERR_ACCOUNT_NOT_FOUND:账号不存在或已被移除".into());
        };
        if !cred.has_authorization() {
            return Err("ERR_ACCOUNT_EMPTY:该账号缺少可用授权，请重新登录".into());
        }
        if self.current_account_key().as_deref() == Some(key) && self.client().is_logged_in() {
            // 已是当前账号：幂等返回，不重建客户端也不清缓存。
            return Ok(());
        }
        self.ensure_no_blocking_tasks("切换账号")?;
        let mut o = cred.overrides().normalized();
        if o.cloud_id.trim().is_empty() && o.domain_type.trim().is_empty() {
            o.domain_type = "personal_new".into();
        }
        let account = if cred.account.trim().is_empty() {
            auth_account(&cred.authorization)
        } else {
            cred.account.trim().to_string()
        };
        let session = SessionData {
            authorization: cred.authorization.clone(),
            account: account.clone(),
            user_domain_id: cred.user_domain_id.clone(),
            mail_cookies: cred.mail_cookies.clone(),
            domain_type: o.domain_type.clone(),
            cloud_id: o.cloud_id.clone(),
            client_type: o.client_type.clone(),
            link_id: o.link_id.clone(),
            provider_root: o.provider_root.clone(),
            username: account.clone(),
            ..SessionData::default()
        };
        // 全新客户端：dir_cache / quota_cache / hosts / share_session 全部为空；
        // fresh_with_http 会复制旧客户端的 route_url 与 quota_url，这里显式复位为默认路由常量。
        let fresh = self.client().fresh_with_http(session);
        *fresh.route_url.write() = ROUTE_URL.to_string();
        *fresh.quota_url.write() = QUOTA_URL.to_string();
        // 先持久化选择（索引 + 设置），全部成功后才替换内存中的活动客户端。
        let previous_key = accounts::current_account_key(&self.app_data_dir).ok().flatten();
        accounts::set_current_account(&self.app_data_dir, Some(key))?;
        {
            let mut s = self.settings.lock();
            let prev = s.clone();
            s.domain_type = o.domain_type.clone();
            s.cloud_id = o.cloud_id.clone();
            s.link_id = o.link_id.clone();
            s.client_type = o.client_type.clone();
            s.provider_root = o.provider_root.clone();
            s.last_account = account;
            if let Err(e) = save_settings(&self.settings_path, &s) {
                *s = prev;
                let _ = accounts::set_current_account(&self.app_data_dir, previous_key.as_deref());
                return Err(e);
            }
        }
        self.apply_active_client(fresh, key);
        Ok(())
    }

    /// F07：移除一个已保存账号（仅删除本机 DPAPI 密文与索引，不触碰云端数据）。
    /// - 移除其他账号：不影响当前会话与缓存；
    /// - 移除当前账号：先做未完成任务检查（同切换），通过后删除；若还有其他可读账号，
    ///   回退到最近使用的一个；否则进入未登录态并清空旧账号的全部内存缓存。
    pub fn remove_account(&self, key: &str) -> Result<AppStatus, String> {
        accounts::validate_account_key(key)?;
        let _gate = self.account_gate.lock();
        self.remove_account_locked(key)?;
        Ok(self.status())
    }

    fn remove_account_locked(&self, key: &str) -> Result<(), String> {
        if self.login.is_running() {
            return Err("ERR_ACCOUNT_LOGIN_BUSY:正在登录流程中，请先完成或取消登录后再移除账号".into());
        }
        let listed = accounts::list_accounts(&self.app_data_dir)?;
        if !listed.iter().any(|a| a.key == key) {
            return Err("ERR_ACCOUNT_NOT_FOUND:账号不存在或已被移除".into());
        }
        let is_current = self.current_account_key().as_deref() == Some(key);
        if !is_current {
            accounts::delete_account(&self.app_data_dir, key)?;
            return Ok(());
        }
        self.ensure_no_blocking_tasks("移除当前账号")?;
        // 删除前挑选回退账号：其他账号里最近使用/更新的、且凭据可读且仍有授权的第一个。
        let mut others: Vec<AccountSummary> = listed.into_iter().filter(|a| a.key != key).collect();
        others.sort_by(|a, b| {
            b.last_used_at_ms
                .cmp(&a.last_used_at_ms)
                .then(b.updated_at_ms.cmp(&a.updated_at_ms))
                .then(a.key.cmp(&b.key))
        });
        let fallback = others.into_iter().map(|a| a.key).find(|k| {
            matches!(accounts::load_account(&self.app_data_dir, k), Ok(Some(c)) if c.has_authorization())
        });
        // 先移除当前账号（索引 current 随之清空）：即使后续步骤异常，下次启动也不会误用已删账号。
        accounts::delete_account(&self.app_data_dir, key)?;
        *self.account_key.write() = String::new();
        if let Some(fb) = fallback {
            match self.switch_account_locked(&fb) {
                Ok(()) => return Ok(()),
                Err(e) => eprintln!("[accounts] 移除当前账号后回退失败：{e}"),
            }
        }
        self.install_logged_out_client();
        Ok(())
    }

    /// 未登录基线：新客户端丢弃旧账号授权/域/hosts/目录缓存/额度缓存/分享会话，路由缓存复位。
    fn install_logged_out_client(&self) {
        let prev = self.current_account_key();
        let fresh = self.client().fresh_with_http(SessionData::default());
        *fresh.route_url.write() = ROUTE_URL.to_string();
        *fresh.quota_url.write() = QUOTA_URL.to_string();
        if prev.is_some() {
            let _ = accounts::set_current_account(&self.app_data_dir, None);
        }
        self.settings.lock().last_account.clear();
        let _ = self.persist_settings();
        self.apply_active_client(fresh, "");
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
        let _gate = self.account_gate.lock();
        // F07：只注销/移除“当前账号”的本机凭据；其他已保存账号原样保留。
        if let Some(key) = self.current_account_key() {
            accounts::delete_account(&self.app_data_dir, &key)?;
        } else if self.credential_path.exists() {
            // 没有活动账号但仍残留旧版单账号文件（未迁移/异常）：一并清理，保持“退出即清本机凭据”的旧语义。
            delete_credential_at(&self.app_data_dir)?;
        }
        // 清空当前客户端内存中的授权/cookie/域/路由/目录/额度/分享缓存，并复位传输组件引用。
        self.install_logged_out_client();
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
        // 账号列表/当前 key 由 AppState::status() 填充；纯客户端摘要保持为空。
        accounts: Vec::new(),
        current_account_key: None,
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
