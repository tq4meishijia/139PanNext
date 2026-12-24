use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use serde_json::Value;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

use super::LoginManager;
use crate::protocol::login_extract::{candidate_from_auth_header, extract_candidates_enhanced};
use crate::types::{LoginMode, LoginProgress, LoginStage};

impl LoginManager {
    pub fn start_embedded(self: &Arc<Self>, app: AppHandle, app_data_dir: PathBuf) -> LoginProgress {
        if self.is_running() {
            if let Some(w) = app.get_webview_window("login") {
                let _ = w.show();
                let _ = w.set_focus();
            }
            return self.get_progress();
        }
        self.cancel_current();
        let token = self.start_new_cancel();
        let p = LoginProgress {
            running: true,
            mode: Some(LoginMode::Embedded),
            stage: LoginStage::Opening,
            message: "正在打开内嵌登录窗口，请在官方页面完成中国移动云盘登录".into(),
            done: false,
            error: None,
        };
        self.set_progress(p.clone());

        let app2 = app.clone();
        let weak = Arc::downgrade(self);
        let build = tauri::async_runtime::spawn_blocking(move || {
            let (tx, rx) = std::sync::mpsc::channel();
            let app_for_main = app2.clone();
            let res = app2.run_on_main_thread(move || {
                let r = open_login_window(&app_for_main, &app_data_dir, weak);
                let _ = tx.send(r);
            });
            if let Err(e) = res {
                return Err(format!("调度创建登录窗口失败：{e}"));
            }
            rx.recv().map_err(|_| "创建登录窗口无返回".to_string())?
        });

        let manager = self.clone();
        tauri::async_runtime::spawn(async move {
            let built = match build.await {
                Ok(r) => r,
                Err(e) => Err(format!("登录窗口任务异常：{e}")),
            };
            if let Err(e) = built {
                if token.is_cancelled() { return; }
                manager.mark_failed(e);
                return;
            }
            manager.set_progress(LoginProgress {
                running: true, mode: Some(LoginMode::Embedded), stage: LoginStage::WaitingBrowser,
                message: "已打开登录窗口，请登录中国移动云盘（最长等待 300 秒）".into(),
                done: false, error: None,
            });
            manager.run_embedded_poll(app, token).await;
        });
        p
    }

    pub async fn cancel_embedded(&self) {
        if self.get_progress().mode == Some(LoginMode::Embedded) || self.is_running() {
            self.cancel_current();
            let app_opt = { let g = self.app.lock(); g.clone() };
        if let Some(app_outer) = app_opt {
                let app_inner = app_outer.clone();
                let _ = app_outer.run_on_main_thread(move || {
                    if let Some(w) = app_inner.get_webview_window("login") {
                        let _ = w.close();
                    }
                });
            }
            self.mark_canceled();
        }
    }

    async fn run_embedded_poll(self: &Arc<Self>, app: AppHandle, token: tokio_util::sync::CancellationToken) {
        let start = Instant::now();
        let mut last_hint = Instant::now() - Duration::from_secs(20);
        let mut tried_bad = std::collections::HashSet::new();
        let mut pending: HashMap<u64, (usize, HashMap<usize, String>)> = HashMap::new();
        let mut last_sso = String::new();

        while start.elapsed() < Duration::from_secs(300) {
            if token.is_cancelled() { return; }
            let Some(win) = app.get_webview_window("login") else {
                if self.is_running() { self.mark_canceled(); }
                return;
            };

            // 先读上一次写入的 title 分片
            if let Ok(title) = win.title() {
                if let Some(done_json) = absorb_title(&title, &mut pending) {
                    let cookies = merge_webview_cookies(&win, &done_json);
                    let ls: Vec<IndexMap<String, String>> = done_json.get("localStorages").and_then(Value::as_array)
                        .map(|arr| arr.iter().map(value_to_ls).collect()).unwrap_or_else(|| vec![IndexMap::new()]);
                    let mut cands = Vec::new();
                    if let Some(hdrs) = done_json.get("authHeaders").and_then(Value::as_array) {
                        for h in hdrs.iter().filter_map(Value::as_str) {
                            if let Some(c) = candidate_from_auth_header(h, "请求头") { cands.push(c); }
                        }
                    }
                    cands.extend(extract_candidates_enhanced(&cookies, &ls));
                    match self.try_candidates(cands, &mut tried_bad, &cookies, &token).await {
                        Ok(true) => {
                            close_login_window(&app).await;
                            return;
                        }
                        Ok(false) => {}
                        Err(e) => {
                            if !token.is_cancelled() { self.mark_failed(e); }
                            close_login_window(&app).await;
                            return;
                        }
                    }
                    // 邮箱 SSO 兜底（sid + RMKEY）
                    if token.is_cancelled() { return; }
                    if sso_fallback(self, &cookies, &token, &mut last_sso).await {
                        close_login_window(&app).await;
                        return;
                    }
                }
            }

            let _ = win.eval(CAPTURE_JS);
            if last_hint.elapsed() >= Duration::from_secs(15) {
                last_hint = Instant::now();
                if self.is_running() && self.get_progress().stage != LoginStage::Verifying {
                    let elapsed = start.elapsed().as_secs();
                    self.set_progress(LoginProgress {
                        running: true, mode: Some(LoginMode::Embedded), stage: LoginStage::WaitingBrowser,
                        message: format!("等待登录完成...（已等待 {elapsed} 秒，请在窗口中完成登录/短信验证）"),
                        done: false, error: None,
                    });
                }
            }

            tokio::select! {
                _ = token.cancelled() => { return; }
                _ = tokio::time::sleep(Duration::from_millis(1500)) => {}
            }
        }
        self.mark_failed("等待登录超时，未捕获到有效登录态".into());
        close_login_window(&app).await;
    }
}

