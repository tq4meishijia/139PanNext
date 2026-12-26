//! 文件夹打包下载（F03）的命令层编排。
//!
//! 流程：校验目标目录 → 向 `/file/archiveFiles` 申请服务端打包 → 若未直接返回 ZIP
//! 直链则轮询 `/task/get` 至成功/失败/超时/取消 → 把最终 ZIP 直链交给既有 aria2 队列
//! （进度、通知、持久化元数据全部复用既有下载引擎）。
//!
//! 证据等级：接口字段来自官方生产前端静态代码（见 `protocol::archive` 与
//! `docs/research/F03-archive-evidence.md`），尚未用真实账号实测。

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::json;
use tauri::State;

use crate::aria2::{ArchiveRef, DownloadMeta};
use crate::path_utils::{sanitize_download_name, unique_download_name, validate_dir_common};
use crate::protocol::archive::{
    build_archive_request, drive_archive_poll, extract_ticket, ArchiveError, ArchivePollFuture,
    ArchivePollState, ArchiveSleepFuture, ArchiveTransport, ARCHIVE_POLL_INTERVAL_MS,
    ARCHIVE_TIMEOUT_MS, EMPTY_ARCHIVE_CODES,
};
use crate::protocol::client::CmccClient;
use crate::protocol::{to_ipc_err, ApiError, ApiErrorKind};
use crate::state::AppState;
use crate::types::{AddDownloadsResult, DownloadSourceKind, FileItem};

// ---------------------------------------------------------------------------
// 取消登记表：request_id → 取消标志。取消只影响「仍在打包/轮询中」的请求，
// 不会触碰 aria2 已接管的下载任务（那些走 pause/remove 既有流程）。
// ---------------------------------------------------------------------------

static PENDING: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();

fn pending() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    PENDING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 请求结束时仅清理自己登记的那一条（同一 request_id 被新请求复用时不得误删新标志）。
struct PendingGuard {
    request_id: String,
    flag: Arc<AtomicBool>,
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        let mut map = pending().lock();
        let mine = map.get(&self.request_id).map(|f| Arc::ptr_eq(f, &self.flag)).unwrap_or(false);
        if mine {
            map.remove(&self.request_id);
        }
    }
}

