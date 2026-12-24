use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use indexmap::IndexMap;
use serde_json::{json, Value};
use tauri::AppHandle;
use tokio_tungstenite::{connect_async, tungstenite::Message, WebSocketStream};
use tokio_util::sync::CancellationToken;

use super::LoginManager;
use crate::protocol::login_extract::candidate_from_auth_header;
use crate::types::{LoginMode, LoginProgress, LoginStage};

type WsStream = WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct CdpClient {
    ws: WsStream,
    seq: u64,
    events: Vec<Value>,
}

impl CdpClient {
    async fn connect(url: &str) -> Result<Self, String> {
        let (ws, _) = connect_async(url).await.map_err(|e| format!("连接浏览器调试 WebSocket 失败：{e}"))?;
        Ok(Self { ws, seq: 0, events: Vec::new() })
    }

    async fn call(&mut self, method: &str, params: Value, session: Option<&str>) -> Result<Value, String> {
        self.seq += 1;
        let mut msg = json!({"id": self.seq, "method": method, "params": params});
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        self.ws.send(Message::Text(msg.to_string())).await.map_err(|e| format!("CDP 发送失败：{e}"))?;
        loop {
            let next = tokio::time::timeout(Duration::from_secs(10), self.ws.next()).await
                .map_err(|_| format!("CDP 调用超时：{method}"))?;
            let Some(Ok(frame)) = next else {
                return Err("CDP WebSocket 已断开".into());
            };
            let Message::Text(text) = frame else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
            if v.get("id").and_then(Value::as_u64) == Some(self.seq) {
                if let Some(err) = v.get("error") {
                    return Err(format!("CDP 错误：{}", err.get("message").and_then(Value::as_str).unwrap_or("未知")));
                }
                return Ok(v.get("result").cloned().unwrap_or_else(|| json!({})));
            }
            if v.get("method").is_some() {
                self.events.push(v);
                if self.events.len() > 600 {
                    self.events.drain(..300);
                }
            }
        }
    }

    async fn close(mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.call("Browser.close", json!({}), None)).await;
        let _ = self.ws.close(None).await;
    }
}

/// RAII 保障：只清理本次创建的、位于系统 temp 下且带专属前缀的目录，并终止本次拉起的浏览器进程树。
struct ExternalBrowserGuard {
    dir: PathBuf,
    child: Option<std::process::Child>,
}

