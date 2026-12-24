pub mod cdp;
pub mod embedded;
pub(crate) use embedded::sso_fallback as embedded_sso_pub;

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use indexmap::IndexMap;
use parking_lot::{Mutex, RwLock};
use tauri::{AppHandle, Emitter};
use tokio_util::sync::CancellationToken;

use crate::protocol::client::{CmccClient, SessionData};
use crate::types::{LoginProgress, LoginStage};

pub type SuccessHandler = Arc<dyn Fn(CmccClient) -> Result<(), String> + Send + Sync>;

pub struct LoginManager {
    pub progress: Mutex<LoginProgress>,
    pub cancel: Mutex<Option<CancellationToken>>,
    pub app: Mutex<Option<AppHandle>>,
    pub base_client: parking_lot::RwLock<CmccClient>,
    pub on_success: Mutex<Option<SuccessHandler>>,
}

impl LoginManager {
    pub fn new(base_client: CmccClient) -> Self {
        Self {
            progress: Mutex::new(LoginProgress::default()),
            cancel: Mutex::new(None),
            app: Mutex::new(None),
            base_client: RwLock::new(base_client),
            on_success: Mutex::new(None),
        }
    }

    pub fn attach_app(&self, app: AppHandle) {
        *self.app.lock() = Some(app.clone());
    }

    pub fn set_base_client(&self, c: CmccClient) {
        *self.base_client.write() = c;
    }

    pub fn set_on_success(&self, f: SuccessHandler) {
        *self.on_success.lock() = Some(f);
    }

    pub fn get_progress(&self) -> LoginProgress {
        self.progress.lock().clone()
    }

    pub fn set_progress(&self, p: LoginProgress) {
        *self.progress.lock() = p.clone();
        if let Some(app) = self.app.lock().as_ref() {
            let _ = app.emit("login://status", &p);
        }
    }

    pub fn is_running(&self) -> bool {
        self.progress.lock().running
    }

    pub fn current_cancel_token(&self) -> Option<CancellationToken> {
        self.cancel.lock().clone()
    }

    pub fn start_new_cancel(&self) -> CancellationToken {
        let token = CancellationToken::new();
        *self.cancel.lock() = Some(token.clone());
        token
    }

    pub fn cancel_current(&self) {
        if let Some(tok) = self.cancel.lock().take() {
            tok.cancel();
        }
    }

    pub(crate) fn make_candidate_client(&self, auth: &str, account: &str) -> CmccClient {
        let base = self.base_client.read();
        let mut data = SessionData {
            authorization: auth.to_string(),
            account: account.to_string(),
            domain_type: "personal_new".into(),
            client_type: base.data.read().client_type.clone(),
            ..SessionData::default()
        };
        data.mail_cookies.clear();
        base.fresh_with_http(data)
    }

    pub(crate) fn apply_verified_client(&self, temp: &CmccClient, cookies: &IndexMap<String, String>, account_hint: &str) -> Result<(), String> {
        {
            let mut d = temp.data.write();
            if let Some(udid) = cookies.get("ud_id").filter(|s| !s.is_empty()) {
                d.user_domain_id = udid.clone();
            }
            if !account_hint.is_empty() && d.account.is_empty() {
                d.account = account_hint.to_string();
            }
            let mut mail = Vec::new();
            for k in ["Os_SSo_Sid", "RMKEY"] {
                if let Some(v) = cookies.get(k).filter(|s| !s.is_empty()) {
                    mail.push(format!("{k}={v}"));
                }
            }
            if !mail.is_empty() {
                d.mail_cookies = mail.join("; ");
            }
        }
        let handler = self.on_success.lock().clone().ok_or_else(|| "登录会话回调未初始化".to_string())?;
        handler(temp.clone())
    }

    /// 去重并按优先级验证前 8 个候选（10s 超时），返回是否已成功建立会话。
    pub(crate) async fn try_candidates(
        &self,
        candidates: Vec<(String, String, String)>,
        tried_bad: &mut HashSet<String>,
        cookies: &IndexMap<String, String>,
        cancel: &CancellationToken,
    ) -> Result<bool, String> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut last_err = String::new();
        let mut verified = 0usize;
        for (auth, account, source) in candidates {
            if auth.is_empty() || !seen.insert(auth.clone()) || tried_bad.contains(&auth) {
                continue;
            }
            if verified >= 8 {
                break;
            }
            verified += 1;
            if cancel.is_cancelled() { return Ok(false); }
            self.set_progress(LoginProgress {
                running: true,
                mode: self.progress.lock().mode,
                stage: LoginStage::Verifying,
                message: format!("检测到候选登录态（{source}），正在验证..."),
                done: false,
                error: None,
            });
            let temp = self.make_candidate_client(&auth, &account);
            let res = tokio::select! {
                _ = cancel.cancelled() => return Ok(false),
                r = tokio::time::timeout(Duration::from_secs(10), temp.route_policy()) => r,
            };
            match res {
                Ok(Ok(_)) => {
                    if let Err(e) = self.apply_verified_client(&temp, cookies, &account) {
                        last_err = e;
                        tried_bad.insert(auth);
                        continue;
                    }
                    self.set_progress(LoginProgress {
                        running: false,
                        mode: self.progress.lock().mode,
                        stage: LoginStage::Success,
                        message: format!("登录成功（来源：{source}）"),
                        done: true,
                        error: None,
                    });
                    return Ok(true);
                }
                Ok(Err(e)) => {
                    last_err = crate::protocol::to_ipc_err(e);
                    tried_bad.insert(auth);
                }
                Err(_) => {
                    last_err = "候选登录态验证超时".into();
                    tried_bad.insert(auth);
                }
            }
        }
        if !last_err.is_empty() {
            let cur_mode = self.progress.lock().mode;
            if self.is_running() {
                self.set_progress(LoginProgress {
                    running: true,
                    mode: cur_mode,
                    stage: LoginStage::WaitingBrowser,
                    message: format!("等待登录完成（最近校验：{}）", last_err.chars().take(60).collect::<String>()),
                    done: false,
                    error: None,
                });
            }
        }
        Ok(false)
    }

    pub(crate) fn mark_failed(&self, msg: String) {
        self.set_progress(LoginProgress {
            running: false,
            mode: self.progress.lock().mode,
            stage: LoginStage::Failed,
            message: msg.clone(),
            done: false,
            error: Some(msg),
        });
        self.cancel.lock().take();
    }

    pub(crate) fn mark_canceled(&self) {
        self.set_progress(LoginProgress {
            running: false,
            mode: self.progress.lock().mode,
            stage: LoginStage::Canceled,
            message: "已取消登录".into(),
            done: false,
            error: None,
        });
        self.cancel.lock().take();
    }
}