/// 取消一个仍在打包/等待服务端任务的打包下载请求。
/// 返回 `true` 表示找到了对应的进行中请求并已通知取消；`false` 表示请求已结束或不存在。
#[tauri::command(rename_all = "camelCase")]
pub async fn cancel_archive_download(request_id: String) -> bool {
    let id = request_id.trim();
    if id.is_empty() {
        return false;
    }
    let flag = pending().lock().get(id).cloned();
    match flag {
        Some(f) => {
            f.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
}

/// 测试/诊断用：当前仍在打包中的请求数。
pub fn pending_archive_count() -> usize {
    pending().lock().len()
}

// ---------------------------------------------------------------------------
// 命名与元数据
// ---------------------------------------------------------------------------

/// 生成有意义的 ZIP 文件名（单文件夹 `资料.zip`，多项 `资料等3项.zip`），并做路径/非法字符清洗。
pub(crate) fn archive_zip_name(items: &[FileItem]) -> String {
    let first = items
        .first()
        .map(|i| sanitize_download_name(i.name.trim()))
        .unwrap_or_else(|| "download".to_string());
    let base = if items.len() <= 1 {
        first
    } else {
        format!("{}等{}项", first, items.len())
    };
    sanitize_download_name(&format!("{base}.zip"))
}

/// 构造打包任务的 aria2 元数据：保存完整选择（file_ids + zip_name），以便下载失败/链接过期重试时
/// 重新向服务端申请一个新的 ZIP 直链。
pub(crate) fn build_archive_meta(
    url: String,
    dir: String,
    out: String,
    file_ids: Vec<String>,
    zip_name: String,
    now_ms: i64,
) -> DownloadMeta {
    DownloadMeta {
        source_kind: DownloadSourceKind::Cloud,
        remote_path: None,
        cloud_item: None,
        cloud_domain: Some("personal_new".to_string()),
        url,
        dir,
        out,
        created_at_ms: now_ms,
        archive: Some(ArchiveRef { file_ids, zip_name }),
        // F07：打包任务同样由 add_with_meta/add_download 按当前账号补齐，这里保持空串由调用链打标。
        account_key: String::new(),
    }
}

fn domain_error(domain: &str) -> String {
    ArchiveError::new(
        "ERR_ARCHIVE_DOMAIN",
        format!("打包下载目前仅支持个人云新版（personal_new），当前云盘域为 {domain}，请切换后重试"),
    )
    .ipc()
}

// ---------------------------------------------------------------------------
// 协议调用
// ---------------------------------------------------------------------------

/// 创建阶段错误映射：业务错误原样透传服务端消息（会员/配额/大小限制等），
/// 官方确认的「空文件夹/0 字节」错误码补充中文提示。
fn archive_create_err(e: ApiError) -> String {
    if e.kind == ApiErrorKind::Business {
        let msg = &e.message;
        if let Some(code) = EMPTY_ARCHIVE_CODES.iter().find(|c| msg.contains(**c)) {
            return format!(
                "ERR_ARCHIVE_EMPTY:文件夹为空或所选内容大小为 0，无法打包下载（错误码 {code}；服务端：{msg}）"
            );
        }
        return to_ipc_err(e);
    }
    to_ipc_err(e)
}

fn archive_poll_future(client: CmccClient, url: String, task_id: String) -> ArchivePollFuture {
    Box::pin(async move {
        // 内层错误映射为「暂态网络错误 / 业务或鉴权致命错误」。
        let resp = client
            .signed_post(&url, Some(json!({ "taskId": task_id })), "打包任务查询", 30)
            .await;
        match resp {
            Ok(v) => Ok(v),
            Err(e) if e.kind == ApiErrorKind::Network => Err(ArchiveTransport::Transient(e.message)),
            Err(e) => Err(ArchiveTransport::Fatal(to_ipc_err(e))),
        }
    })
}

/// 向服务端申请打包并拿到最终 ZIP 直链。
///
/// * 创建响应带 `data.url` → 直接返回；
/// * 否则用 `data.taskId` 轮询 `/task/get`，`Succeed` 时取 `extraData.url`；
/// * `cancel` 置位后最多在一个轮询间隔内停止并返回 `ERR_ARCHIVE_CANCELED`；
/// * 总超时 `ARCHIVE_TIMEOUT_MS`，超时返回 `ERR_ARCHIVE_TIMEOUT`。
pub(crate) async fn request_archive_url(
    state: &Arc<AppState>,
    file_ids: &[String],
    zip_name: &str,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<String, String> {
    let client = state.client();
    let domain = client.domain_type();
    if domain != "personal_new" {
        return Err(domain_error(&domain));
    }
    let body = build_archive_request(file_ids, zip_name).map_err(|e| e.ipc())?;
    client.init_hosts().await.map_err(to_ipc_err)?;
    let host = client.personal_host();
    if host.trim().is_empty() {
        return Err("ERR_API:未获取到个人云接口地址，请稍后重试".to_string());
    }
    let create_url = format!("{}/file/archiveFiles", host.trim_end_matches('/'));
    let resp = client
        .signed_post(&create_url, Some(body), "打包下载", 60)
        .await
        .map_err(archive_create_err)?;
    let ticket = extract_ticket(&resp);
    if let Some(url) = ticket.url {
        return Ok(url);
    }
    let task_id = ticket.task_id.ok_or_else(|| {
        ArchiveError::new(
            "ERR_ARCHIVE_NO_TASK",
            "打包接口未返回下载地址或任务 ID，无法继续（服务端可能限制了打包能力，请稍后重试）",
        )
        .ipc()
    })?;

    let poll_url = format!("{}/task/get", host.trim_end_matches('/'));
    let poll_client = client.clone();
    let poll = move |tid: String| archive_poll_future(poll_client.clone(), poll_url.clone(), tid);
    let sleep = |d: Duration| -> ArchiveSleepFuture { Box::pin(async move { tokio::time::sleep(d).await; }) };
    let cancel_flag = cancel.clone();
    let canceled = move || cancel_flag.as_ref().map(|f| f.load(Ordering::SeqCst)).unwrap_or(false);
    let st = ArchivePollState::new(
        task_id,
        Duration::from_millis(ARCHIVE_POLL_INTERVAL_MS),
        ARCHIVE_TIMEOUT_MS,
        crate::protocol::now_ms(),
    );
    drive_archive_poll(st, poll, sleep, canceled).await.map_err(|e| e.ipc())
}

// ---------------------------------------------------------------------------
// 加入 aria2 队列
// ---------------------------------------------------------------------------

/// 把所选文件夹/文件作为一个整体交给服务端打包，并把生成的 ZIP 直链加入 aria2 队列。
///
/// * `items`：选中的文件夹或文件（混合时一起打包为一个 ZIP）。
/// * `dir`：用户选择的下载目录（缺省用设置里的默认下载目录）。
/// * `forced`：`(目录, 文件名)` 覆盖（快速下载/另存为场景，与普通文件下载一致）。
/// * `request_id`：前端生成的请求 ID，用于「取消打包」；`None` 表示不可取消（如 AI/CLI 调用）。
pub(crate) async fn add_archive_items(
    state: &Arc<AppState>,
    items: Vec<FileItem>,
    dir: Option<String>,
    forced: Option<(String, String)>,
    request_id: Option<String>,
) -> Result<AddDownloadsResult, String> {
    if items.is_empty() {
        return Err(ArchiveError::new("ERR_ARCHIVE_EMPTY", "未选择要打包下载的文件或文件夹").ipc());
    }
    let target_dir = super::download::resolve_target_dir(state, dir)?;
    let forced_target = if let Some((fd, fo)) = &forced {
        let v = validate_dir_common(fd);
        if !v.valid {
            return Err(super::download::path_err_for_validation(&v));
        }
        Some((v.normalized_path, sanitize_download_name(fo)))
    } else {
        None
    };

    let client = state.client();
    let domain = client.domain_type();
    if domain != "personal_new" {
        return Err(domain_error(&domain));
    }

    // 去重并保留顺序
    let mut seen = std::collections::HashSet::new();
    let items: Vec<FileItem> = items.into_iter().filter(|it| seen.insert(it.id.clone())).collect();
    if items.is_empty() {
        return Err(ArchiveError::new("ERR_ARCHIVE_EMPTY", "未选择要打包下载的文件或文件夹").ipc());
    }

    client.init_hosts().await.map_err(to_ipc_err)?;

    // 单个文件夹的快速空检查：与官方前端一致，空文件夹直接提示而不必等待服务端。
    // 列表接口失败（网络/权限）时不拦截，继续让服务端给出权威结果。
    if items.len() == 1 && items[0].is_dir {
        if let Ok(children) = client.list_dir_by_id(&items[0].id).await {
            if children.is_empty() {
                return Err(ArchiveError::new(
                    "ERR_ARCHIVE_EMPTY",
                    format!("文件夹「{}」为空，无法打包下载", items[0].name),
                )
                .ipc());
            }
        }
    }

    let file_ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    let zip_name = archive_zip_name(&items);
    let use_dir = forced_target.as_ref().map(|(fd, _)| fd.clone()).unwrap_or_else(|| target_dir.clone());
    let out = match &forced_target {
        Some((_, fo)) => fo.clone(),
        None => unique_download_name(Path::new(&use_dir), &zip_name),
    };

    // 登记取消标志（仅当调用方需要可取消）。
    let mut guard: Option<PendingGuard> = None;
    let cancel = match request_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(rid) => {
            let flag = Arc::new(AtomicBool::new(false));
            pending().lock().insert(rid.to_string(), flag.clone());
            guard = Some(PendingGuard { request_id: rid.to_string(), flag: flag.clone() });
            Some(flag)
        }
        None => None,
    };

    let url = request_archive_url(state, &file_ids, &zip_name, cancel).await?;
    let now_ms = crate::protocol::now_ms();
    let meta = build_archive_meta(url.clone(), use_dir.clone(), out.clone(), file_ids, zip_name, now_ms);
    let gid = state
        .aria2
        .add_with_meta(&url, &use_dir, &out, &meta, false, false)
        .await
        .map_err(|e| if e.starts_with("ERR_") { e } else { format!("ERR_TASK_START_FAILED:{e}") })?;
    state.aria2.refresh_and_emit().await;
    // 正常结束或出错都释放取消登记。
    drop(guard);
    Ok(AddDownloadsResult { gids: vec![gid], failed: Vec::new() })
}

/// 文件夹/多选（含文件夹）打包下载入口。取代旧行为：文件夹不再被直接拒绝。
#[tauri::command(rename_all = "camelCase")]
pub async fn add_archive_downloads(
    items: Vec<FileItem>,
    dir: Option<String>,
    request_id: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<AddDownloadsResult, String> {
    add_archive_items(&state, items, dir, None, request_id).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn item(id: &str, name: &str, is_dir: bool) -> FileItem {
        FileItem {
            id: id.to_string(),
            name: name.to_string(),
            size: if is_dir { 0 } else { 12 },
            is_dir,
            created: String::new(),
            updated: String::new(),
            thumb: String::new(),
            path: None,
            md5: None,
            starred: false,
            starred_at: None,
            user_tags: Vec::new(),
        }
    }

    #[test]
    fn zip_name_single_folder_and_sanitize() {
        let n = archive_zip_name(&[item("d1", "我的资料", true)]);
        assert_eq!(n, "我的资料.zip");
        // 非法字符被替换，不产生目录分隔符
        let n = archive_zip_name(&[item("d1", "a/b:c*?\"<>|", true)]);
        assert!(!n.contains('/') && !n.contains('\\') && !n.contains(':') && !n.contains('*'));
        assert!(n.ends_with(".zip"));
        // 路径穿越片段被清洗为纯文件名
        let n = archive_zip_name(&[item("d1", "..\\..\\evil", true)]);
        // 分隔符全部被替换为 '_'，结果只能是不含任何路径成分的纯文件名
        assert!(!n.contains('/') && !n.contains('\\'));
        assert_ne!(n, "..");
        assert_ne!(n, ".");
        assert!(n.ends_with(".zip"));
        let n = archive_zip_name(&[item("d1", "..", true)]);
        assert_eq!(n, "download.zip");
    }

    #[test]
    fn zip_name_multi_items_uses_count_and_first_name() {
        let n = archive_zip_name(&[
            item("d1", "照片", true),
            item("d2", "视频", true),
            item("f1", "说明.txt", false),
        ]);
        assert!(n.starts_with("照片等3项"));
        assert!(n.ends_with(".zip"));
    }

    #[test]
    fn zip_name_long_name_is_bounded_and_keeps_extension() {
        let long = "长".repeat(400);
        let n = archive_zip_name(&[item("d1", &long, true)]);
        assert!(n.chars().count() <= 180, "len={}", n.chars().count());
        assert!(n.ends_with(".zip"));
    }

    #[test]
    fn zip_name_empty_names_fall_back_to_download() {
        let n = archive_zip_name(&[item("d1", "", true)]);
        assert!(n.ends_with(".zip") && !n.is_empty());
        assert_eq!(archive_zip_name(&[]), "download.zip");
    }

    #[test]
    fn archive_meta_preserves_selection_for_retry() {
        let meta = build_archive_meta(
            "https://dl.example.com/a.zip?sig=1".into(),
            "C:/Downloads".into(),
            "资料.zip".into(),
            vec!["d1".into(), "f2".into()],
            "资料.zip".into(),
            12345,
        );
        assert_eq!(meta.source_kind, DownloadSourceKind::Cloud);
        assert_eq!(meta.cloud_domain.as_deref(), Some("personal_new"));
        assert!(meta.cloud_item.is_none());
        assert_eq!(meta.dir, "C:/Downloads");
        assert_eq!(meta.out, "资料.zip");
        let arc = meta.archive.expect("archive ref must be present");
        assert_eq!(arc.file_ids, vec!["d1".to_string(), "f2".to_string()]);
        assert_eq!(arc.zip_name, "资料.zip");
        assert_eq!(meta.created_at_ms, 12345);
    }

    #[test]
    fn pending_guard_removes_only_its_own_entry() {
        // 清空全局登记表，避免与其它测试串扰（单测试线程内顺序执行）
        pending().lock().clear();
        let flag_a = Arc::new(AtomicBool::new(false));
        pending().lock().insert("req-x".into(), flag_a.clone());
        let flag_b = Arc::new(AtomicBool::new(false));
        // 模拟同一 ID 被新请求复用：旧 guard 释放时不得删除新标志
        pending().lock().insert("req-x".into(), flag_b.clone());
        {
            let _g = PendingGuard { request_id: "req-x".into(), flag: flag_a.clone() };
        }
        let cur = pending().lock().get("req-x").cloned();
        assert!(cur.is_some(), "新请求的标志不能被旧 guard 删除");
        assert!(Arc::ptr_eq(&cur.unwrap(), &flag_b));

        // 自己登记的条目在 guard 释放时被清理
        pending().lock().insert("req-y".into(), flag_a.clone());
        {
            let _g = PendingGuard { request_id: "req-y".into(), flag: flag_a.clone() };
            assert_eq!(pending().lock().len(), 2);
        }
        assert_eq!(pending().lock().len(), 1);
        assert!(!pending().lock().contains_key("req-y"));
        pending().lock().clear();
    }

    #[test]
    fn domain_error_is_explicit() {
        let e = domain_error("family");
        assert!(e.starts_with("ERR_ARCHIVE_DOMAIN:"));
        assert!(e.contains("family"));
        assert!(e.contains("personal_new"));
    }

    // -----------------------------------------------------------------------
    // 与 aria2 入队路径的集成：本地 Mock JSON-RPC（127.0.0.1 回环，不联网、不启动 aria2）
    // -----------------------------------------------------------------------

    fn find_header_end(buf: &[u8]) -> Option<usize> {
        buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
    }

    /// 启动一次性 Mock aria2 RPC：记录收到的 JSON-RPC 请求体并返回 `gid`。
    async fn spawn_mock_aria2(gid: &'static str) -> (String, tokio::sync::oneshot::Receiver<serde_json::Value>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind mock aria2");
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.expect("accept mock aria2");
            let mut buf: Vec<u8> = Vec::new();
            let mut tmp = [0u8; 4096];
            let header_end = loop {
                if let Some(p) = find_header_end(&buf) {
                    break p;
                }
                let n = sock.read(&mut tmp).await.unwrap();
                if n == 0 {
                    return;
                }
                buf.extend_from_slice(&tmp[..n]);
            };
            let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
            let content_len: usize = head
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            while buf.len() < header_end + content_len {
                let n = sock.read(&mut tmp).await.unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&tmp[..n]);
            }
            let body = serde_json::from_slice::<serde_json::Value>(&buf[header_end..header_end + content_len])
                .expect("mock aria2 received valid JSON-RPC");
            let _ = tx.send(body);
            let resp_body = json!({"jsonrpc":"2.0","id":"1","result": gid}).to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        });
        (format!("http://127.0.0.1:{port}/jsonrpc"), rx)
    }

    /// 测试专用目录：位于工作树 `src-tauri/target/f03-tests/`（已被 .gitignore 忽略），
    /// 名称含进程号与用例名，只由本测试创建并清理，绝不触碰用户下载目录。
    fn test_work_dir(case: &str) -> std::path::PathBuf {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("f03-tests")
            .join(format!("{}-{}", case, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn mock_rpc(url: String) -> crate::aria2::rpc::Aria2RpcClient {
        crate::aria2::rpc::Aria2RpcClient {
            client: reqwest::Client::builder().no_proxy().build().unwrap(),
            url,
            secret: "tok-test".to_string(),
            next_id: std::sync::atomic::AtomicU64::new(1),
        }
    }

    #[tokio::test]
    async fn archive_zip_is_enqueued_into_aria2_with_cloud_headers_and_meta() {
        let (rpc_url, rx) = spawn_mock_aria2("gid-archive-1").await;
        let mgr = crate::aria2::Aria2Manager::new();
        mgr.inject_rpc_for_test(Arc::new(mock_rpc(rpc_url))).await;

        let dir = test_work_dir("archive-enqueue");
        let dir_s = dir.to_string_lossy().to_string();
        let zip_url = "https://dl.example.com/zip/archive.zip?sig=abc";
        let zip_name = archive_zip_name(&[item("d1", "我的资料", true), item("f2", "说明.txt", false)]);
        let out = unique_download_name(&dir, &zip_name);
        let meta = build_archive_meta(
            zip_url.to_string(),
            dir_s.clone(),
            out.clone(),
            vec!["d1".to_string(), "f2".to_string()],
            zip_name.clone(),
            1_700_000_000_000,
        );
        let gid = mgr.add_with_meta(zip_url, &dir_s, &out, &meta, false, false).await.expect("enqueue archive zip");
        assert_eq!(gid, "gid-archive-1");

        // 1) aria2 收到的真实 JSON-RPC 请求
        let req = rx.await.expect("mock aria2 captured request");
        assert_eq!(req["method"], "aria2.addUri");
        assert_eq!(req["params"][0], "token:tok-test");
        assert_eq!(req["params"][1][0], zip_url);
        let opts = &req["params"][2];
        assert_eq!(opts["dir"], dir_s);
        assert_eq!(opts["out"], out);
        assert_eq!(opts["continue"], "true");
        assert_eq!(opts["auto-file-renaming"], "false");
        // 打包 ZIP 直链来自云盘域，必须带 yun.139.com 的 Origin/Referer（与普通云盘下载一致）
        let headers = opts["header"].as_array().expect("cloud header must be present");
        assert!(headers.iter().any(|h| h.as_str().unwrap_or("").starts_with("Origin: https://yun.139.com")));
        assert!(headers.iter().any(|h| h.as_str().unwrap_or("").starts_with("Referer: https://yun.139.com")));

        // 2) 元数据已登记，且携带打包信息（用于失败重试时重新申请 ZIP 直链）
        let saved = mgr.meta_of("gid-archive-1").expect("meta saved for archive gid");
        assert_eq!(saved.url, zip_url);
        assert_eq!(saved.dir, dir_s);
        assert_eq!(saved.out, out);
        assert_eq!(saved.source_kind, DownloadSourceKind::Cloud);
        assert_eq!(saved.cloud_domain.as_deref(), Some("personal_new"));
        let arc = saved.archive.expect("archive ref preserved");
        assert_eq!(arc.file_ids, vec!["d1".to_string(), "f2".to_string()]);
        assert_eq!(arc.zip_name, zip_name);
        assert!(out.ends_with(".zip"));
        let _ = std::fs::remove_dir_all(&dir); // 仅清理测试自己创建的临时目录
    }

    #[tokio::test]
    async fn ordinary_download_meta_has_no_archive_ref() {
        let (rpc_url, rx) = spawn_mock_aria2("gid-plain-2").await;
        let mgr = crate::aria2::Aria2Manager::new();
        mgr.inject_rpc_for_test(Arc::new(mock_rpc(rpc_url))).await;
        let dir = test_work_dir("plain-enqueue");
        let dir_s = dir.to_string_lossy().to_string();
        let dir_for_call = dir_s.clone();
        // 普通文件下载必须保持原有行为与元数据形态（无 archive 引用）
        let gid = mgr
            .add_download("https://dl.example.com/plain.bin", &dir_for_call, "plain.bin", DownloadSourceKind::Cloud, None, Some(item("f1", "plain.bin", false)), Some("personal_new".into()), 1)
            .await
            .expect("enqueue plain file");
        assert_eq!(gid, "gid-plain-2");
        let req = rx.await.unwrap();
        assert_eq!(req["method"], "aria2.addUri");
        assert_eq!(req["params"][1][0], "https://dl.example.com/plain.bin");
        assert_eq!(req["params"][2]["out"], "plain.bin");
        let saved = mgr.meta_of("gid-plain-2").unwrap();
        assert!(saved.archive.is_none(), "普通下载不应带 archive 元数据");
        assert_eq!(saved.cloud_item.as_ref().map(|i| i.id.as_str()), Some("f1"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
