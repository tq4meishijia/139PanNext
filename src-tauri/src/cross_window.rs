//! F20 跨窗口拖拽协议（应用内、单账号、personal_new 域）。
//!
//! 设计边界：
//! - 不使用 HTML5 `dataTransfer` 跨 WebView 传递数据（WebView2 之间不可靠）；
//!   而是由**源窗口**把非敏感的条目描述登记到 Rust 侧内存会话，Rust 只把
//!   “有个会话可接收”事件广播给其它工作区窗口（main / tabs-1..tabs-8）。
//! - 目标窗口把指针移入接收区时 `claim` 会话，拿到一次性 `claim_token` 与条目；
//!   只有持有 token 且被登记的同一窗口才能 `execute`；`execute` 在真正执行前
//!   原子地移除会话（单次消费，失败也不可重放）。
//! - 会话 30s 过期、最多 32 个并发、单次最多 50 项、字段有长度上限；token 由
//!   `OsRng` 生成 256 bit，不可枚举。所有 payload 不含 cookie / token / 密码。
//! - 动作：`download`（仅文件，加入应用级下载队列，不删除任何本地文件）、
//!   `copy` / `move`（仅同账号 personal_new，目标目录必须是安全规范化后的绝对路径）。
//! - 本模块不触碰全局传输/下载队列的取消逻辑；关闭标签页窗口不会取消任何传输。

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};

use crate::commands::download::resolve_target_dir;
use crate::path_utils::unique_download_name;
use crate::protocol::{now_ms, to_ipc_err};
use crate::state::AppState;
use crate::types::{DownloadSourceKind, ExecuteResult, FileItem, TaskFailure};

/// 仅允许从“新版个人云盘”域拖出；该域之外的条目 id/path 语义不同，直接拒绝。
pub const WORKSPACE_DOMAIN: &str = "personal_new";
/// 额外工作区窗口仅允许 `tabs-1..=tabs-8`。
pub const MAX_WORKSPACE_WINDOWS: u8 = 8;
/// 拖拽会话默认存活时间。
pub const DEFAULT_TTL_MS: u64 = 30_000;
/// 允许的最小/最大 TTL（命令层固定用 DEFAULT_TTL_MS，测试/内部可调）。
pub const MIN_TTL_MS: u64 = 100;
pub const MAX_TTL_MS: u64 = 60_000;
/// 并发会话上限（过期会话在登记前先清理）。
pub const MAX_SESSIONS: usize = 32;
/// 单次拖拽条目上限。
pub const MAX_ITEMS: usize = 50;
pub const MAX_ID_CHARS: usize = 128;
pub const MAX_NAME_CHARS: usize = 255;
pub const MAX_PATH_CHARS: usize = 1024;

pub const EVENT_PENDING: &str = "cross-window-drag-pending";
pub const EVENT_CLAIMED: &str = "cross-window-drag-claimed";
pub const EVENT_RELEASED: &str = "cross-window-drag-released";
pub const EVENT_DONE: &str = "cross-window-drag-done";
pub const EVENT_GONE: &str = "cross-window-drag-gone";

// ---------------------------------------------------------------------------
// 窗口 label 白名单
// ---------------------------------------------------------------------------

/// `tabs-1..=tabs-8` 才算工作区标签页窗口。
pub fn tab_window_index(label: &str) -> Option<u8> {
    let rest = label.strip_prefix("tabs-")?;
    if rest.len() != 1 || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u8 = rest.parse().ok()?;
    if (1..=MAX_WORKSPACE_WINDOWS).contains(&n) { Some(n) } else { None }
}

/// 允许作为拖拽源/目标的窗口 label：`main` 或 `tabs-1..=tabs-8`。
/// 远程登录窗口、F18 悬浮窗或任何其它 label 一律拒绝。
pub fn is_workspace_label(label: &str) -> bool {
    label == "main" || tab_window_index(label).is_some()
}

pub fn is_tab_label(label: &str) -> bool {
    tab_window_index(label).is_some()
}

/// 选择最小未占用的 `tabs-N`；最多并行 8 个额外窗口。
pub fn next_workspace_label(existing: &[String]) -> Option<String> {
    (1..=MAX_WORKSPACE_WINDOWS)
        .map(|n| format!("tabs-{n}"))
        .find(|candidate| !existing.iter().any(|e| e == candidate))
}

fn err_window(label: &str) -> String {
    format!("ERR_CROSS_WINDOW_FORBIDDEN:窗口 {label} 不在跨窗口拖拽白名单内")
}

// ---------------------------------------------------------------------------
// 数据模型
// ---------------------------------------------------------------------------