fn open_login_window(app: &AppHandle, app_data_dir: &PathBuf, weak: std::sync::Weak<LoginManager>) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("login") {
        let _ = w.show();
        let _ = w.set_focus();
        return Ok(());
    }
    let url = tauri::Url::parse("https://yun.139.com/").map_err(|e| format!("URL 解析失败：{e}"))?;
    let profile_dir = app_data_dir.join("login-webview-profile");
    std::fs::create_dir_all(&profile_dir).map_err(|e| format!("创建登录窗口隔离目录失败：{e}"))?;
    let win = WebviewWindowBuilder::new(app, "login", WebviewUrl::External(url))
        .title("中国移动云盘官方登录 - 139PanNext")
        .inner_size(1080.0, 780.0)
        .data_directory(profile_dir)
        .build()
        .map_err(|e| format!("创建内嵌登录窗口失败：{e}"))?;
    win.on_window_event(move |event| {
        if matches!(event, tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed) {
            if let Some(mgr) = weak.upgrade() {
                if mgr.is_running() && mgr.get_progress().mode == Some(LoginMode::Embedded) {
                    mgr.cancel_current();
                    mgr.mark_canceled();
                }
            }
        }
    });
    Ok(())
}

async fn close_login_window(app: &AppHandle) {
    let app2 = app.clone();
    let app3 = app.clone();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let _ = app2.run_on_main_thread(move || {
            if let Some(w) = app3.get_webview_window("login") {
                let _ = w.close();
            }
        });
    }).await;
}

fn value_to_ls(v: &Value) -> IndexMap<String, String> {
    crate::protocol::json_ext::value_to_string_map(Some(v))
}

