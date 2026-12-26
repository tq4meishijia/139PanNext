use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tauri::AppHandle;
use tauri::State;

use crate::credential::{legacy_config_path, read_legacy_config_at};
use crate::protocol::client::CmccClient;
use crate::protocol::sign::{auth_account, strip_basic};
use crate::protocol::{to_ipc_err, ApiError, ApiErrorKind};
use crate::state::{build_app_status, AppState};
use crate::types::{AppStatus, LoginProgress, Quota};

#[tauri::command(rename_all = "camelCase")]
pub async fn get_status(state: State<'_, Arc<AppState>>) -> Result<AppStatus, String> {
    Ok(state.status())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_quota(state: State<'_, Arc<AppState>>) -> Result<Quota, String> {
    let client = state.client();
    if !client.is_logged_in() {
        return Err("ERR_AUTH:当前未登录，请先登录后再查询容量".into());
    }
    client.quota().await.map_err(to_ipc_err)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn refresh_session(state: State<'_, Arc<AppState>>) -> Result<AppStatus, String> {
    let client = state.client();
    client.refresh_session_flow().await.map_err(to_ipc_err)?;
    // F07：若 refresh_token 轮换了 authorization，把最新密文写回当前账号自己的 DPAPI 文件。
    let _ = state.persist_client_to_current_account(&client);
    Ok(state.status())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn login_embedded_start(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<LoginProgress, String> {
    Ok(state.login.start_embedded(app, state.app_data_dir.clone()))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn login_embedded_cancel(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.login.cancel_embedded().await;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn login_external_start(app: AppHandle, state: State<'_, Arc<AppState>>) -> Result<LoginProgress, String> {
    Ok(state.login.start_external(app))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn login_external_cancel(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.login.cancel_external().await;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_login_progress(state: State<'_, Arc<AppState>>) -> Result<LoginProgress, String> {
    Ok(state.login.get_progress())
}

fn auth_err_message(e: ApiError) -> String {
    match e.kind {
        ApiErrorKind::Network | ApiErrorKind::SmsSend => to_ipc_err(e),
        _ => {
            let raw = e.message;
            if raw.starts_with("ERR_") || raw.starts_with("SMS_REQUIRED:") { raw } else { format!("ERR_AUTH:{raw}") }
        }
    }
}

async fn verify_and_install(state: &Arc<AppState>, temp: CmccClient) -> Result<AppStatus, String> {
    tokio::time::timeout(Duration::from_secs(15), temp.route_policy())
        .await
        .map_err(|_| "ERR_NETWORK:验证登录路由超时".to_string())?
        .map_err(auth_err_message)?;
    state.install_client(temp)?;
    Ok(state.status())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn login_with_authorization(authorization: String, state: State<'_, Arc<AppState>>) -> Result<AppStatus, String> {
    let clean = strip_basic(&authorization);
    if clean.is_empty() {
        return Err("ERR_AUTH:Authorization 不能为空".into());
    }
    let cur = state.client();
    let mut seed = crate::protocol::client::SessionData {
        authorization: clean.clone(),
        account: auth_account(&clean),
        client_type: state.settings.lock().client_type.clone(),
        ..crate::protocol::client::SessionData::default()
    };
    seed.domain_type = "personal_new".into();
    let temp = cur.fresh_with_http(seed);
    verify_and_install(&state, temp).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn login_with_password(
    username: String,
    password: String,
    sms_code: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<AppStatus, String> {
    let username = username.trim().to_string();
    if username.is_empty() || password.is_empty() {
        return Err("ERR_AUTH:账号与密码不能为空".into());
    }
    let cur = state.client();
    let seed = crate::protocol::client::SessionData {
        client_type: state.settings.lock().client_type.clone(),
        ..crate::protocol::client::SessionData::default()
    };
    let temp = cur.fresh_with_http(seed);
    tokio::time::timeout(Duration::from_secs(60), temp.login_with_password_flow(&username, &password, sms_code.as_deref()))
        .await
        .map_err(|_| "ERR_NETWORK:登录请求超时，请稍后重试".to_string())?
        .map_err(to_ipc_err)?;
    verify_and_install(&state, temp).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn login_with_mail_cookies(mail_cookies: String, state: State<'_, Arc<AppState>>) -> Result<AppStatus, String> {
    let cur = state.client();
    let seed = crate::protocol::client::SessionData {
        mail_cookies: mail_cookies.trim().to_string(),
        client_type: state.settings.lock().client_type.clone(),
        ..crate::protocol::client::SessionData::default()
    };
    let temp = cur.fresh_with_http(seed);
    let res = tokio::time::timeout(Duration::from_secs(30), temp.login_with_mail_cookies_flow(mail_cookies.trim()))
        .await
        .map_err(|_| "ERR_AUTH_COOKIE:Cookie 快登超时".to_string())?
        .map_err(|e| {
            if e.message.starts_with("ERR_") { e.message } else { format!("ERR_AUTH_COOKIE:{}", e.message) }
        })?;
    let _ = res;
    tokio::time::timeout(Duration::from_secs(15), temp.route_policy())
        .await
        .map_err(|_| "ERR_AUTH_COOKIE:Cookie 快登后验证路由超时".to_string())?
        .map_err(|e| format!("ERR_AUTH_COOKIE:{}", e.message))?;
    state.install_client(temp)?;
    Ok(state.status())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn logout(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.logout_all().await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn import_legacy_config(state: State<'_, Arc<AppState>>) -> Result<AppStatus, String> {
    let path: PathBuf = legacy_config_path();
    let obj = read_legacy_config_at(&path)?;
    let get_s = |k: &str| obj.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let auth = strip_basic(&get_s("authorization"));
    let mail_cookies = get_s("mail_cookies");
    if auth.is_empty() && mail_cookies.is_empty() {
        return Err("ERR_CONFIG:旧版配置中缺少 authorization 与 mail_cookies".into());
    }
    let account = {
        let u = get_s("username");
        if !u.is_empty() { u } else { auth_account(&auth) }
    };
    let domain = match get_s("type").as_str() {
        "personal_new" | "personal" | "family" | "group" | "share" => get_s("type"),
        _ => "personal_new".into(),
    };
    let client_type = if get_s("client_type") == "pc" { "pc" } else { "web" }.to_string();
    let seed = crate::protocol::client::SessionData {
        authorization: auth.clone(),
        mail_cookies: mail_cookies.clone(),
        user_domain_id: get_s("user_domain_id"),
        account,
        domain_type: domain,
        cloud_id: get_s("cloud_id"),
        client_type,
        link_id: get_s("link_id"),
        ..crate::protocol::client::SessionData::default()
    };
    let cur = state.client();
    let temp = cur.fresh_with_http(seed);
    let mut ok = false;
    if !auth.is_empty() {
        let _ = temp.refresh_token().await;
        if tokio::time::timeout(Duration::from_secs(15), temp.route_policy()).await.map(|r| r.is_ok()).unwrap_or(false) {
            ok = true;
        }
    }
    if !ok && !mail_cookies.is_empty() {
        if temp.fast_login_with_cookies().await {
            if tokio::time::timeout(Duration::from_secs(15), temp.route_policy()).await.map(|r| r.is_ok()).unwrap_or(false) {
                ok = true;
            }
        }
    }
    if !ok {
        return Err("ERR_AUTH:旧版配置中的登录凭据已失效，验证未通过（未覆盖当前会话）".into());
    }
    state.install_client(temp)?;
    Ok(build_app_status(&state.client()))
}

/// F07：列出本机已保存的账号（仅脱敏摘要，按当前账号优先、最近使用排序）。
#[tauri::command(rename_all = "camelCase")]
pub async fn list_accounts(state: State<'_, Arc<AppState>>) -> Result<Vec<crate::accounts::AccountSummary>, String> {
    crate::accounts::list_accounts(&state.app_data_dir)
}

/// F07：切换到另一个已保存账号；存在未完成上传/下载（含已暂停/待清理）时返回 ERR_ACCOUNT_TASKS_ACTIVE。
#[tauri::command(rename_all = "camelCase")]
pub async fn switch_account(account_key: String, state: State<'_, Arc<AppState>>) -> Result<AppStatus, String> {
    state.switch_account(&account_key)
}

/// F07：移除一个已保存账号（仅删除本机 DPAPI 凭据，不影响云端数据）。
/// 移除当前账号且仍有未完成任务时返回 ERR_ACCOUNT_TASKS_ACTIVE；成功后返回新的状态（回退到其他账号或未登录）。
#[tauri::command(rename_all = "camelCase")]
pub async fn remove_account(account_key: String, state: State<'_, Arc<AppState>>) -> Result<AppStatus, String> {
    state.remove_account(&account_key)
}