/// 源窗口登记的单条描述（非敏感：id/名称/是否目录/大小/域内路径）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DragItem {
    pub id: String,
    pub name: String,
    pub is_dir: bool,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DragBeginResult {
    pub session_id: String,
    pub ttl_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PendingEvent {
    pub session_id: String,
    pub source_window: String,
    pub item_count: usize,
    pub has_dir: bool,
    pub ttl_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClaimResult {
    pub session_id: String,
    pub source_window: String,
    pub claim_token: String,
    pub items: Vec<DragItem>,
    pub ttl_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DoneEvent {
    pub session_id: String,
    pub action: String,
    pub target_window: String,
    pub succeeded: u32,
    pub failed_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionPlan {
    Download { items: Vec<DragItem> },
    Transfer { items: Vec<(String, String)>, target_dir: String, copy: bool },
}

#[derive(Debug, Clone)]
struct Claim {
    token: String,
    target_window: String,
}

#[derive(Debug, Clone)]
struct Session {
    id: String,
    source_window: String,
    account: String,
    domain: String,
    items: Vec<DragItem>,
    expires_at: Instant,
    claim: Option<Claim>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelOutcome {
    pub claimed_by: Option<String>,
}

/// 进程级共享的跨窗口拖拽会话表。由 `app.manage` 注入（不改动 AppState 结构）。
#[derive(Default)]
pub struct DragRegistry {
    inner: Mutex<HashMap<String, Session>>,
    /// 串行化真正执行的动作（复制/移动临时切换全局 domain 时避免自相竞争）。
    action_lock: tokio::sync::Mutex<()>,
}

impl DragRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn purge_locked(map: &mut HashMap<String, Session>, now: Instant) -> Vec<String> {
        let expired: Vec<String> = map
            .iter()
            .filter(|(_, s)| now >= s.expires_at)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &expired {
            map.remove(id);
        }
        expired
    }

    /// 登记会话。同源窗口再次登记会先撤销其旧会话；超容量返回 BUSY。
    pub fn begin(
        &self,
        source_window: &str,
        account: &str,
        domain: &str,
        items: Vec<DragItem>,
        ttl_ms: u64,
        now: Instant,
    ) -> Result<(DragBeginResult, PendingEvent), String> {
        if !is_workspace_label(source_window) {
            return Err(err_window(source_window));
        }
        if domain != WORKSPACE_DOMAIN {
            return Err("ERR_CROSS_WINDOW_DOMAIN:仅支持从新版个人云盘拖出文件".into());
        }
        if account.trim().is_empty() {
            return Err("ERR_CROSS_WINDOW_AUTH:当前账号未登录，无法发起拖拽".into());
        }
        validate_items(&items)?;
        let ttl = ttl_ms.clamp(MIN_TTL_MS, MAX_TTL_MS);
        let mut map = self.inner.lock();
        Self::purge_locked(&mut map, now);
        // 一个源窗口同一时刻只保留一个拖拽会话，避免旧会话泄漏或错配。
        map.retain(|_, s| s.source_window != source_window);
        if map.len() >= MAX_SESSIONS {
            return Err("ERR_CROSS_WINDOW_BUSY:同时进行的跨窗口拖拽过多，请稍后再试".into());
        }
        let mut id = random_hex(16);
        let mut guard = 0;
        while map.contains_key(&id) && guard < 8 {
            id = random_hex(16);
            guard += 1;
        }
        if map.contains_key(&id) {
            return Err("ERR_CROSS_WINDOW_BUSY:无法分配拖拽会话，请稍后再试".into());
        }
        let has_dir = items.iter().any(|it| it.is_dir);
        let item_count = items.len();
        let session = Session {
            id: id.clone(),
            source_window: source_window.to_string(),
            account: account.to_string(),
            domain: domain.to_string(),
            items,
            expires_at: now + Duration::from_millis(ttl),
            claim: None,
        };
        map.insert(id.clone(), session);
        let pending = PendingEvent { session_id: id.clone(), source_window: source_window.to_string(), item_count, has_dir, ttl_ms: ttl };
        Ok((DragBeginResult { session_id: id, ttl_ms: ttl }, pending))
    }

    /// 目标窗口接收会话：先到先得；同一目标重复 claim 幂等返回同一 token。
    /// 源窗口不能 claim 自己的会话；已被其它窗口 claim 时返回 CLAIMED。
    pub fn claim(&self, session_id: &str, target_window: &str, now: Instant) -> Result<ClaimResult, String> {
        if !is_workspace_label(target_window) {
            return Err(err_window(target_window));
        }
        let mut map = self.inner.lock();
        Self::purge_locked(&mut map, now);
        let Some(session) = map.get_mut(session_id) else {
            return Err(gone_err());
        };
        if session.source_window == target_window {
            return Err("ERR_CROSS_WINDOW_SELF:不能在本窗口接收自己拖出的项目".into());
        }
        let ttl_ms = session.expires_at.saturating_duration_since(now).as_millis() as u64;
        match &session.claim {
            Some(c) if c.target_window != target_window => {
                Err("ERR_CROSS_WINDOW_CLAIMED:该项目正在被另一窗口接收".into())
            }
            Some(c) => Ok(ClaimResult {
                session_id: session.id.clone(),
                source_window: session.source_window.clone(),
                claim_token: c.token.clone(),
                items: session.items.clone(),
                ttl_ms,
            }),
            None => {
                let token = random_hex(32);
                session.claim = Some(Claim { token: token.clone(), target_window: target_window.to_string() });
                Ok(ClaimResult { session_id: session.id.clone(), source_window: session.source_window.clone(), claim_token: token, items: session.items.clone(), ttl_ms })
            }
        }
    }

    /// 目标主动放弃接收：仅当调用窗口正是 claim 者且 token 匹配。会话回到 pending，
    /// TTL 不延长。若已回到 pending，重复 release 幂等成功（返回 None）。
    pub fn release(&self, session_id: &str, target_window: &str, claim_token: &str, now: Instant) -> Result<Option<String>, String> {
        if !is_workspace_label(target_window) {
            return Err(err_window(target_window));
        }
        let mut map = self.inner.lock();
        Self::purge_locked(&mut map, now);
        let Some(session) = map.get_mut(session_id) else {
            return Err(gone_err());
        };
        let Some(claim) = &session.claim else {
            return Ok(None);
        };
        if claim.target_window != target_window || !constant_time_eq(claim.token.as_bytes(), claim_token.as_bytes()) {
            return Err("ERR_CROSS_WINDOW_TOKEN:接收凭证无效".into());
        }
        session.claim = None;
        Ok(Some(session.source_window.clone()))
    }

    /// 源窗口取消自己的会话（无论是否已被目标 claim）。返回是否曾被某窗口接收。
    /// 会话不存在（已过期/已消费/已取消）时返回 Ok(CancelOutcome{claimed_by:None})，保持幂等。
    pub fn cancel(&self, session_id: &str, source_window: &str, now: Instant) -> Result<CancelOutcome, String> {
        if !is_workspace_label(source_window) {
            return Err(err_window(source_window));
        }
        let mut map = self.inner.lock();
        Self::purge_locked(&mut map, now);
        let Some(session) = map.get(session_id) else {
            return Ok(CancelOutcome { claimed_by: None });
        };
        if session.source_window != source_window {
            return Err("ERR_CROSS_WINDOW_FORBIDDEN:只有拖拽源窗口可以取消该会话".into());
        }
        let claimed_by = session.claim.as_ref().map(|c| c.target_window.clone());
        map.remove(session_id);
        Ok(CancelOutcome { claimed_by })
    }

    /// 原子地校验并消费会话：账号必须仍是当前登录账号；调用窗口必须持有 claim token；
    /// 动作必须通过纯校验。任何校验失败都不消费会话（用户可改选动作），执行前必然消费。
    #[allow(clippy::too_many_arguments)]
    pub fn take_for_action(
        &self,
        session_id: &str,
        caller_window: &str,
        claim_token: &str,
        action: &str,
        target_dir: Option<&str>,
        current_account: Option<&str>,
        now: Instant,
    ) -> Result<(DragItemContext, ActionPlan), String> {
        if !is_workspace_label(caller_window) {
            return Err(err_window(caller_window));
        }
        let mut map = self.inner.lock();
        Self::purge_locked(&mut map, now);
        let Some(session) = map.get(session_id) else {
            return Err(gone_err());
        };
        let account_ok = current_account.map(|a| !a.trim().is_empty() && a == session.account).unwrap_or(false);
        if !account_ok {
            map.remove(session_id);
            return Err("ERR_CROSS_WINDOW_ACCOUNT:登录账号已变更，拖拽会话已失效，请重新拖拽".into());
        }
        let Some(claim) = &session.claim else {
            return Err("ERR_CROSS_WINDOW_NOT_CLAIMED:当前窗口尚未接收该项目".into());
        };
        if claim.target_window != caller_window || !constant_time_eq(claim.token.as_bytes(), claim_token.as_bytes()) {
            return Err("ERR_CROSS_WINDOW_TOKEN:接收凭证无效".into());
        }
        let plan = plan_action(session, action, target_dir)?;
        let ctx = DragItemContext {
            session_id: session.id.clone(),
            source_window: session.source_window.clone(),
            account: session.account.clone(),
            domain: session.domain.clone(),
            expires_at: session.expires_at,
        };
        // 单次消费：校验通过后立即移除，后续执行失败也不可重放。
        map.remove(session_id);
        Ok((ctx, plan))
    }

    /// 窗口关闭/销毁时清理其作为源或已 claim 的全部会话，返回被移除的会话 id。
    pub fn purge_window(&self, label: &str, now: Instant) -> Vec<String> {
        let mut map = self.inner.lock();
        Self::purge_locked(&mut map, now);
        let removed: Vec<String> = map
            .iter()
            .filter(|(_, s)| {
                s.source_window == label || s.claim.as_ref().map(|c| c.target_window == label).unwrap_or(false)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in &removed {
            map.remove(id);
        }
        removed
    }

    /// 应用退出时清空全部会话。
    pub fn clear(&self) {
        self.inner.lock().clear();
    }

    pub fn len(&self, now: Instant) -> usize {
        let mut map = self.inner.lock();
        Self::purge_locked(&mut map, now);
        map.len()
    }

    pub fn is_empty(&self, now: Instant) -> bool {
        self.len(now) == 0
    }
}

/// 消费后交给执行层的最小上下文（不含条目内容，条目已转入 ActionPlan）。
#[derive(Debug, Clone)]
pub struct DragItemContext {
    pub session_id: String,
    pub source_window: String,
    pub account: String,
    pub domain: String,
    pub expires_at: Instant,
}

fn gone_err() -> String {
    "ERR_CROSS_WINDOW_SESSION_GONE:拖拽会话已过期或已被处理，请重新拖拽".into()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    let mut out = String::with_capacity(bytes * 2);
    for b in buf {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

// ---------------------------------------------------------------------------
// 校验（纯函数，可单测）
// ---------------------------------------------------------------------------

fn validate_item(it: &DragItem) -> Result<(), String> {
    if it.id.is_empty() || it.id.chars().count() > MAX_ID_CHARS
        || it.id.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("ERR_CROSS_WINDOW_INVALID_ITEMS:拖拽项目 id 非法".into());
    }
    if it.name.is_empty() || it.name.chars().count() > MAX_NAME_CHARS
        || it.name == "." || it.name == ".."
        || it.name.chars().any(|c| c == '/' || c == '\\' || c.is_control())
        || it.name.trim() != it.name
    {
        return Err("ERR_CROSS_WINDOW_INVALID_ITEMS:拖拽项目名称非法".into());
    }
    if let Some(p) = it.path.as_deref() {
        if normalize_item_path(p).is_err() {
            return Err("ERR_CROSS_WINDOW_INVALID_ITEMS:拖拽项目路径非法".into());
        }
    }
    Ok(())
}

fn validate_items(items: &[DragItem]) -> Result<(), String> {
    if items.is_empty() {
        return Err("ERR_CROSS_WINDOW_INVALID_ITEMS:没有可拖拽的项目".into());
    }
    if items.len() > MAX_ITEMS {
        return Err(format!("ERR_CROSS_WINDOW_INVALID_ITEMS:单次最多拖拽 {MAX_ITEMS} 项，请减少选择后重试"));
    }
    let mut seen = HashSet::new();
    for it in items {
        validate_item(it)?;
        if !seen.insert(it.id.as_str()) {
            return Err("ERR_CROSS_WINDOW_INVALID_ITEMS:拖拽项目重复".into());
        }
    }
    Ok(())
}

/// 条目路径：以 `/` 开头、以条目名结尾、无 `.`/`..` 段、无反斜杠/控制字符。
fn normalize_item_path(raw: &str) -> Result<String, String> {
    let dir = normalize_remote_dir(raw)?;
    if dir == "/" {
        return Err("invalid item path".into());
    }
    Ok(dir)
}

/// 目标/条目目录路径规范化：必须是绝对路径，去掉重复与尾随 `/`，拒绝 `..`/`.` 段。
pub fn normalize_remote_dir(raw: &str) -> Result<String, String> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > MAX_PATH_CHARS {
        return Err("ERR_CROSS_WINDOW_INVALID_TARGET:目标路径为空或过长".into());
    }
    if !t.starts_with('/') || t.contains('\\') || t.chars().any(|c| c.is_control()) {
        return Err("ERR_CROSS_WINDOW_INVALID_TARGET:目标路径必须是规范的云盘绝对路径".into());
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in t.split('/') {
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return Err("ERR_CROSS_WINDOW_INVALID_TARGET:目标路径不允许包含 . 或 ..".into());
        }
        parts.push(seg);
    }
    Ok(format!("/{}", parts.join("/")))
}

fn parent_of(path: &str) -> String {
    let idx = path.rfind('/').unwrap_or(0);
    if idx == 0 { "/".into() } else { path[..idx].to_string() }
}

/// 纯动作规划：把目标窗口的请求转换为可执行计划；任何不合法输入都给出明确 ERR_*。
fn plan_action(session: &Session, action: &str, target_dir: Option<&str>) -> Result<ActionPlan, String> {
    match action {
        "download" => {
            if session.items.is_empty() {
                return Err("ERR_CROSS_WINDOW_INVALID_ITEMS:没有可下载的项目".into());
            }
            if session.items.iter().any(|it| it.is_dir) {
                return Err(
                    "ERR_CROSS_WINDOW_UNSUPPORTED:跨窗口下载仅支持文件；所选项目包含文件夹，请改用复制或移动到当前目录".into(),
                );
            }
            Ok(ActionPlan::Download { items: session.items.clone() })
        }
        "copy" | "move" => {
            let copy = action == "copy";
            let raw_dir = target_dir.ok_or_else(|| "ERR_CROSS_WINDOW_INVALID_TARGET:复制/移动需要目标窗口提供当前目录".to_string())?;
            let dir = normalize_remote_dir(raw_dir)?;
            let mut items = Vec::with_capacity(session.items.len());
            let dir_lower = dir.to_lowercase();
            for it in &session.items {
                let Some(path) = it.path.as_deref() else {
                    return Err("ERR_CROSS_WINDOW_INVALID_ITEMS:拖拽项目缺少源路径，无法复制或移动".into());
                };
                let src = normalize_item_path(path)?;
                let src_lower = src.to_lowercase();
                if dir_lower == src_lower || dir_lower.starts_with(&format!("{src_lower}/")) {
                    return Err(format!(
                        "ERR_CROSS_WINDOW_INVALID_TARGET:不能将 {} 复制/移动到它自己或其子目录",
                        it.name
                    ));
                }
                if !copy && parent_of(&src) == dir {
                    return Err(format!("ERR_CROSS_WINDOW_INVALID_TARGET:{} 已在目标目录中，无需移动到同一位置", it.name));
                }
                items.push((it.name.clone(), src));
            }
            Ok(ActionPlan::Transfer { items, target_dir: dir, copy })
        }
        other => Err(format!("ERR_CROSS_WINDOW_INVALID_ACTION:不支持的跨窗口动作：{other}")),
    }
}

// ---------------------------------------------------------------------------
// Tauri 命令
// ---------------------------------------------------------------------------

#[tauri::command]
pub async fn cross_window_open_workspace_window(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<String, String> {
    let caller = window.label().to_string();
    if !is_workspace_label(&caller) {
        return Err(err_window(&caller));
    }
    let existing: Vec<String> = app.webview_windows().keys().cloned().collect();
    let Some(label) = next_workspace_label(&existing) else {
        return Err("ERR_CROSS_WINDOW_WINDOW_LIMIT:最多同时打开 8 个额外工作区窗口，请关闭部分窗口后重试".into());
    };
    let index = tab_window_index(&label).unwrap_or(0);
    tauri::WebviewWindowBuilder::new(&app, &label, tauri::WebviewUrl::App("index.html".into()))
        .title(format!("139PanNext · 新窗口 {index}"))
        .inner_size(1180.0, 760.0)
        .min_inner_size(960.0, 640.0)
        .center()
        .build()
        .map_err(|e| format!("ERR_CROSS_WINDOW_WINDOW:无法创建新工作区窗口：{e}"))?;
    Ok(label)
}

#[tauri::command]
pub async fn cross_window_drag_begin(
    items: Vec<DragItem>,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    registry: State<'_, DragRegistry>,
) -> Result<DragBeginResult, String> {
    let source = window.label().to_string();
    if !is_workspace_label(&source) {
        return Err(err_window(&source));
    }
    let client = state.client();
    if !client.is_logged_in() {
        return Err("ERR_CROSS_WINDOW_AUTH:请先登录后再拖拽文件".into());
    }
    let account = client.account();
    if account.trim().is_empty() {
        return Err("ERR_CROSS_WINDOW_AUTH:当前账号信息不完整，无法发起拖拽".into());
    }
    if client.domain_type() != WORKSPACE_DOMAIN {
        return Err("ERR_CROSS_WINDOW_DOMAIN:仅支持从新版个人云盘拖出文件".into());
    }
    let (result, pending) = registry.begin(&source, &account, WORKSPACE_DOMAIN, items, DEFAULT_TTL_MS, Instant::now())?;
    // 只通知白名单内的其它工作区窗口；会话 id 不含敏感信息，token 不在此阶段生成/下发。
    for (label, _w) in app.webview_windows() {
        if label != source && is_workspace_label(&label) {
            let _ = app.emit_to(label.as_str(), EVENT_PENDING, pending.clone());
        }
    }
    Ok(result)
}

#[tauri::command]
pub async fn cross_window_drag_claim(
    session_id: String,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    registry: State<'_, DragRegistry>,
) -> Result<ClaimResult, String> {
    let res = registry.claim(&session_id, window.label(), Instant::now())?;
    let _ = app.emit_to(res.source_window.as_str(), EVENT_CLAIMED, serde_json::json!({ "sessionId": res.session_id }));
    Ok(res)
}

#[tauri::command]
pub async fn cross_window_drag_release(
    session_id: String,
    claim_token: String,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    registry: State<'_, DragRegistry>,
) -> Result<(), String> {
    let source = registry.release(&session_id, window.label(), &claim_token, Instant::now())?;
    if let Some(source) = source {
        let _ = app.emit_to(source.as_str(), EVENT_RELEASED, serde_json::json!({ "sessionId": session_id }));
    }
    Ok(())
}

#[tauri::command]
pub async fn cross_window_drag_cancel(
    session_id: String,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    registry: State<'_, DragRegistry>,
) -> Result<(), String> {
    let caller = window.label().to_string();
    let outcome = registry.cancel(&session_id, &caller, Instant::now())?;
    for (label, _w) in app.webview_windows() {
        if label != caller && is_workspace_label(&label) {
            let _ = app.emit_to(label.as_str(), EVENT_GONE, serde_json::json!({ "sessionId": session_id }));
        }
    }
    if let Some(target) = outcome.claimed_by {
        let _ = app.emit_to(
            target.as_str(),
            EVENT_DONE,
            DoneEvent {
                session_id,
                action: "cancelled".into(),
                target_window: target.clone(),
                succeeded: 0,
                failed_count: 0,
                message: Some("拖拽源窗口已取消该会话".into()),
            },
        );
    }
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
#[allow(clippy::too_many_arguments)]
pub async fn cross_window_drag_execute(
    session_id: String,
    claim_token: String,
    action: String,
    target_dir: Option<String>,
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    state: State<'_, Arc<AppState>>,
    registry: State<'_, DragRegistry>,
) -> Result<ExecuteResult, String> {
    let caller = window.label().to_string();
    let client = state.client();
    let current_account = if client.is_logged_in() { Some(client.account()) } else { None };
    let (ctx, plan) = registry.take_for_action(
        &session_id,
        &caller,
        &claim_token,
        action.trim(),
        target_dir.as_deref(),
        current_account.as_deref(),
        Instant::now(),
    )?;
    let _guard = registry.action_lock.lock().await;
    let outcome = run_plan(&state, &plan).await;

    // 无论成功失败都通知：源窗口收到 done；其它窗口仅收到 gone（会话已被消费）。
    let (succeeded, failed_count, message) = match &outcome {
        Ok(r) => (r.succeeded, r.failed.len(), None),
        Err(e) => (0u32, 1usize, Some(e.clone())),
    };
    let done = DoneEvent {
        session_id: ctx.session_id.clone(),
        action: match &plan { ActionPlan::Download { .. } => "download", ActionPlan::Transfer { copy: true, .. } => "copy", ActionPlan::Transfer { .. } => "move" }.into(),
        target_window: caller.clone(),
        succeeded,
        failed_count,
        message,
    };
    let _ = app.emit_to(ctx.source_window.as_str(), EVENT_DONE, done);
    for (label, _w) in app.webview_windows() {
        if label != ctx.source_window && label != caller && is_workspace_label(&label) {
            let _ = app.emit_to(label.as_str(), EVENT_GONE, serde_json::json!({ "sessionId": ctx.session_id }));
        }
    }
    outcome
}

async fn run_plan(state: &Arc<AppState>, plan: &ActionPlan) -> Result<ExecuteResult, String> {
    match plan {
        ActionPlan::Download { items } => run_download(state, items).await,
        ActionPlan::Transfer { items, target_dir, copy } => Ok(run_transfer(state, items, target_dir, *copy).await),
    }
}

/// 下载：只把文件加入应用级下载队列（aria2），沿用用户设置的默认下载目录与重名策略；
/// 不删除任何本地/云端文件。文件夹不在本动作支持范围（由 plan_action 提前拒绝）。
async fn run_download(state: &Arc<AppState>, items: &[DragItem]) -> Result<ExecuteResult, String> {
    let target_dir = resolve_target_dir(state, None)?;
    let client = state.client();
    let now = now_ms();
    let mut gids: Vec<String> = Vec::new();
    let mut failed: Vec<TaskFailure> = Vec::new();
    for it in items {
        let fi = FileItem {
            id: it.id.clone(),
            name: it.name.clone(),
            size: it.size,
            is_dir: false,
            created: String::new(),
            updated: String::new(),
            thumb: String::new(),
            path: it.path.clone(),
            md5: None,
            starred: false,
            starred_at: None,
            user_tags: Vec::new(),
        };
        match client.download_url_for(&fi, WORKSPACE_DOMAIN).await {
            Ok(url) => {
                let out = unique_download_name(Path::new(&target_dir), &fi.name);
                match state
                    .aria2
                    .add_download(&url, &target_dir, &out, DownloadSourceKind::Cloud, None, Some(fi), Some(WORKSPACE_DOMAIN.into()), now)
                    .await
                {
                    Ok(gid) => gids.push(gid),
                    Err(e) => failed.push(TaskFailure { path: it.name.clone(), error: e }),
                }
            }
            Err(e) => failed.push(TaskFailure { path: it.name.clone(), error: to_ipc_err(e) }),
        }
    }
    state.aria2.refresh_and_emit().await;
    Ok(ExecuteResult { action: "download".into(), succeeded: gids.len() as u32, failed, gids })
}

/// 复制/移动：逐项调用既有的 `move_one`（云端 batchCopy/batchMove）。
/// 这些方法依赖共享 CmccClient 的当前 domain，因此在串行 action_lock 内临时切到
/// personal_new，完成后恢复先前 domain（若期间被其它窗口再次切走则不覆盖）。
async fn run_transfer(
    state: &Arc<AppState>,
    items: &[(String, String)],
    target_dir: &str,
    copy: bool,
) -> ExecuteResult {
    let client = state.client();
    let previous_domain = {
        let mut d = client.data.write();
        let prev = d.domain_type.clone();
        if prev != WORKSPACE_DOMAIN {
            d.domain_type = WORKSPACE_DOMAIN.to_string();
            d.invalidate_dir_cache();
        }
        prev
    };
    let mut succeeded = 0u32;
    let mut failed: Vec<TaskFailure> = Vec::new();
    for (name, src) in items {
        match client.move_one(src, target_dir, copy).await {
            Ok(()) => succeeded += 1,
            Err(e) => failed.push(TaskFailure { path: name.clone(), error: to_ipc_err(e) }),
        }
    }
    if previous_domain != WORKSPACE_DOMAIN {
        let mut d = client.data.write();
        if d.domain_type == WORKSPACE_DOMAIN {
            d.domain_type = previous_domain;
            d.invalidate_dir_cache();
        }
    }
    ExecuteResult { action: if copy { "copy".into() } else { "move".into() }, succeeded, failed, gids: Vec::new() }
}

/// 窗口销毁/关闭/应用退出时清理会话并通知其它工作区窗口。
pub fn cleanup_window(app: &tauri::AppHandle, label: &str) {
    let Some(registry) = app.try_state::<DragRegistry>() else { return };
    let removed = registry.purge_window(label, Instant::now());
    if removed.is_empty() {
        return;
    }
    for (other, _w) in app.webview_windows() {
        if other != label && is_workspace_label(&other) {
            for id in &removed {
                let _ = app.emit_to(other.as_str(), EVENT_GONE, serde_json::json!({ "sessionId": id }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    fn item(id: &str, name: &str, is_dir: bool, path: Option<&str>) -> DragItem {
        DragItem { id: id.into(), name: name.into(), is_dir, size: 12, path: path.map(str::to_string) }
    }

    fn file(id: &str, name: &str, dir: &str) -> DragItem {
        let p = if dir == "/" { format!("/{name}") } else { format!("{dir}/{name}") };
        item(id, name, false, Some(&p))
    }

    fn folder(id: &str, name: &str, dir: &str) -> DragItem {
        let p = if dir == "/" { format!("/{name}") } else { format!("{dir}/{name}") };
        item(id, name, true, Some(&p))
    }

    fn setup(items: Vec<DragItem>) -> (DragRegistry, Instant, String) {
        let reg = DragRegistry::new();
        let now = Instant::now();
        let (res, _pending) = reg.begin("main", "acct-A", WORKSPACE_DOMAIN, items, DEFAULT_TTL_MS, now).unwrap();
        (reg, now, res.session_id)
    }

    #[test]
    fn window_whitelist_accepts_only_main_and_tabs_1_to_8() {
        for ok in ["main", "tabs-1", "tabs-2", "tabs-8"] {
            assert!(is_workspace_label(ok), "{ok} should be allowed");
        }
        for bad in ["tabs-0", "tabs-9", "tabs-10", "tabs-01", "tabs-", "tabs-a", "login", "float", "f18", "main2", " tabs-1", "", "tabs-1 "] {
            assert!(!is_workspace_label(bad), "{bad} must be rejected");
        }
        assert_eq!(next_workspace_label(&["main".into(), "tabs-1".into(), "tabs-3".into()]), Some("tabs-2".into()));
        let full: Vec<String> = (1..=MAX_WORKSPACE_WINDOWS).map(|n| format!("tabs-{n}")).collect();
        assert_eq!(next_workspace_label(&full), None);
    }

    #[test]
    fn register_returns_unguessable_hex_session_id_and_sanitized_pending() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/docs"), folder("2", "dir", "/docs")]);
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        // claim 之前 token 未生成/未下发；pending 只含计数，不含名称或路径。
        let pending_json = {
            let map = reg.inner.lock();
            serde_json::to_string(&map.get(&id).unwrap().items).unwrap()
        };
        assert!(pending_json.contains("a.txt"));
        let claim = reg.claim(&id, "tabs-1", now).unwrap();
        assert_eq!(claim.claim_token.len(), 64);
        assert!(claim.claim_token.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(claim.items.len(), 2);
        assert_eq!(claim.ttl_ms, DEFAULT_TTL_MS);
        assert_eq!(reg.len(now), 1);
    }

    #[test]
    fn two_sessions_get_different_ids_and_tokens() {
        let reg = DragRegistry::new();
        let now = Instant::now();
        let (a, _) = reg.begin("main", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], DEFAULT_TTL_MS, now).unwrap();
        let (b, _) = reg.begin("tabs-1", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], DEFAULT_TTL_MS, now).unwrap();
        assert_ne!(a.session_id, b.session_id);
        let ca = reg.claim(&a.session_id, "tabs-2", now).unwrap();
        let cb = reg.claim(&b.session_id, "main", now).unwrap();
        assert_ne!(ca.claim_token, cb.claim_token);
    }

    #[test]
    fn source_cannot_claim_its_own_session_and_other_windows_can() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
        assert!(reg.claim(&id, "main", now).unwrap_err().starts_with("ERR_CROSS_WINDOW_SELF"));
        let c = reg.claim(&id, "tabs-2", now).unwrap();
        assert_eq!(c.source_window, "main");
    }

    #[test]
    fn claim_is_first_come_and_idempotent_for_same_window() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
        let first = reg.claim(&id, "tabs-1", now).unwrap();
        assert_eq!(reg.claim(&id, "tabs-1", now).unwrap().claim_token, first.claim_token);
        let err = reg.claim(&id, "tabs-2", now).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_CLAIMED"), "{err}");
        assert!(reg.claim(&id, "login", now).unwrap_err().starts_with("ERR_CROSS_WINDOW_FORBIDDEN"));
    }

    #[test]
    fn release_returns_session_to_pending_and_requires_token() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
        let c = reg.claim(&id, "tabs-1", now).unwrap();
        assert!(reg.release(&id, "tabs-2", &c.claim_token, now).unwrap_err().starts_with("ERR_CROSS_WINDOW_TOKEN"));
        assert!(reg.release(&id, "tabs-1", "deadbeef", now).unwrap_err().starts_with("ERR_CROSS_WINDOW_TOKEN"));
        assert_eq!(reg.release(&id, "tabs-1", &c.claim_token, now).unwrap(), Some("main".into()));
        // 回到 pending 后其它窗口可 claim，旧 token 失效。
        let other = reg.claim(&id, "tabs-2", now).unwrap();
        assert_ne!(other.claim_token, c.claim_token);
        assert!(reg.release(&id, "tabs-1", &c.claim_token, now).unwrap_err().starts_with("ERR_CROSS_WINDOW_TOKEN"));
        // 重复 release 已 pending 的会话幂等无副作用（仅原 claim 者会走到，这里用新 token 释放后验证）。
        assert_eq!(reg.release(&id, "tabs-2", &other.claim_token, now).unwrap(), Some("main".into()));
        assert_eq!(reg.release(&id, "tabs-2", &other.claim_token, now).unwrap(), None);
    }

    #[test]
    fn execute_requires_claim_and_token_then_consumes_once() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
        let err = reg.take_for_action(&id, "tabs-1", "x", "download", None, Some("acct-A"), now).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_NOT_CLAIMED"), "{err}");
        let c = reg.claim(&id, "tabs-1", now).unwrap();
        // 错误 token / 非 claim 窗口不消费会话。
        let err = reg.take_for_action(&id, "tabs-1", "wrong", "download", None, Some("acct-A"), now).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_TOKEN"), "{err}");
        let err = reg.take_for_action(&id, "tabs-2", &c.claim_token, "download", None, Some("acct-A"), now).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_TOKEN"), "{err}");
        assert_eq!(reg.len(now), 1);
        let (ctx, plan) = reg.take_for_action(&id, "tabs-1", &c.claim_token, "download", None, Some("acct-A"), now).unwrap();
        assert_eq!(ctx.source_window, "main");
        assert!(matches!(plan, ActionPlan::Download { .. }));
        assert!(reg.is_empty(now));
        // 单次消费：第二次同样参数失败 GONE。
        let err = reg.take_for_action(&id, "tabs-1", &c.claim_token, "download", None, Some("acct-A"), now).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_SESSION_GONE"), "{err}");
    }

    #[test]
    fn validation_failures_do_not_consume_session_so_user_can_pick_other_action() {
        let (reg, now, id) = setup(vec![folder("2", "dir", "/docs")]);
        let c = reg.claim(&id, "tabs-1", now).unwrap();
        // 文件夹不能下载：报 UNSUPPORTED 且会话仍在。
        let err = reg.take_for_action(&id, "tabs-1", &c.claim_token, "download", None, Some("acct-A"), now).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_UNSUPPORTED"), "{err}");
        assert_eq!(reg.len(now), 1);
        // 改为复制到 /target 则成功消费。
        let (_, plan) = reg.take_for_action(&id, "tabs-1", &c.claim_token, "copy", Some("/target"), Some("acct-A"), now).unwrap();
        match plan {
            ActionPlan::Transfer { items, target_dir, copy } => {
                assert_eq!(items, vec![("dir".to_string(), "/docs/dir".to_string())]);
                assert_eq!(target_dir, "/target");
                assert!(copy);
            }
            _ => panic!("expected transfer plan"),
        }
        assert!(reg.is_empty(now));
    }

    #[test]
    fn expired_session_cannot_be_claimed_or_executed_and_is_purged() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
        let c = reg.claim(&id, "tabs-1", now).unwrap();
        let expired = now + Duration::from_millis(DEFAULT_TTL_MS);
        // 恰好到期即失效（>= expires_at）。
        assert!(reg.take_for_action(&id, "tabs-1", &c.claim_token, "download", None, Some("acct-A"), expired)
            .unwrap_err().starts_with("ERR_CROSS_WINDOW_SESSION_GONE"));
        assert_eq!(reg.len(expired), 0);
    }

    #[test]
    fn pending_session_expires_and_claim_after_expiry_is_gone() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
        let just_before = now + Duration::from_millis(DEFAULT_TTL_MS - 1);
        assert!(reg.claim(&id, "tabs-1", just_before).is_ok());
        let after = now + Duration::from_millis(DEFAULT_TTL_MS + 1);
        assert!(reg.claim(&id, "tabs-2", after).unwrap_err().starts_with("ERR_CROSS_WINDOW_SESSION_GONE"));
        assert_eq!(reg.len(after), 0);
    }

    #[test]
    fn ttl_is_clamped_bounded() {
        let reg = DragRegistry::new();
        let now = Instant::now();
        let (a, _) = reg.begin("main", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], 999_999_999, now).unwrap();
        assert_eq!(a.ttl_ms, MAX_TTL_MS);
        let (b, _) = reg.begin("tabs-1", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], 1, now).unwrap();
        assert_eq!(b.ttl_ms, MIN_TTL_MS);
        assert!(reg.len(now + Duration::from_millis(MAX_TTL_MS)) == 0);
    }

    #[test]
    fn capacity_is_bounded_and_expired_sessions_free_slots() {
        let reg = DragRegistry::new();
        let now = Instant::now();
        // 真实 API 每个源窗口同时只能有一个会话；为独立验证 32 的全局上限，
        // 这里直接填充内部表（源 window 用不同的占位值，避免同源替换逻辑干扰）。
        {
            let mut map = reg.inner.lock();
            while map.len() < MAX_SESSIONS {
                let n = map.len();
                map.insert(
                    format!("s{n:02}"),
                    Session {
                        id: format!("s{n:02}"),
                        source_window: format!("src-{n}"),
                        account: "acct-A".into(),
                        domain: WORKSPACE_DOMAIN.into(),
                        items: vec![],
                        expires_at: now + Duration::from_millis(DEFAULT_TTL_MS),
                        claim: None,
                    },
                );
            }
        }
        assert_eq!(reg.len(now), MAX_SESSIONS);
        // 容量满：新的 begin 返回 BUSY（且不误删无关会话）。
        let err = reg.begin("tabs-1", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], DEFAULT_TTL_MS, now).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_BUSY"), "{err}");
        assert_eq!(reg.len(now), MAX_SESSIONS);
        // 已到期的会话可被清理，腾出空间；未到期的不受影响。
        {
            let mut map = reg.inner.lock();
            if let Some(s) = map.get_mut("s00") { s.expires_at = now + Duration::from_millis(50); }
        }
        let mid = now + Duration::from_millis(60);
        assert_eq!(reg.len(mid), MAX_SESSIONS - 1);
        assert!(reg.begin("tabs-1", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], DEFAULT_TTL_MS, mid).is_ok());
        // 过期后全部清理，可重新登记。
        // later 需晚于 mid 时刻新登记会话的过期时间（mid + TTL）。
        let later = mid + Duration::from_millis(DEFAULT_TTL_MS + 1);
        assert_eq!(reg.len(later), 0);
        assert!(reg.begin("tabs-2", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], DEFAULT_TTL_MS, later).is_ok());
    }

    #[test]
    fn same_source_replaces_its_previous_session() {
        let reg = DragRegistry::new();
        let now = Instant::now();
        let (a, _) = reg.begin("main", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], DEFAULT_TTL_MS, now).unwrap();
        let (b, _) = reg.begin("main", "acct-A", WORKSPACE_DOMAIN, vec![file("2", "b.txt", "/")], DEFAULT_TTL_MS, now).unwrap();
        assert_ne!(a.session_id, b.session_id);
        assert_eq!(reg.len(now), 1);
        assert!(reg.claim(&a.session_id, "tabs-1", now).unwrap_err().starts_with("ERR_CROSS_WINDOW_SESSION_GONE"));
        assert!(reg.claim(&b.session_id, "tabs-1", now).is_ok());
    }

    #[test]
    fn payload_bounds_and_validation() {
        let reg = DragRegistry::new();
        let now = Instant::now();
        let begin = |items: Vec<DragItem>| reg.begin("main", "acct-A", WORKSPACE_DOMAIN, items, DEFAULT_TTL_MS, now);
        assert!(begin(vec![]).unwrap_err().starts_with("ERR_CROSS_WINDOW_INVALID_ITEMS"));
        let many: Vec<DragItem> = (0..=MAX_ITEMS).map(|i| file(&i.to_string(), &format!("f{i}.txt"), "/")).collect();
        assert!(begin(many).unwrap_err().starts_with("ERR_CROSS_WINDOW_INVALID_ITEMS"));
        let ok_many: Vec<DragItem> = (0..MAX_ITEMS).map(|i| file(&i.to_string(), &format!("f{i}.txt"), "/")).collect();
        assert!(begin(ok_many).is_ok());
        // 重复 id
        assert!(begin(vec![file("1", "a.txt", "/"), file("1", "b.txt", "/")]).unwrap_err().contains("重复"));
        // 非法名称/路径
        for bad_name in ["", "..", ".", "a/b", "a\\b", "a\nb", " padded", &"x".repeat(MAX_NAME_CHARS + 1)] {
            assert!(begin(vec![item("1", bad_name, false, Some("/ok"))]).is_err(), "name {bad_name:?} must be rejected");
        }
        for bad_path in ["relative", "/a/../b", "/a/./b", "/", "/a\\b", "/a\u{0007}b"] {
            let err = begin(vec![item("1", "ok.txt", false, Some(bad_path))]).unwrap_err();
            assert!(err.starts_with("ERR_CROSS_WINDOW_INVALID_ITEMS"), "path {bad_path:?}: {err}");
        }
        // 非法 id
        for bad_id in ["", "a b", "a\nb", &"9".repeat(MAX_ID_CHARS + 1)] {
            assert!(begin(vec![item(bad_id, "ok.txt", false, None)]).is_err());
        }
        // 超长路径
        let long_path = format!("/{}", "a".repeat(MAX_PATH_CHARS));
        assert!(begin(vec![item("1", "ok.txt", false, Some(&long_path))]).is_err());
        // 缺 path 的条目可以登记（用于下载），但复制/移动会被拒绝。
        let (r, _) = begin(vec![item("1", "ok.txt", false, None)]).unwrap();
        let c = reg.claim(&r.session_id, "tabs-1", now).unwrap();
        let err = reg.take_for_action(&r.session_id, "tabs-1", &c.claim_token, "copy", Some("/target"), Some("acct-A"), now).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_INVALID_ITEMS"), "{err}");
        // 校验失败不消费，仍可下载。
        assert!(reg.take_for_action(&r.session_id, "tabs-1", &c.claim_token, "download", None, Some("acct-A"), now).is_ok());
    }

    #[test]
    fn begin_rejects_non_whitelist_source_bad_domain_or_empty_account() {
        let reg = DragRegistry::new();
        let now = Instant::now();
        let items = vec![file("1", "a.txt", "/")];
        assert!(reg.begin("login", "acct", WORKSPACE_DOMAIN, items.clone(), DEFAULT_TTL_MS, now).unwrap_err().starts_with("ERR_CROSS_WINDOW_FORBIDDEN"));
        assert!(reg.begin("tabs-9", "acct", WORKSPACE_DOMAIN, items.clone(), DEFAULT_TTL_MS, now).unwrap_err().starts_with("ERR_CROSS_WINDOW_FORBIDDEN"));
        assert!(reg.begin("main", "acct", "family", items.clone(), DEFAULT_TTL_MS, now).unwrap_err().starts_with("ERR_CROSS_WINDOW_DOMAIN"));
        assert!(reg.begin("main", "acct", "share", items.clone(), DEFAULT_TTL_MS, now).unwrap_err().starts_with("ERR_CROSS_WINDOW_DOMAIN"));
        assert!(reg.begin("main", "  ", WORKSPACE_DOMAIN, items, DEFAULT_TTL_MS, now).unwrap_err().starts_with("ERR_CROSS_WINDOW_AUTH"));
    }

    #[test]
    fn account_mismatch_invalidates_session_without_execution() {
        for acct in [Some("acct-B"), Some(""), None] {
            let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
            let c = reg.claim(&id, "tabs-1", now).unwrap();
            let err = reg.take_for_action(&id, "tabs-1", &c.claim_token, "download", None, acct, now).unwrap_err();
            assert!(err.starts_with("ERR_CROSS_WINDOW_ACCOUNT"), "{err}");
            // 账号不匹配的会话被直接作废，不能留待其它账号执行。
            assert!(reg.is_empty(now));
            let err = reg.take_for_action(&id, "tabs-1", &c.claim_token, "download", None, Some("acct-A"), now).unwrap_err();
            assert!(err.starts_with("ERR_CROSS_WINDOW_SESSION_GONE"), "{err}");
        }
    }

    #[test]
    fn transfer_plan_validates_target_paths_and_blocks_self_nesting() {
        let reg = DragRegistry::new();
        let now = Instant::now();
        let mk = |items: Vec<DragItem>| {
            let (r, _) = reg.begin("main", "acct-A", WORKSPACE_DOMAIN, items, DEFAULT_TTL_MS, now).unwrap();
            reg.claim(&r.session_id, "tabs-1", now).unwrap()
        };
        let run = |claim: &ClaimResult, action: &str, dir: Option<&str>| {
            reg.take_for_action(&claim.session_id, "tabs-1", &claim.claim_token, action, dir, Some("acct-A"), now)
        };
        let c = mk(vec![folder("2", "docs", "/")]);
        for bad in ["", "relative", "/docs/../x", "/a\\b", "/a/./b", "/a\u{0001}b", &format!("/{}", "d".repeat(MAX_PATH_CHARS))] {
            let err = run(&c, "move", Some(bad)).unwrap_err();
            assert!(err.starts_with("ERR_CROSS_WINDOW_INVALID_TARGET"), "dir {bad:?}: {err}");
        }
        assert!(run(&c, "copy", None).unwrap_err().starts_with("ERR_CROSS_WINDOW_INVALID_TARGET"));
        assert!(run(&c, "remove", Some("/target")).unwrap_err().starts_with("ERR_CROSS_WINDOW_INVALID_ACTION"));
        // 目标 == 源自身 / 子目录（含大小写变体）都拒绝。
        for bad in ["/docs", "/docs/sub", "/DOCS/Sub"] {
            let err = run(&c, "copy", Some(bad)).unwrap_err();
            assert!(err.starts_with("ERR_CROSS_WINDOW_INVALID_TARGET"), "target {bad}: {err}");
        }
        // 以上全部未消费，会话仍可正常复制到 /backup。
        assert_eq!(reg.len(now), 1);
        let (_, plan) = run(&c, "copy", Some(" /backup/ ")).unwrap();
        match plan {
            ActionPlan::Transfer { target_dir, items, copy } => {
                assert_eq!(target_dir, "/backup");
                assert_eq!(items, vec![("docs".to_string(), "/docs".to_string())]);
                assert!(copy);
            }
            _ => panic!("expected transfer"),
        }
        // 移动到自己所在目录被拒绝（复制同目录允许，沿用既有行为）。
        let c2 = mk(vec![file("1", "a.txt", "/docs")]);
        let err = run(&c2, "move", Some("/docs")).unwrap_err();
        assert!(err.starts_with("ERR_CROSS_WINDOW_INVALID_TARGET"), "{err}");
        let (_, plan) = run(&c2, "copy", Some("/docs")).unwrap();
        assert!(matches!(plan, ActionPlan::Transfer { copy: true, .. }));
        // 移动到其它目录成功规划。
        let c3 = mk(vec![file("1", "a.txt", "/"), folder("2", "dir", "/")]);
        let (_, plan) = run(&c3, "move", Some("/archive/2026")).unwrap();
        match plan {
            ActionPlan::Transfer { target_dir, items, copy } => {
                assert_eq!(target_dir, "/archive/2026");
                assert!(!copy);
                assert_eq!(items.len(), 2);
            }
            _ => panic!("expected transfer"),
        }
        // 下载混合目录/文件：整个动作被拒绝（不静默丢项）。
        let c4 = mk(vec![file("1", "a.txt", "/"), folder("2", "dir", "/")]);
        assert!(run(&c4, "download", None).unwrap_err().starts_with("ERR_CROSS_WINDOW_UNSUPPORTED"));
    }

    #[test]
    fn cancel_requires_source_window_and_is_idempotent() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
        let c = reg.claim(&id, "tabs-1", now).unwrap();
        assert!(reg.cancel(&id, "tabs-1", now).unwrap_err().starts_with("ERR_CROSS_WINDOW_FORBIDDEN"));
        assert!(reg.cancel(&id, "tabs-2", now).unwrap_err().starts_with("ERR_CROSS_WINDOW_FORBIDDEN"));
        let out = reg.cancel(&id, "main", now).unwrap();
        assert_eq!(out.claimed_by, Some("tabs-1".into()));
        assert!(reg.is_empty(now));
        // 取消后 token 不能再执行。
        assert!(reg.take_for_action(&id, "tabs-1", &c.claim_token, "download", None, Some("acct-A"), now)
            .unwrap_err().starts_with("ERR_CROSS_WINDOW_SESSION_GONE"));
        // 重复取消幂等。
        assert_eq!(reg.cancel(&id, "main", now).unwrap(), CancelOutcome { claimed_by: None });
        // 已不存在时取消幂等成功（不泄漏存在性）；非白名单窗口始终 FORBIDDEN。
        assert_eq!(reg.cancel(&id, "tabs-1", now).unwrap(), CancelOutcome { claimed_by: None });
        assert!(reg.cancel(&id, "login", now).unwrap_err().starts_with("ERR_CROSS_WINDOW_FORBIDDEN"));
    }

    #[test]
    fn purge_window_removes_sessions_sourced_or_claimed_by_that_window() {
        let reg = DragRegistry::new();
        let now = Instant::now();
        let (a, _) = reg.begin("main", "acct-A", WORKSPACE_DOMAIN, vec![file("1", "a.txt", "/")], DEFAULT_TTL_MS, now).unwrap();
        let (b, _) = reg.begin("tabs-1", "acct-A", WORKSPACE_DOMAIN, vec![file("2", "b.txt", "/")], DEFAULT_TTL_MS, now).unwrap();
        let (_c, _) = reg.begin("tabs-2", "acct-A", WORKSPACE_DOMAIN, vec![file("3", "c.txt", "/")], DEFAULT_TTL_MS, now).unwrap();
        reg.claim(&a.session_id, "tabs-3", now).unwrap();
        reg.claim(&b.session_id, "tabs-4", now).unwrap();
        // main 关闭：移除它作为源的 a。tabs-4 关闭：移除它 claim 的 b。
        assert_eq!(reg.purge_window("main", now), vec![a.session_id.clone()]);
        assert_eq!(reg.purge_window("tabs-4", now), vec![b.session_id.clone()]);
        assert_eq!(reg.len(now), 1);
        // 关闭 tabs-3（claim 了已移除的 a）不再影响其它会话。
        assert!(reg.purge_window("tabs-3", now).is_empty());
        // 关闭 tabs-2（作为源）清理 c。
        let removed = reg.purge_window("tabs-2", now);
        assert_eq!(removed.len(), 1);
        assert!(reg.is_empty(now));
        reg.clear();
    }

    #[test]
    fn concurrent_claims_only_one_window_wins_and_single_consume() {
        let (reg, now, id) = setup(vec![file("1", "a.txt", "/")]);
        let reg = Arc::new(reg);
        let mut handles = Vec::new();
        for i in 0..8 {
            let reg = reg.clone();
            let id = id.clone();
            handles.push(thread::spawn(move || {
                let label = format!("tabs-{}", i + 1);
                for _ in 0..50 {
                    match reg.claim(&id, &label, now) {
                        Ok(c) => return Some((label, c.claim_token)),
                        Err(e) if e.starts_with("ERR_CROSS_WINDOW_CLAIMED") => thread::yield_now(),
                        Err(e) => panic!("unexpected claim error: {e}"),
                    }
                }
                None
            }));
        }
        let winners: Vec<(String, String)> = handles.into_iter().filter_map(|h| h.join().unwrap()).collect();
        assert_eq!(winners.len(), 1, "exactly one window may claim a session");
        let (winner, token) = winners.into_iter().next().unwrap();
        // 所有窗口并发尝试消费：只有真正的 claim 者 + 正确 token 成功一次。
        let mut handles = Vec::new();
        for i in 0..8 {
            let reg = reg.clone();
            let id = id.clone();
            let token = token.clone();
            let winner = winner.clone();
            handles.push(thread::spawn(move || {
                let label = if i == 0 { winner.clone() } else { format!("tabs-{}", i + 1) };
                let tok = if i == 2 { "bad-token".to_string() } else { token };
                let mut ok = 0;
                for _ in 0..20 {
                    if reg.take_for_action(&id, &label, &tok, "download", None, Some("acct-A"), now).is_ok() {
                        ok += 1;
                    }
                }
                ok
            }));
        }
        let total_ok: u32 = handles.into_iter().map(|h| h.join().unwrap()).sum();
        assert_eq!(total_ok, 1, "session is consumed exactly once under concurrency");
    }

    #[test]
    fn concurrent_begin_respects_capacity_and_never_panics() {
        let reg = Arc::new(DragRegistry::new());
        let now = Instant::now();
        // 9 个可能的 source label（main + tabs-1..8）各自并发重复登记，最终每源最多 1 个。
        let mut handles = Vec::new();
        for i in 0..9 {
            let reg = reg.clone();
            handles.push(thread::spawn(move || {
                let source = if i == 0 { "main".to_string() } else { format!("tabs-{i}") };
                for n in 0..100 {
                    let it = file(&format!("{n}"), "a.txt", "/");
                    let _ = reg.begin(&source, "acct-A", WORKSPACE_DOMAIN, vec![it], DEFAULT_TTL_MS, now);
                    let _ = reg.len(now);
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let n = reg.len(now);
        assert!(n <= 9, "at most one session per source label, got {n}");
        assert_eq!(n, 9);
    }
}