fn absorb_title(title: &str, pending: &mut HashMap<u64, (usize, HashMap<usize, String>)>) -> Option<Value> {
    let body = title.strip_prefix("CMCAP2:")?;
    let mut parts = body.splitn(3, ':');
    let seq: u64 = parts.next()?.parse().ok()?;
    let idx_tot = parts.next()?;
    let slice = parts.next()?;
    let (idx_s, total_s) = idx_tot.split_once('/')?;
    let idx: usize = idx_s.parse().ok()?;
    let total: usize = total_s.parse().ok()?;
    if total == 0 || total > 64 || idx >= total {
        return None;
    }
    if pending.len() > 16 {
        pending.clear();
    }
    let joined = {
        let entry = pending.entry(seq).or_insert_with(|| (total, HashMap::new()));
        if entry.0 != total {
            entry.0 = total;
            entry.1.clear();
        }
        entry.1.insert(idx, slice.to_string());
        if entry.1.len() < total {
            None
        } else {
            let mut s = String::new();
            for i in 0..total {
                s.push_str(entry.1.get(&i)?);
            }
            Some(s)
        }
    }?;
    pending.remove(&seq);
    let bytes = crate::protocol::crypto::b64decode_py(&joined).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn merge_webview_cookies(win: &tauri::WebviewWindow, done_json: &Value) -> IndexMap<String, String> {
    let mut map = crate::protocol::json_ext::value_to_string_map(done_json.get("cookies"));
    if let Ok(items) = win.cookies() {
        let mut tuples = Vec::new();
        for c in items {
            tuples.push((c.name().to_string(), c.value().to_string(), c.domain().unwrap_or("").to_string()));
        }
        // 非优先域先写、yun.139.com / 10086.cn 后写覆盖，优先官方主域归属
        tuples.sort_by_key(|(_, _, d)| if d.contains("yun.139.com") || d.contains("10086.cn") { 1 } else { 0 });
        for (name, value, domain) in tuples {
            if name.is_empty() { continue; }
            if map.contains_key(&name) && !(domain.contains("yun.139.com") || domain.contains("10086.cn")) {
                continue;
            }
            map.insert(name, value);
        }
    }
    map
}

pub(crate) async fn sso_fallback(
    mgr: &LoginManager,
    cookies: &IndexMap<String, String>,
    token: &tokio_util::sync::CancellationToken,
    last_sso: &mut String,
) -> bool {
    let sid = cookies.get("Os_SSo_Sid").filter(|s| !s.is_empty()).cloned();
    let rm = cookies.get("RMKEY").filter(|s| !s.is_empty()).cloned();
    let (Some(sid), Some(rm)) = (sid, rm) else { return false };
    let pair = format!("{sid}|{rm}");
    if pair == *last_sso { return false; }
    *last_sso = pair;

    let temp = mgr.make_candidate_client("", "");
    {
        let mut d = temp.data.write();
        d.mail_cookies = format!("Os_SSo_Sid={sid}; RMKEY={rm}");
        if let Some(enc) = cookies.get("ORCHES-I-ACCOUNT-ENCRYPT") {
            d.account = crate::protocol::login_extract::b64_account_public(enc);
        }
    }
    let fast = tokio::select! {
        _ = token.cancelled() => return false,
        r = tokio::time::timeout(Duration::from_secs(15), temp.fast_login_with_cookies()) => r,
    };
    if !matches!(fast, Ok(true)) { return false; }
    let route = tokio::select! {
        _ = token.cancelled() => return false,
        r = tokio::time::timeout(Duration::from_secs(10), temp.route_policy()) => r,
    };
    if matches!(route, Ok(Ok(_))) {
        if mgr.apply_verified_client(&temp, cookies, "").is_ok() {
            mgr.set_progress(LoginProgress {
                running: false,
                mode: mgr.get_progress().mode,
                stage: LoginStage::Success,
                message: "登录成功（邮箱 SSO 转换）".into(),
                done: true,
                error: None,
            });
            return true;
        }
    }
    false
}

const CAPTURE_JS: &str = r#"(function(){
  try {
    if (!window.__pannextHooked) {
      window.__pannextHooked = true;
      window.__pannextAuthHeaders = [];
      var origFetch = window.fetch;
      if (origFetch) {
        window.fetch = function(input, init) {
          try {
            var h = (init && init.headers) || (input && input.headers);
            var auth = null;
            if (h) {
              if (typeof h.get === 'function') auth = h.get('Authorization') || h.get('authorization');
              else if (Array.isArray(h)) { for (var i=0;i<h.length;i++) if (String(h[i][0]).toLowerCase()==='authorization') auth=h[i][1]; }
              else { for (var k in h) if (k.toLowerCase()==='authorization') auth=h[k]; }
            }
            if (auth) { window.__pannextAuthHeaders.push(String(auth)); if (window.__pannextAuthHeaders.length>20) window.__pannextAuthHeaders.shift(); }
          } catch(e){}
          return origFetch.apply(this, arguments);
        };
      }
      var origSet = XMLHttpRequest.prototype.setRequestHeader;
      XMLHttpRequest.prototype.setRequestHeader = function(k, v) {
        try { if (String(k).toLowerCase()==='authorization') { window.__pannextAuthHeaders.push(String(v)); if (window.__pannextAuthHeaders.length>20) window.__pannextAuthHeaders.shift(); } } catch(e){}
        return origSet.apply(this, arguments);
      };
    }
    var cookies = {};
    document.cookie.split(';').forEach(function(p){ var i=p.indexOf('='); if(i>0) cookies[p.slice(0,i).trim()] = p.slice(i+1); });
    var lss = {};
    for (var i=0;i<localStorage.length;i++) {
      var k = localStorage.key(i);
      if (/auth|token|account|login|ud_id|ORCHES/i.test(k)) lss[k] = localStorage.getItem(k) || '';
    }
    var payload = JSON.stringify({cookies: cookies, localStorages: [lss], authHeaders: window.__pannextAuthHeaders || []});
    var b64 = btoa(unescape(encodeURIComponent(payload)));
    if (!window.__pannextCap || window.__pannextCap.cursor >= window.__pannextCap.chunks.length) {
      var chunks = [];
      for (var j=0;j<b64.length;j+=1200) chunks.push(b64.slice(j, j+1200));
      window.__pannextCap = {seq: (window.__pannextSeq=(window.__pannextSeq||0)+1), chunks: chunks, cursor: 0};
    }
    var cap = window.__pannextCap;
    var idx = cap.cursor;
    if (idx < cap.chunks.length) {
      document.title = 'CMCAP2:' + cap.seq + ':' + idx + '/' + cap.chunks.length + ':' + cap.chunks[idx];
      cap.cursor = idx + 1;
    }
  } catch(e) {}
})();"#;

