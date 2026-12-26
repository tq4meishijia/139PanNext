//! 139 云盘「文件夹打包下载」协议层（F03）。
//!
//! 证据等级：**官方生产前端静态代码确认、未真机实测**（见
//! `docs/research/F03-archive-evidence.md`）。本模块只使用从官方 JS 适配器与调用点
//! 读出的字段，不添加任何未经验证的请求字段：
//!
//! * 创建打包：`POST {personal_host}/file/archiveFiles`，请求体
//!   `{"fileIds":[...], "name":"xxx.zip"}`（官方旧接口 `downloadZipPkgReq` 的
//!   `catalogList` / `contentList` 在请求适配器中被合并为 `fileIds`，其余字段丢弃）。
//! * 创建响应：`data.url`（直接可下载的 ZIP 直链，可能为空）与 `data.taskId`
//!   （异步打包任务 ID，可能为空）。
//! * 任务查询：`POST {personal_host}/task/get`，请求体 `{"taskId":"..."}`。新接口响应
//!   `data` 即旧响应里的 `taskResult`：`data.taskInfo.status` 为 `Succeed` / `Failed`
//!   等，成功时 ZIP URL 在 `data.extraData`（JSON 字符串或对象）的 `url` 字段。
//!   为兼容旧响应结构，也接受 `data.taskResult.*` 包裹形式。
//!
//! 本模块不发起网络请求：网络通过注入的闭包完成，因此任务轮询状态机可以被完整单测。

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use serde_json::{json, Value};

use crate::protocol::json_ext::v_str;

/// 官方前端轮询间隔：1000ms。
pub const ARCHIVE_POLL_INTERVAL_MS: u64 = 1000;
/// 客户端自设的打包任务总超时（官方无超时，这里避免无限等待）。
pub const ARCHIVE_TIMEOUT_MS: u64 = 300_000;

/// 官方错误码中表示「文件夹为空 / 文件大小为 0」的四个码。
/// 来源：官方 chunk 调用点对 `downloadZipPkgReq` 失败码的分支。
pub const EMPTY_ARCHIVE_CODES: &[&str] = &["9625", "1809011617", "1909011556", "1909011529"];

/// 打包流程的结构化错误。`code` 固定为 `ERR_ARCHIVE_*`，`message` 为中文可读描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveError {
    pub code: &'static str,
    pub message: String,
}

impl ArchiveError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    /// IPC 字符串：`ERR_ARCHIVE_XXX:中文描述`。
    pub fn ipc(&self) -> String {
        format!("{}:{}", self.code, self.message)
    }
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.code, self.message)
    }
}

impl std::error::Error for ArchiveError {}

/// 对官方确认的「空文件夹 / 0 字节」错误码给出统一中文提示。
pub fn friendly_archive_error(code: &str) -> Option<&'static str> {
    let c = code.trim();
    if EMPTY_ARCHIVE_CODES.contains(&c) {
        Some("文件夹为空或所选内容大小为 0，无法打包下载")
    } else {
        None
    }
}

pub fn is_http_url(s: &str) -> bool {
    let s = s.trim();
    (s.starts_with("https://") || s.starts_with("http://")) && s.len() > 8
}

/// 构造 `/file/archiveFiles` 请求体。字段严格只有 `fileIds` 与 `name`。
pub fn build_archive_request(file_ids: &[String], name: &str) -> Result<Value, ArchiveError> {
    let mut ids: Vec<String> = Vec::new();
    for raw in file_ids {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        if !ids.iter().any(|x| x == id) {
            ids.push(id.to_string());
        }
    }
    if ids.is_empty() {
        return Err(ArchiveError::new("ERR_ARCHIVE_EMPTY", "未选择要打包下载的文件或文件夹"));
    }
    let name = name.trim();
    if name.is_empty() {
        return Err(ArchiveError::new("ERR_ARCHIVE_NAME", "打包文件名不能为空"));
    }
    Ok(json!({ "fileIds": ids, "name": name }))
}

/// `/file/archiveFiles` 响应中可用的部分。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArchiveTicket {
    /// 可直接交给 aria2 的 ZIP 直链（仅 http/https）。
    pub url: Option<String>,
    /// 服务端异步打包任务 ID。
    pub task_id: Option<String>,
}