impl Drop for ExternalBrowserGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let pid = child.id();
            if child.try_wait().ok().flatten().is_none() {
                let _ = std::process::Command::new("taskkill")
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        let is_expected = self.dir.file_name().and_then(|s| s.to_str())
            .map(|name| name.starts_with("cmcc139-pannext-browser-")).unwrap_or(false);
        if is_expected && self.dir.parent() == Some(std::env::temp_dir().as_path()) {
            for _ in 0..5 {
                if std::fs::remove_dir_all(&self.dir).is_ok() || !self.dir.exists() { break; }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

pub fn find_browser() -> Result<PathBuf, String> {
    let candidates = [
        std::env::var("CMCC139_BROWSER").unwrap_or_default(),
        r"C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe".into(),
        r"C:/Program Files/Microsoft/Edge/Application/msedge.exe".into(),
        r"C:/Program Files/Google/Chrome/Application/chrome.exe".into(),
        r"C:/Program Files (x86)/Google/Chrome/Application/chrome.exe".into(),
        r"C:/Program Files/Chromium/Application/chrome.exe".into(),
    ];
    for p in candidates {
        if !p.is_empty() && Path::new(&p).is_file() {
            return Ok(PathBuf::from(p));
        }
    }
    Err("ERR_BROWSER_NOT_FOUND:未找到 Edge/Chrome 浏览器，请检查安装路径".into())
}

impl LoginManager {
    pub fn start_external(self: &Arc<Self>, _app: AppHandle) -> LoginProgress {
        if self.is_running() {
            return self.get_progress();
        }
        self.cancel_current();
        let token = self.start_new_cancel();
        let p = LoginProgress {
            running: true,
            mode: Some(LoginMode::External),
            stage: LoginStage::Opening,
            message: "正在启动外部浏览器，请在浏览器窗口中完成中国移动云盘登录".into(),
            done: false,
            error: None,
        };
        self.set_progress(p.clone());
        let mgr = self.clone();
        tauri::async_runtime::spawn(async move {
            mgr.run_external_flow(token).await;
        });
        p
    }

    pub async fn cancel_external(&self) {
        if self.get_progress().mode == Some(LoginMode::External) && self.is_running() {
            self.cancel_current();
            self.mark_canceled();
        } else if !self.is_running() {
            self.cancel_current();
        }
    }

    async fn run_external_flow(self: &Arc<Self>, token: CancellationToken) {
        let browser = match find_browser() {
            Ok(b) => b,
            Err(e) => { self.mark_failed(e); return; }
        };
        let port = match crate::aria2::free_local_port() {
            Ok(p) => p,
            Err(e) => { self.mark_failed(format!("分配调试端口失败：{e}")); return; }
        };
        let profile = std::env::temp_dir().join(format!(
            "cmcc139-pannext-browser-{}-{:08x}", std::process::id(),
            rand::random::<u32>()
        ));
        if let Err(e) = std::fs::create_dir_all(&profile) {
            self.mark_failed(format!("创建浏览器临时目录失败：{e}"));
            return;
        }
        let spawn_res = std::process::Command::new(&browser)
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-features=Translate")
            .arg("--window-size=1280,860")
            .arg("https://yun.139.com/")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        let child = match spawn_res {
            Ok(c) => c,
            Err(e) => { self.mark_failed(format!("启动浏览器失败：{e}")); return; }
        };
        let mut guard = ExternalBrowserGuard { dir: profile, child: Some(child) };

        let local_http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(2)).build().unwrap();
        let version_url = format!("http://127.0.0.1:{port}/json/version");
        let mut ws_url = String::new();
        for _ in 0..50 {
            if token.is_cancelled() {
                self.mark_canceled();
                return;
            }
            if let Some(c) = guard.child.as_mut() {
                if let Ok(Some(_)) = c.try_wait() {
                    self.mark_failed("ERR_BROWSER_EARLY_EXIT:浏览器进程提前退出".into());
                    return;
                }
            }
            if let Ok(resp) = local_http.get(&version_url).send().await {
                if let Ok(v) = resp.json::<Value>().await {
                    ws_url = v.get("webSocketDebuggerUrl").and_then(Value::as_str).unwrap_or("").to_string();
                    if !ws_url.is_empty() { break; }
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        if ws_url.is_empty() {
            self.mark_failed("无法连接浏览器调试端口".into());
            return;
        }
        let cdp = match CdpClient::connect(&ws_url).await {
            Ok(c) => c,
            Err(e) => { self.mark_failed(e); return; }
        };
        self.run_external_cdp_loop(cdp, port, &local_http, &token, guard).await;
    }

    async fn run_external_cdp_loop(
        self: &Arc<Self>,
        mut cdp: CdpClient,
        port: u16,
        local_http: &reqwest::Client,
        token: &CancellationToken,
        guard: ExternalBrowserGuard,
    ) {
        self.set_progress(LoginProgress {
            running: true, mode: Some(LoginMode::External), stage: LoginStage::WaitingBrowser,
            message: "已打开外部浏览器，请完成登录（最长等待 300 秒）".into(),
            done: false, error: None,
        });
        let start = Instant::now();
        let mut last_hint = Instant::now() - Duration::from_secs(20);
        let mut seen_cookies = false;
        let mut sessions: HashMap<String, String> = HashMap::new();
        let mut tried_bad = HashSet::new();
        let mut last_sso = String::new();
        let mut last_error = String::new();

        while start.elapsed() < Duration::from_secs(300) {
            if token.is_cancelled() { break; }
            let tick_res: Result<bool, String> = tokio::select! {
                _ = token.cancelled() => Ok(false),
                r = async {
                    let mut cookie_items: Vec<Value> = Vec::new();
                    if let Ok(res) = cdp.call("Storage.getCookies", json!({}), None).await {
                        if let Some(arr) = res.get("cookies").and_then(Value::as_array) {
                            cookie_items.extend(arr.clone());
                        }
                    }
                    let mut local_storages: Vec<IndexMap<String, String>> = Vec::new();
                    if let Ok(resp) = local_http.get(&format!("http://127.0.0.1:{port}/json/list")).send().await {
                        if let Ok(Value::Array(targets)) = resp.json::<Value>().await {
                            for t in targets {
                                if t.get("type").and_then(Value::as_str) != Some("page") { continue; }
                                let tid = t.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                if tid.is_empty() { continue; }
                                if !sessions.contains_key(&tid) {
                                    if let Ok(res) = cdp.call("Target.attachToTarget", json!({"targetId": tid, "flatten": true}), None).await {
                                        if let Some(sid) = res.get("sessionId").and_then(Value::as_str) {
                                            sessions.insert(tid.clone(), sid.to_string());
                                            let _ = cdp.call("Network.enable", json!({}), Some(sid)).await;
                                        }
                                    }
                                }
                                let Some(sess) = sessions.get(&tid).cloned() else { continue };
                                if let Ok(res) = cdp.call("Network.getCookies", json!({}), Some(&sess)).await {
                                    if let Some(arr) = res.get("cookies").and_then(Value::as_array) {
                                        cookie_items.extend(arr.clone());
                                    }
                                }
                                let expr = "JSON.stringify(Object.fromEntries(Object.keys(localStorage).filter(k=>/auth|token|account|login|ud_id|ORCHES/i.test(k)).map(k=>[k,localStorage.getItem(k)])))";
                                if let Ok(ev) = cdp.call("Runtime.evaluate", json!({"expression": expr, "returnByValue": true}), Some(&sess)).await {
                                    if let Some(val) = ev.get("result").and_then(|r| r.get("value")).and_then(Value::as_str) {
                                        if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(val) {
                                            let mut ls = IndexMap::new();
                                            for (k, v) in m {
                                                if let Some(s) = v.as_str() { ls.insert(k, s.to_string()); }
                                            }
                                            local_storages.push(ls);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // 合并 Cookie：同名优先 yun.139.com / 10086.cn
                    let mut cookie_vec: Vec<(String, String, String)> = Vec::new();
                    for item in &cookie_items {
                        let name = item.get("name").and_then(Value::as_str).unwrap_or("");
                        let value = item.get("value").and_then(Value::as_str).unwrap_or("");
                        let domain = item.get("domain").and_then(Value::as_str).unwrap_or("");
                        if !name.is_empty() { cookie_vec.push((name.to_string(), value.to_string(), domain.to_string())); }
                    }
                    cookie_vec.sort_by_key(|(_, _, d)| if d.contains("yun.139.com") || d.contains("10086.cn") { 1 } else { 0 });
                    let mut cookies: IndexMap<String, String> = IndexMap::new();
                    for (n, v, d) in cookie_vec {
                        if cookies.contains_key(&n) && !(d.contains("yun.139.com") || d.contains("10086.cn")) { continue; }
                        cookies.insert(n, v);
                    }

                    let mut cands = Vec::new();
                    for ev in cdp.events.drain(..) {
                        if ev.get("method").and_then(Value::as_str) != Some("Network.requestWillBeSent") { continue; }
                        let hdrs = ev.get("params").and_then(|p| p.get("request")).and_then(|r| r.get("headers"));
                        if let Some(Value::Object(hm)) = hdrs {
                            for (k, v) in hm {
                                if k.eq_ignore_ascii_case("authorization") {
                                    if let Some(hs) = v.as_str() {
                                        if let Some(c) = candidate_from_auth_header(hs, "请求头") { cands.push(c); }
                                    }
                                }
                            }
                        }
                    }
                    cands.extend(crate::protocol::login_extract::extract_candidates(&cookies, &local_storages));

                    if cookies.len() > 0 && !seen_cookies {
                        seen_cookies = true;
                        self.set_progress(LoginProgress {
                            running: true, mode: Some(LoginMode::External), stage: LoginStage::Capturing,
                            message: format!("已捕获浏览器 Cookie {} 项，等待登录态生效...", cookies.len()),
                            done: false, error: None,
                        });
                    }

                    match self.try_candidates(cands, &mut tried_bad, &cookies, token).await {
                        Ok(true) => return Ok(true),
                        Ok(false) => {}
                        Err(e) => last_error = e,
                    }
                    // 邮箱 SSO 兜底
                    if super::embedded_sso_pub(self, &cookies, token, &mut last_sso).await {
                        return Ok(true);
                    }
                    if last_hint.elapsed() >= Duration::from_secs(15) {
                        last_hint = Instant::now();
                        if self.is_running() {
                            self.set_progress(LoginProgress {
                                running: true, mode: Some(LoginMode::External), stage: LoginStage::WaitingBrowser,
                                message: "等待登录完成... 如页面要求短信/滑块验证，请在浏览器窗口中完成".into(),
                                done: false, error: None,
                            });
                        }
                    }
                    Ok(false)
                } => r
            };
            match tick_res {
                Ok(true) => {
                    // 成功：优雅关闭 CDP 与浏览器并清理目录
                    tokio::time::timeout(Duration::from_secs(4), cdp.close()).await.ok();
                    drop(guard);
                    return;
                }
                Ok(false) => {
                    if token.is_cancelled() { break; }
                }
                Err(e) => { last_error = e; }
            }
            tokio::select! {
                _ = token.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(1500)) => {}
            }
        }
        let timed_out = !token.is_cancelled();
        if timed_out {
            self.mark_failed(format!("等待登录超时，未捕获到有效登录态（最近一次校验：{}）", if last_error.is_empty() { "无候选".into() } else { last_error }));
        } else {
            self.mark_canceled();
        }
        tokio::time::timeout(Duration::from_secs(3), cdp.close()).await.ok();
        drop(guard);
    }
}