fn non_empty_str(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { None } else { Some(t.to_string()) }
        }
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// 从 `/file/archiveFiles` 响应中读取 ZIP 直链与任务 ID。响应为空或两者皆缺时返回空票据，
/// 由调用方决定报 `ERR_ARCHIVE_NO_TASK`。
pub fn extract_ticket(resp: &Value) -> ArchiveTicket {
    let data = resp.get("data").filter(|d| d.is_object());
    let raw_url = data.and_then(|d| non_empty_str(d.get("url")))
        .or_else(|| data.and_then(|d| non_empty_str(d.get("downloadURL"))));
    let url = raw_url.filter(|u| is_http_url(u));
    let task_id = data.and_then(|d| non_empty_str(d.get("taskId")))
        .or_else(|| data.and_then(|d| data_task_nested(d).and_then(|t| non_empty_str(t.get("taskId")))));
    ArchiveTicket { url, task_id }
}

/// 新接口 `data` 即 `taskResult`（含 `taskInfo` / `extraData`）；兼容旧包裹 `data.taskResult`。
fn data_task_nested(d: &Value) -> Option<&Value> {
    match d.get("taskResult") {
        Some(v) if v.is_object() => Some(v),
        _ => Some(d),
    }
}

/// `task/get` 响应的解释结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskQueryResult {
    /// 任务仍在生成中（或服务端返回「处理中」状态）。
    Pending { progress: Option<u32> },
    /// 任务成功；`url` 为 `None` 表示服务端未返回可用链接。
    Succeeded { url: Option<String> },
    /// 任务失败或取消；`code` 为服务端错误码，`message` 为服务端描述或空串。
    Failed { code: String, message: String },
}

fn parse_progress(info: &Value) -> Option<u32> {
    let raw = info.get("progress").or_else(|| info.get("rate")).or_else(|| info.get("percent"));
    match raw {
        Some(Value::Number(n)) => n.as_f64().map(|f| f.clamp(0.0, 100.0).round() as u32),
        Some(Value::String(s)) => s.trim().trim_end_matches('%').parse::<f64>().ok().map(|f| f.clamp(0.0, 100.0).round() as u32),
        _ => None,
    }
}

fn first_text(info: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = info.get(*k) {
            match s {
                Value::String(t) if !t.trim().is_empty() => return t.trim().to_string(),
                Value::Number(n) => return n.to_string(),
                _ => {}
            }
        }
    }
    String::new()
}

/// 解析 `POST {personal_host}/task/get` 的完整响应。
pub fn interpret_task_get(resp: &Value) -> Result<TaskQueryResult, ArchiveError> {
    let data = resp.get("data").filter(|d| d.is_object())
        .ok_or_else(|| ArchiveError::new("ERR_ARCHIVE_BAD_RESPONSE", "打包任务查询响应缺少 data 字段"))?;
    let result = match data.get("taskResult") {
        Some(v) if v.is_object() => v,
        _ => data,
    };
    let info = result.get("taskInfo").filter(|v| v.is_object()).unwrap_or(result);
    let status = v_str(info.get("status"));
    if status.is_empty() {
        return Err(ArchiveError::new("ERR_ARCHIVE_BAD_RESPONSE", "打包任务查询响应缺少任务状态"));
    }
    let st = status.to_ascii_lowercase();
    if st == "succeed" || st == "success" || st == "finished" {
        let extra_raw = result.get("extraData").or_else(|| info.get("extraData"));
        let url = parse_extra_url(extra_raw);
        return Ok(TaskQueryResult::Succeeded { url });
    }
    if st == "failed" || st == "fail" || st == "error" {
        let code = first_text(info, &["code", "errorCode", "errCode"]);
        let message = first_text(info, &["message", "msg", "desc", "description", "errorMsg", "errorMessage"]);
        return Ok(TaskQueryResult::Failed { code, message });
    }
    if st == "canceled" || st == "cancelled" || st == "cancel" {
        return Ok(TaskQueryResult::Failed { code: "CANCELED".into(), message: "服务端打包任务已取消".into() });
    }
    Ok(TaskQueryResult::Pending { progress: parse_progress(info) })
}

/// `extraData` 可能是 JSON 字符串或对象，成功时取其中的 `url`（仅 http/https）。
fn parse_extra_url(extra: Option<&Value>) -> Option<String> {
    let v = extra?;
    let owned: Value;
    let obj: &Value = match v {
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() { return None; }
            owned = serde_json::from_str::<Value>(t).ok()?;
            &owned
        }
        Value::Object(_) => v,
        _ => return None,
    };
    let url = non_empty_str(obj.get("url")).filter(|u| is_http_url(u))?;
    Some(url)
}

/// 轮询状态机的一步结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PollAction {
    /// 已获得可用的 ZIP 直链。
    Ready(String),
    /// 不可恢复的失败（含取消、缺链接、服务端失败）。
    Failed(ArchiveError),
    /// 继续等待指定时长。
    Wait(Duration),
    /// 超过总时限。
    Timeout(ArchiveError),
}

/// 纯状态机：不读时钟、不睡眠，所有输入由调用方给出，便于确定性单测。
#[derive(Debug, Clone)]
pub struct ArchivePollState {
    pub task_id: String,
    pub interval: Duration,
    pub deadline_ms: i64,
    pub timeout_secs: u64,
    pub polls: u32,
    pub last_progress: Option<u32>,
    pub last_error: Option<String>,
}

impl ArchivePollState {
    pub fn new(task_id: impl Into<String>, interval: Duration, timeout_ms: u64, now_ms: i64) -> Self {
        Self {
            task_id: task_id.into(),
            interval,
            deadline_ms: now_ms.saturating_add(timeout_ms as i64),
            timeout_secs: timeout_ms / 1000,
            polls: 0,
            last_progress: None,
            last_error: None,
        }
    }

    fn timeout_error(&self) -> ArchiveError {
        let mut msg = format!("打包任务在 {} 秒内未完成，请稍后重试或减少所选文件数量", self.timeout_secs);
        if let Some(p) = self.last_progress {
            msg.push_str(&format!("（最后进度 {p}%）"));
        }
        if let Some(e) = &self.last_error {
            msg.push_str(&format!("（最后一次查询错误：{e}）"));
        }
        ArchiveError::new("ERR_ARCHIVE_TIMEOUT", msg)
    }

    /// 应用一次查询结果（或一次网络错误）与当前时间。
    ///
    /// * `result`：`Ok(task/get 响应)` 或 `Err(网络/传输层错误文本)`（暂态错误，重试至超时）。
    /// * `canceled`：用户是否已请求取消。
    pub fn apply(&mut self, result: Result<&Value, &str>, now_ms: i64, canceled: bool) -> PollAction {
        if canceled {
            return PollAction::Failed(ArchiveError::new("ERR_ARCHIVE_CANCELED", "已取消打包下载"));
        }
        match result {
            Ok(resp) => match interpret_task_get(resp) {
                Ok(TaskQueryResult::Succeeded { url }) => match url {
                    Some(u) => PollAction::Ready(u),
                    None => PollAction::Failed(ArchiveError::new(
                        "ERR_ARCHIVE_NO_URL",
                        "打包任务已完成，但服务端未返回可用的下载地址（链接可能已过期，请重试）",
                    )),
                },
                Ok(TaskQueryResult::Failed { code, message }) => {
                    PollAction::Failed(task_failed_error(&code, &message))
                }
                Ok(TaskQueryResult::Pending { progress }) => {
                    if progress.is_some() {
                        self.last_progress = progress;
                    }
                    if now_ms >= self.deadline_ms {
                        return PollAction::Timeout(self.timeout_error());
                    }
                    self.polls = self.polls.saturating_add(1);
                    PollAction::Wait(self.interval)
                }
                Err(e) => PollAction::Failed(e),
            },
            Err(net) => {
                let net = net.trim();
                if !net.is_empty() {
                    self.last_error = Some(net.to_string());
                }
                if now_ms >= self.deadline_ms {
                    return PollAction::Timeout(self.timeout_error());
                }
                self.polls = self.polls.saturating_add(1);
                PollAction::Wait(self.interval)
            }
        }
    }
}

/// 把服务端任务失败转换为带错误码与（若有）官方中文提示的 `ArchiveError`。
pub fn task_failed_error(code: &str, message: &str) -> ArchiveError {
    let code = code.trim();
    let message = message.trim();
    let mut parts: Vec<String> = Vec::new();
    if let Some(friendly) = friendly_archive_error(code) {
        parts.push(friendly.to_string());
    }
    if !message.is_empty() {
        parts.push(message.to_string());
    }
    if friendly_archive_error(code).is_none() {
        parts.push("服务端打包失败".to_string());
    }
    let mut msg = parts.join("：");
    if !code.is_empty() {
        msg.push_str(&format!("（错误码 {code}）"));
    }
    ArchiveError::new("ERR_ARCHIVE_FAILED", msg)
}

/// 传输层结果：网络类错误允许重试到总超时；业务/鉴权类错误立即失败。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveTransport {
    Transient(String),
    Fatal(String),
}

/// 轮询闭包返回的 future 类型（任务查询）。
pub type ArchivePollFuture = Pin<Box<dyn Future<Output = Result<Value, ArchiveTransport>> + Send>>;
/// 睡眠闭包返回的 future 类型。
pub type ArchiveSleepFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

/// 通用轮询驱动：查询 → 状态机 → 等待/返回。
///
/// * `poll(task_id)` 执行一次 `task/get`，网络类错误返回 `Transient`，其它错误 `Fatal`。
/// * `sleep(duration)` 等待一轮；真实实现用 `tokio::time::sleep`，单测用立即完成的 future。
/// * `canceled()` 返回用户是否已请求取消（每轮查询前与等待后都会检查）。
pub async fn drive_archive_poll<P, S, C>(
    mut state: ArchivePollState,
    mut poll: P,
    mut sleep: S,
    canceled: C,
) -> Result<String, ArchiveError>
where
    P: FnMut(String) -> ArchivePollFuture,
    S: FnMut(Duration) -> ArchiveSleepFuture,
    C: Fn() -> bool,
{
    loop {
        if canceled() {
            return Err(ArchiveError::new("ERR_ARCHIVE_CANCELED", "已取消打包下载"));
        }
        let resp = poll(state.task_id.clone()).await;
        let action = match &resp {
            Ok(v) => state.apply(Ok(v), crate::protocol::now_ms(), false),
            Err(ArchiveTransport::Transient(msg)) => state.apply(Err(msg.as_str()), crate::protocol::now_ms(), false),
            Err(ArchiveTransport::Fatal(msg)) => PollAction::Failed(ArchiveError::new("ERR_ARCHIVE_FAILED", msg.clone())),
        };
        match action {
            PollAction::Ready(url) => return Ok(url),
            PollAction::Failed(e) | PollAction::Timeout(e) => return Err(e),
            PollAction::Wait(d) => {
                sleep(d).await;
                if canceled() {
                    return Err(ArchiveError::new("ERR_ARCHIVE_CANCELED", "已取消打包下载"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn build_request_contains_only_verified_fields() {
        let body = build_archive_request(&ids(&["dir-1", "file-2"]), "资料.zip").unwrap();
        let obj = body.as_object().unwrap();
        let keys: Vec<&str> = obj.keys().map(|s| s.as_str()).collect();
        assert_eq!(keys, vec!["fileIds", "name"], "只允许官方适配器确认的两个字段");
        assert_eq!(obj["fileIds"], json!(["dir-1", "file-2"]));
        assert_eq!(obj["name"], "资料.zip");
        // 不得出现旧接口字段或臆造字段
        for forbidden in ["catalogList", "contentList", "zipFileName", "recursive", "savePath", "password"] {
            assert!(!obj.contains_key(forbidden), "不应包含未确认字段 {forbidden}");
        }
    }

    #[test]
    fn build_request_trims_and_dedupes_ids_keeping_order() {
        let body = build_archive_request(&ids(&[" b ", "a", "b", "", "  "]), "x.zip").unwrap();
        assert_eq!(body["fileIds"], json!(["b", "a"]));
    }

    #[test]
    fn build_request_rejects_empty_ids_and_empty_name() {
        let e = build_archive_request(&[], "x.zip").unwrap_err();
        assert_eq!(e.code, "ERR_ARCHIVE_EMPTY");
        assert!(e.ipc().starts_with("ERR_ARCHIVE_EMPTY:"));
        let e = build_archive_request(&ids(&["", " "]), "x.zip").unwrap_err();
        assert_eq!(e.code, "ERR_ARCHIVE_EMPTY");
        let e = build_archive_request(&ids(&["a"]), "  ").unwrap_err();
        assert_eq!(e.code, "ERR_ARCHIVE_NAME");
    }

    #[test]
    fn ticket_prefers_direct_url_and_keeps_task_id() {
        let resp = json!({"code":"0000","data":{"url":"https://dl.example.com/a.zip?sig=1","taskId":"t-9"}});
        let t = extract_ticket(&resp);
        assert_eq!(t.url.as_deref(), Some("https://dl.example.com/a.zip?sig=1"));
        assert_eq!(t.task_id.as_deref(), Some("t-9"));
    }

    #[test]
    fn ticket_task_id_only_and_empty_url() {
        let t = extract_ticket(&json!({"data":{"url":"","taskId":"t-1"}}));
        assert!(t.url.is_none());
        assert_eq!(t.task_id.as_deref(), Some("t-1"));
        // 非 http(s) 的 url 不能交给 aria2
        let t = extract_ticket(&json!({"data":{"url":"ftp://x/a.zip","taskId":"t-2"}}));
        assert!(t.url.is_none());
        assert_eq!(t.task_id.as_deref(), Some("t-2"));
    }

    #[test]
    fn ticket_url_only_and_missing_data() {
        let t = extract_ticket(&json!({"code":"0000","data":{"url":"https://dl.example.com/x.zip"}}));
        assert!(t.url.is_some());
        assert!(t.task_id.is_none());
        let t = extract_ticket(&json!({"code":"0000"}));
        assert_eq!(t, ArchiveTicket::default());
        let t = extract_ticket(&json!({"data":{"url":"  ","taskId":"  "}}));
        assert_eq!(t, ArchiveTicket::default());
        let t = extract_ticket(&Value::Null);
        assert_eq!(t, ArchiveTicket::default());
    }

    #[test]
    fn ticket_numeric_task_id_is_accepted() {
        let t = extract_ticket(&json!({"data":{"taskId":12345}}));
        assert_eq!(t.task_id.as_deref(), Some("12345"));
    }

    #[test]
    fn task_get_pending_keeps_progress() {
        let r = interpret_task_get(&json!({"data":{"taskInfo":{"taskId":"t-1","status":"Running","progress":42}}})).unwrap();
        assert_eq!(r, TaskQueryResult::Pending { progress: Some(42) });
        // 无进度字段也可判定处理中
        let r = interpret_task_get(&json!({"data":{"taskInfo":{"status":"Pending"}}})).unwrap();
        assert_eq!(r, TaskQueryResult::Pending { progress: None });
        // 字符串百分比
        let r = interpret_task_get(&json!({"data":{"taskInfo":{"status":"running","progress":"37%"}}})).unwrap();
        assert_eq!(r, TaskQueryResult::Pending { progress: Some(37) });
    }

    #[test]
    fn task_get_succeed_url_from_json_string_extra_data() {
        // 新接口：data 即 taskResult，extraData 是 JSON 字符串（官方 chunk 的 JSON.parse(...extraData).url）
        let resp = json!({"data":{
            "taskInfo":{"taskId":"t-1","status":"Succeed"},
            "extraData":"{\"url\":\"https://dl.example.com/zip/a.zip?sign=x\"}"
        }});
        assert_eq!(
            interpret_task_get(&resp).unwrap(),
            TaskQueryResult::Succeeded { url: Some("https://dl.example.com/zip/a.zip?sign=x".into()) }
        );
    }

    #[test]
    fn task_get_succeed_url_from_object_extra_data_and_legacy_wrapper() {
        let resp = json!({"data":{"taskInfo":{"status":"succeed"},"extraData":{"url":"https://dl.example.com/b.zip"}}});
        assert_eq!(
            interpret_task_get(&resp).unwrap(),
            TaskQueryResult::Succeeded { url: Some("https://dl.example.com/b.zip".into()) }
        );
        // 兼容旧包裹 data.taskResult
        let legacy = json!({"data":{"taskResult":{"taskInfo":{"status":"Succeed"},"extraData":"{\"url\":\"https://dl.example.com/c.zip\"}"}}});
        assert_eq!(
            interpret_task_get(&legacy).unwrap(),
            TaskQueryResult::Succeeded { url: Some("https://dl.example.com/c.zip".into()) }
        );
    }

    #[test]
    fn task_get_succeed_without_url_or_with_non_http_url_yields_none() {
        for extra in [json!(null), json!(""), json!("not-json"), json!("{}"), json!({"url":"ftp://x/y.zip"}), json!({"url":"  "})] {
            let resp = json!({"data":{"taskInfo":{"status":"Succeed"},"extraData":extra}});
            assert_eq!(interpret_task_get(&resp).unwrap(), TaskQueryResult::Succeeded { url: None }, "extra={extra}");
        }
        // extraData 缺失
        let resp = json!({"data":{"taskInfo":{"status":"Succeed"}}});
        assert_eq!(interpret_task_get(&resp).unwrap(), TaskQueryResult::Succeeded { url: None });
    }

    #[test]
    fn task_get_failed_reads_code_and_message() {
        let resp = json!({"data":{"taskInfo":{"status":"Failed","code":"1010000501","message":"超出单次下载限制"}}});
        assert_eq!(
            interpret_task_get(&resp).unwrap(),
            TaskQueryResult::Failed { code: "1010000501".into(), message: "超出单次下载限制".into() }
        );
        // 数字错误码
        let resp = json!({"data":{"taskInfo":{"status":"Failed","code":1909011556,"msg":"文件异常"}}});
        assert_eq!(
            interpret_task_get(&resp).unwrap(),
            TaskQueryResult::Failed { code: "1909011556".into(), message: "文件异常".into() }
        );
        let resp = json!({"data":{"taskInfo":{"status":"Failed"}}});
        assert_eq!(interpret_task_get(&resp).unwrap(), TaskQueryResult::Failed { code: "".into(), message: "".into() });
    }

    #[test]
    fn task_get_canceled_and_malformed() {
        let r = interpret_task_get(&json!({"data":{"taskInfo":{"status":"Canceled"}}})).unwrap();
        assert!(matches!(r, TaskQueryResult::Failed { ref code, .. } if code == "CANCELED"));
        let e = interpret_task_get(&json!({"code":"0000"})).unwrap_err();
        assert_eq!(e.code, "ERR_ARCHIVE_BAD_RESPONSE");
        let e = interpret_task_get(&json!({"data":{"taskInfo":{}}})).unwrap_err();
        assert_eq!(e.code, "ERR_ARCHIVE_BAD_RESPONSE");
        let e = interpret_task_get(&Value::Null).unwrap_err();
        assert_eq!(e.code, "ERR_ARCHIVE_BAD_RESPONSE");
    }

    #[test]
    fn friendly_codes_map_to_empty_or_zero_size_message() {
        for c in EMPTY_ARCHIVE_CODES {
            assert!(friendly_archive_error(c).unwrap().contains("文件夹为空"));
        }
        assert!(friendly_archive_error("1010000501").is_none());
    }

    #[test]
    fn failed_task_error_includes_service_message_and_hint() {
        let e = task_failed_error("1010000501", "超出单次下载限制");
        assert_eq!(e.code, "ERR_ARCHIVE_FAILED");
        assert!(e.message.contains("超出单次下载限制"));
        assert!(e.message.contains("1010000501"));
        let e2 = task_failed_error("9625", "");
        assert!(e2.message.contains("文件夹为空或所选内容大小为 0"));
        assert!(e2.message.contains("9625"));
        let e3 = task_failed_error("", "");
        assert!(e3.message.contains("服务端打包失败"));
    }

    fn pending(progress: u32) -> Value {
        json!({"data":{"taskInfo":{"status":"Running","progress":progress}}})
    }
    fn succeed(url: &str) -> Value {
        json!({"data":{"taskInfo":{"status":"Succeed"},"extraData":json!({"url":url}).to_string()}})
    }

    #[test]
    fn state_pending_then_ready() {
        let mut st = ArchivePollState::new("t-1", Duration::from_millis(1000), 300_000, 1_000);
        let a = st.apply(Ok(&pending(10)), 1_000, false);
        assert_eq!(a, PollAction::Wait(Duration::from_millis(1000)));
        assert_eq!(st.polls, 1);
        assert_eq!(st.last_progress, Some(10));
        let a = st.apply(Ok(&pending(60)), 2_000, false);
        assert_eq!(a, PollAction::Wait(Duration::from_millis(1000)));
        assert_eq!(st.last_progress, Some(60));
        let ok = succeed("https://dl.example.com/a.zip");
        let a = st.apply(Ok(&ok), 3_000, false);
        assert_eq!(a, PollAction::Ready("https://dl.example.com/a.zip".into()));
        assert_eq!(st.polls, 2);
    }

    #[test]
    fn state_failure_is_terminal() {
        let mut st = ArchivePollState::new("t-1", Duration::from_millis(1000), 300_000, 0);
        let fail = json!({"data":{"taskInfo":{"status":"Failed","code":"1010000501","message":"超出单次下载限制"}}});
        match st.apply(Ok(&fail), 10, false) {
            PollAction::Failed(e) => {
                assert_eq!(e.code, "ERR_ARCHIVE_FAILED");
                assert!(e.message.contains("超出单次下载限制"));
            }
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[test]
    fn state_succeeded_without_url_fails_no_url() {
        let mut st = ArchivePollState::new("t-1", Duration::from_millis(1000), 300_000, 0);
        let ok_no_url = json!({"data":{"taskInfo":{"status":"Succeed"}}});
        match st.apply(Ok(&ok_no_url), 10, false) {
            PollAction::Failed(e) => assert_eq!(e.code, "ERR_ARCHIVE_NO_URL"),
            other => panic!("expected NO_URL, got {other:?}"),
        }
    }

    #[test]
    fn state_cancel_wins_over_success_and_pending() {
        let mut st = ArchivePollState::new("t-1", Duration::from_millis(1000), 300_000, 0);
        let ok = succeed("https://dl.example.com/a.zip");
        match st.apply(Ok(&ok), 10, true) {
            PollAction::Failed(e) => assert_eq!(e.code, "ERR_ARCHIVE_CANCELED"),
            other => panic!("expected CANCELED, got {other:?}"),
        }
        match st.apply(Ok(&pending(1)), 10, true) {
            PollAction::Failed(e) => assert_eq!(e.code, "ERR_ARCHIVE_CANCELED"),
            other => panic!("expected CANCELED, got {other:?}"),
        }
    }

    #[test]
    fn state_timeout_after_deadline_with_progress_and_last_error() {
        let mut st = ArchivePollState::new("t-1", Duration::from_millis(1000), 5_000, 1_000);
        assert!(matches!(st.apply(Ok(&pending(30)), 2_000, false), PollAction::Wait(_)));
        assert!(matches!(st.apply(Err("connection reset"), 3_000, false), PollAction::Wait(_)));
        assert_eq!(st.last_error.as_deref(), Some("connection reset"));
        // 未到 deadline 仍等待
        assert!(matches!(st.apply(Ok(&pending(40)), 5_999, false), PollAction::Wait(_)));
        match st.apply(Ok(&pending(40)), 6_000, false) {
            PollAction::Timeout(e) => {
                assert_eq!(e.code, "ERR_ARCHIVE_TIMEOUT");
                assert!(e.message.contains("5 秒"));
                assert!(e.message.contains("40%"));
                assert!(e.message.contains("connection reset"));
            }
            other => panic!("expected Timeout, got {other:?}"),
        }
    }

    #[test]
    fn state_transient_errors_retry_until_deadline() {
        let mut st = ArchivePollState::new("t-1", Duration::from_millis(1000), 3_000, 0);
        assert_eq!(st.apply(Err("timeout"), 0, false), PollAction::Wait(Duration::from_millis(1000)));
        assert_eq!(st.apply(Err("timeout"), 1_000, false), PollAction::Wait(Duration::from_millis(1000)));
        assert_eq!(st.apply(Err("timeout"), 2_000, false), PollAction::Wait(Duration::from_millis(1000)));
        match st.apply(Err("timeout"), 3_000, false) {
            PollAction::Timeout(e) => assert_eq!(e.code, "ERR_ARCHIVE_TIMEOUT"),
            other => panic!("expected Timeout, got {other:?}"),
        }
        // 中途恢复成功
        let mut st2 = ArchivePollState::new("t-2", Duration::from_millis(1000), 3_000, 0);
        assert!(matches!(st2.apply(Err("dns"), 0, false), PollAction::Wait(_)));
        let ok = succeed("https://dl.example.com/ok.zip");
        assert_eq!(st2.apply(Ok(&ok), 1_000, false), PollAction::Ready("https://dl.example.com/ok.zip".into()));
    }

    // ---------- drive_archive_poll（注入闭包，不联网、不真实等待） ----------

    fn ok_poll(resp: Value) -> ArchivePollFuture {
        Box::pin(async move { Ok(resp) })
    }
    fn instant_sleep() -> ArchiveSleepFuture {
        Box::pin(async {})
    }

    #[tokio::test]
    async fn drive_polls_until_ready() {
        let calls = std::cell::Cell::new(0u32);
        let st = ArchivePollState::new("t-1", Duration::from_millis(1), 60_000, crate::protocol::now_ms());
        let url = drive_archive_poll(
            st,
            |tid| {
                assert_eq!(tid, "t-1");
                let n = calls.get() + 1;
                calls.set(n);
                if n < 3 { ok_poll(pending(20 * n)) } else { ok_poll(succeed("https://dl.example.com/done.zip")) }
            },
            |_d| instant_sleep(),
            || false,
        )
        .await
        .unwrap();
        assert_eq!(url, "https://dl.example.com/done.zip");
        assert_eq!(calls.get(), 3, "pending 两次后成功：恰好查询 3 次任务状态");
    }

    #[tokio::test]
    async fn drive_returns_failed_when_task_fails() {
        let st = ArchivePollState::new("t-2", Duration::from_millis(1), 60_000, crate::protocol::now_ms());
        let err = drive_archive_poll(
            st,
            |_tid| ok_poll(json!({"data":{"taskInfo":{"status":"Failed","code":"9625"}}})),
            |_d| instant_sleep(),
            || false,
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "ERR_ARCHIVE_FAILED");
        assert!(err.message.contains("文件夹为空"));
    }

    #[tokio::test]
    async fn drive_times_out_with_zero_budget() {
        let st = ArchivePollState::new("t-3", Duration::from_millis(1), 0, crate::protocol::now_ms());
        let err = drive_archive_poll(st, |_tid| ok_poll(pending(5)), |_d| instant_sleep(), || false)
            .await
            .unwrap_err();
        assert_eq!(err.code, "ERR_ARCHIVE_TIMEOUT");
    }

    #[tokio::test]
    async fn drive_cancel_before_first_poll_never_calls_poll() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let st = ArchivePollState::new("t-4", Duration::from_millis(1), 60_000, crate::protocol::now_ms());
        let flag = AtomicBool::new(true);
        let mut called = false;
        let err = drive_archive_poll(
            st,
            |_tid| {
                called = true;
                ok_poll(succeed("https://dl.example.com/x.zip"))
            },
            |_d| instant_sleep(),
            || flag.load(Ordering::SeqCst),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "ERR_ARCHIVE_CANCELED");
        assert!(!called, "取消后不应再发起轮询");
    }

    #[tokio::test]
    async fn drive_cancel_during_wait_stops_polling() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let st = ArchivePollState::new("t-5", Duration::from_millis(1), 60_000, crate::protocol::now_ms());
        let flag = AtomicBool::new(false);
        let flag_ref = &flag;
        let polls = std::cell::Cell::new(0);
        let err = drive_archive_poll(
            st,
            |_tid| {
                polls.set(polls.get() + 1);
                ok_poll(pending(1))
            },
            |_d| {
                flag_ref.store(true, Ordering::SeqCst);
                instant_sleep()
            },
            || flag.load(Ordering::SeqCst),
        )
        .await
        .unwrap_err();
        assert_eq!(err.code, "ERR_ARCHIVE_CANCELED");
        assert_eq!(polls.get(), 1, "第一次等待期间用户取消，不应再发第二次查询");
    }

    #[tokio::test]
    async fn drive_fatal_transport_error_fails_fast_and_transient_retries() {
        let st = ArchivePollState::new("t-6", Duration::from_millis(1), 60_000, crate::protocol::now_ms());
        let err = drive_archive_poll(
            st,
            |_tid| Box::pin(async { Err(ArchiveTransport::Fatal("ERR_AUTH_EXPIRED:登录已过期".into())) }) as ArchivePollFuture,
            |_d| instant_sleep(),
            || false,
        )
        .await
        .unwrap_err();
        assert!(err.ipc().contains("ERR_AUTH_EXPIRED"));

        let st = ArchivePollState::new("t-7", Duration::from_millis(1), 60_000, crate::protocol::now_ms());
        let n = std::cell::Cell::new(0u32);
        let url = drive_archive_poll(
            st,
            |_tid| {
                n.set(n.get() + 1);
                if n.get() == 1 {
                    Box::pin(async { Err(ArchiveTransport::Transient("network blip".into())) }) as ArchivePollFuture
                } else {
                    ok_poll(succeed("https://dl.example.com/retry-ok.zip"))
                }
            },
            |_d| instant_sleep(),
            || false,
        )
        .await
        .unwrap();
        assert_eq!(url, "https://dl.example.com/retry-ok.zip");
        assert_eq!(n.get(), 2);
    }
}
