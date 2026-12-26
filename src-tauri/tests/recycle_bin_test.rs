//! F01 回收站协议/状态机集成测试：本地 mock HTTP 服务，不依赖真实账号与网络。
//!
//! 覆盖：列表分页与字段容错、还原轮询至成功、批内部分失败、任务失败、任务缺 status、
//! 永久删除/清空端点与请求体、服务端业务错误、缺 taskId 不谎报成功、空 ids、超时（ERR_TIMEOUT）、
//! 非 personal_new 域（ERR_UNSUPPORTED），以及 `trash_one` 兼容路径仍进入回收站。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pannext_lib::protocol::client::{CmccClient, HttpClients, SessionData};
use pannext_lib::protocol::sign::make_auth;
use pannext_lib::protocol::to_ipc_err;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct MockReq {
    #[allow(dead_code)]
    method: String,
    path: String,
    body: Vec<u8>,
}

struct MockResp {
    status: u16,
    body: Vec<u8>,
}

impl MockResp {
    fn json(v: Value) -> Self {
        Self { status: 200, body: v.to_string().into_bytes() }
    }
    fn status(code: u16, text: &str) -> Self {
        Self { status: code, body: text.as_bytes().to_vec() }
    }
}

struct MockServer {
    base: String,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

type Handler = dyn Fn(&MockReq) -> MockResp + Send + Sync;

async fn start_mock(handler: Arc<Handler>) -> MockServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let h = handler.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(4096);
                let mut tmp = [0u8; 8192];
                let header_end;
                loop {
                    match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = pos + 4;
                        break;
                    }
                    if buf.len() > 65536 {
                        return;
                    }
                }
                let head_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                let mut lines = head_text.lines();
                let first = lines.next().unwrap_or("").to_string();
                let method = first.split_whitespace().next().unwrap_or("").to_string();
                let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                let mut content_len = 0usize;
                for l in lines {
                    if let Some((k, v)) = l.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = buf[header_end..].to_vec();
                while body.len() < content_len {
                    match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => body.extend_from_slice(&tmp[..n]),
                    }
                }
                body.truncate(content_len);
                let req = MockReq { method, path, body };
                let resp = tokio::task::spawn_blocking(move || h(&req)).await.unwrap();
                let reason = match resp.status {
                    200 => "OK",
                    400 => "Bad Request",
                    500 => "Internal Server Error",
                    _ => "Status",
                };
                let hdr = format!(
                    "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n",
                    resp.status,
                    reason,
                    resp.body.len()
                );
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(&resp.body).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    MockServer { base, handle }
}

fn make_client(base_url: &str, domain: &str) -> CmccClient {
    let seed = SessionData {
        authorization: make_auth("13800138000", "SYNTH|a|b|1893456000000"),
        account: "13800138000".into(),
        domain_type: domain.into(),
        ..SessionData::default()
    };
    let c = CmccClient::new(seed, Arc::new(HttpClients::new()));
    c.data.write().personal_host = format!("{base_url}/hcy");
    *c.route_url.write() = format!("{base_url}/route");
    c
}

fn body_of(req: &MockReq) -> Value {
    serde_json::from_slice(&req.body).unwrap_or(Value::Null)
}

#[tokio::test]
async fn recycle_list_paginates_and_parses_fields_with_tolerance() {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_h = seen.clone();
    let srv = start_mock(Arc::new(move |req: &MockReq| {
        assert_eq!(req.path, "/hcy/recyclebin/list", "只允许实测端点，不得臆造");
        let body = body_of(req);
        seen_h.lock().unwrap().push(body.clone());
        let cursor = body["pageInfo"]["pageCursor"].as_str().unwrap_or("").to_string();
        if cursor.is_empty() {
            return MockResp::json(json!({"code":"0000","msg":"success","data":{
                "nextPageCursor":"page-2",
                "items":[
                    {"fileId":"f1","name":"旧文档.docx","type":"file","size":"2048","trashedAt":"2026-01-02 03:04:05","trashedReason":"手动删除","remainingTime":"30天","parentFileId":"p1","trashPath":"/old"},
                    {"fileId":"d1","name":"旧目录","type":"folder"},
                    {"name":"缺 fileId 的脏数据","type":"file"}
                ]
            }}));
        }
        assert_eq!(cursor, "page-2");
        MockResp::json(json!({"code":"0000","data":{"nextPageCursor":"",
            "items":[{"fileId":"f2","type":"file","size":5}]}}))
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");
    let first = client.recycle_list(None, 0).await.unwrap();
    assert_eq!(first.items.len(), 2, "缺 fileId 的脏数据应被丢弃而不是产生空行");
    assert_eq!(first.next_cursor, "page-2");
    let a = &first.items[0];
    assert_eq!(a.id, "f1");
    assert_eq!(a.name, "旧文档.docx");
    assert!(!a.is_dir);
    assert_eq!(a.size, 2048, "size 字符串容错为数值");
    assert_eq!(a.trashed_at, "2026-01-02 03:04:05");
    assert_eq!(a.trashed_reason, "手动删除");
    assert_eq!(a.remaining_time, "30天");
    assert_eq!(a.remaining_days, Some(30));
    assert_eq!(a.parent_id, "p1");
    assert_eq!(a.trash_path, "/old");
    let d = &first.items[1];
    assert!(d.is_dir, "type=folder 识别为目录");
    assert_eq!(d.name, "旧目录");
    assert_eq!(d.size, 0);
    assert!(d.trashed_at.is_empty() && d.remaining_days.is_none());

    let second = client.recycle_list(Some("page-2"), 500).await.unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].name, "未命名", "name 缺失时给安全默认名");
    assert!(second.next_cursor.is_empty(), "nextPageCursor 为空即没有更多");

    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0], json!({"pageInfo":{"pageSize":100,"pageCursor":null}}), "首页只带 pageSize/pageCursor，默认 100");
    assert_eq!(seen[1], json!({"pageInfo":{"pageSize":100,"pageCursor":"page-2"}}), "pageSize 上限 100，翻页携带 cursor");
}

#[tokio::test]
async fn recycle_list_empty_and_malformed_and_business_errors() {
    let mode = Arc::new(AtomicUsize::new(0));
    let m = mode.clone();
    let srv = start_mock(Arc::new(move |_req: &MockReq| match m.load(Ordering::SeqCst) {
        0 => MockResp::json(json!({"code":"0000","data":{"items":[],"nextPageCursor":""}})),
        1 => MockResp::json(json!({"code":"0000","data":{"items":null}})),
        2 => MockResp::json(json!({"code":"0000","data":{"items":"oops"}})),
        3 => MockResp::json(json!({"code":"0000","data":null})),
        4 => MockResp::json(json!({"code":"20001","message":"回收站功能未开通"})),
        _ => MockResp::status(500, "boom"),
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");

    let empty = client.recycle_list(None, 100).await.unwrap();
    assert!(empty.items.is_empty() && empty.next_cursor.is_empty(), "空列表不是错误");

    mode.store(1, Ordering::SeqCst);
    let null_items = client.recycle_list(None, 100).await.unwrap();
    assert!(null_items.items.is_empty(), "items:null 容错为空列表");

    mode.store(2, Ordering::SeqCst);
    let e = client.recycle_list(None, 100).await.unwrap_err();
    assert!(to_ipc_err(e).contains("items 不是数组"), "非数组 items 视为协议异常");

    mode.store(3, Ordering::SeqCst);
    let e = client.recycle_list(None, 100).await.unwrap_err();
    assert!(e.message.contains("缺少 data 对象"));

    mode.store(4, Ordering::SeqCst);
    let e = client.recycle_list(None, 100).await.unwrap_err();
    assert!(e.message.contains("回收站功能未开通"), "服务端业务错误如实上抛");
    assert!(to_ipc_err(e).starts_with("ERR_API:"));

    // 5xx 会按既有策略重试（最多 3 次），最终仍是错误，不能假成功
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_h = hits.clone();
    let srv5 = start_mock(Arc::new(move |_req: &MockReq| {
        hits_h.fetch_add(1, Ordering::SeqCst);
        MockResp::status(500, "boom")
    }))
    .await;
    let c5 = make_client(&srv5.base, "personal_new");
    let e = c5.recycle_list(None, 100).await.unwrap_err();
    assert!(to_ipc_err(e).starts_with("ERR_API:"));
    assert_eq!(hits.load(Ordering::SeqCst), 3, "5xx 恰好三次尝试后失败");
}

#[tokio::test]
async fn recycle_restore_submits_clean_ids_and_polls_until_succeed() {
    let calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let polls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let p = polls.clone();
    let srv = start_mock(Arc::new(move |req: &MockReq| {
        c.lock().unwrap().push((req.path.clone(), body_of(req)));
        match req.path.as_str() {
            "/hcy/recyclebin/batchRestore" => MockResp::json(json!({"code":"0000","data":{"taskId":"task-restore-1"}})),
            "/hcy/task/get" => {
                let n = p.fetch_add(1, Ordering::SeqCst);
                let status = if n == 0 { "Running" } else { "Succeed" };
                MockResp::json(json!({"code":"0000","data":{"taskId":"task-restore-1","taskType":3,"status":status}}))
            }
            _ => MockResp::json(json!({"code":"0000"})),
        }
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");
    let res = client
        .recycle_restore(&[" a ".into(), "".into(), "a".into(), "b".into()])
        .await
        .unwrap();
    assert_eq!(res.task_id, "task-restore-1");
    assert_eq!(res.status, "Succeed");
    assert_eq!(res.task_type, 3);
    assert!(res.failures.is_empty());
    assert_eq!(polls.load(Ordering::SeqCst), 2, "Running 后继续轮询直到 Succeed");
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 3, "1 次提交 + 2 次任务查询");
    assert_eq!(calls[0].0, "/hcy/recyclebin/batchRestore");
    assert_eq!(calls[0].1, json!({"fileIds":["a","b"]}), "去空白/去空串/去重保序");
    assert_eq!(calls[1], ("/hcy/task/get".to_string(), json!({"taskId":"task-restore-1"})));
    assert_eq!(calls[2].0, "/hcy/task/get");
}

#[tokio::test]
async fn recycle_restore_reports_partial_failures_in_result() {
    let srv = start_mock(Arc::new(|req: &MockReq| match req.path.as_str() {
        "/hcy/recyclebin/batchRestore" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-partial"}})),
        "/hcy/task/get" => MockResp::json(json!({"code":"0000","data":{
            "taskId":"t-partial","taskType":3,"status":"Succeed",
            "batchFileResults":[
                {"fileId":"a","success":true},
                {"fileId":"b","success":false,"message":"原目录已不存在"},
                {"fileId":"c","resultCode":"20001"}
            ]
        }})),
        _ => MockResp::json(json!({"code":"0000"})),
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");
    let res = client.recycle_restore(&["a".into(), "b".into(), "c".into()]).await.unwrap();
    assert_eq!(res.status, "Succeed", "任务整体终态 Succeed，但逐项失败必须如实带回");
    assert_eq!(res.failures.len(), 2, "成功项不应进入 failures");
    assert_eq!(res.failures[0].path, "b");
    assert_eq!(res.failures[0].error, "原目录已不存在");
    assert_eq!(res.failures[1].path, "c");
    assert!(res.failures[1].error.contains("20001"), "无 message 时带出失败 code");
}

#[tokio::test]
async fn recycle_restore_failed_and_canceled_states_are_errors_with_details() {
    let mode = Arc::new(AtomicUsize::new(0));
    let m = mode.clone();
    let srv = start_mock(Arc::new(move |req: &MockReq| match req.path.as_str() {
        "/hcy/recyclebin/batchRestore" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-bad"}})),
        "/hcy/task/get" => {
            if m.load(Ordering::SeqCst) == 0 {
                MockResp::json(json!({"code":"0000","data":{
                    "taskId":"t-bad","taskType":3,"status":"Failed",
                    "batchFileResults":[{"fileId":"a","success":false,"errorMsg":"目标目录已被占用"}]
                }}))
            } else {
                MockResp::json(json!({"code":"0000","data":{"taskId":"t-bad","taskType":3,"status":"Canceled"}}))
            }
        }
        _ => MockResp::json(json!({"code":"0000"})),
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");
    let e = client.recycle_restore(&["a".into()]).await.unwrap_err();
    let text = to_ipc_err(e);
    assert!(text.starts_with("ERR_API:"), "失败任务走业务错误：{text}");
    assert!(text.contains("还原失败"), "错误需要带操作名：{text}");
    assert!(text.contains("t-bad"), "错误需要带 taskId 便于排查：{text}");
    assert!(text.contains("Failed"), "错误需要带服务端原始状态：{text}");
    assert!(text.contains("a：目标目录已被占用"), "错误需要带逐项失败明细：{text}");

    mode.store(1, Ordering::SeqCst);
    let e = client.recycle_restore(&["a".into()]).await.unwrap_err();
    let text = to_ipc_err(e);
    assert!(text.contains("取消") || text.contains("Canceled"), "取消是终态且不能视为成功：{text}");
}

#[tokio::test]
async fn recycle_delete_forever_and_clear_use_documented_endpoints_and_wait_task() {
    let calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let c = calls.clone();
    let srv = start_mock(Arc::new(move |req: &MockReq| {
        c.lock().unwrap().push((req.path.clone(), body_of(req)));
        match req.path.as_str() {
            "/hcy/file/batchDelete" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-del"}})),
            "/hcy/recyclebin/clear" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-clr"}})),
            "/hcy/task/get" => {
                let body = body_of(req);
                let task = body["taskId"].as_str().unwrap_or("");
                let status = if task == "t-clr" { "Completed" } else { "succeed" };
                MockResp::json(json!({"code":"0000","data":{"taskId":task,"taskType":5,"status":status}}))
            }
            _ => MockResp::json(json!({"code":"0000"})),
        }
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");

    let del = client.recycle_delete_forever(&["x".into(), "y".into(), "x".into()]).await.unwrap();
    assert_eq!(del.task_id, "t-del");
    assert_eq!(del.status, "Succeed");
    assert_eq!(del.task_type, 5);

    let clr = client.recycle_clear().await.unwrap();
    assert_eq!(clr.task_id, "t-clr");
    assert_eq!(clr.status, "Succeed", "Completed 归一化为 Succeed");

    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 4);
    assert_eq!(calls[0].0, "/hcy/file/batchDelete");
    assert_eq!(calls[0].1, json!({"fileIds":["x","y"]}), "永久删除按同族 fileIds 提交（字段等级：待真机复核）");
    assert_eq!(calls[1], ("/hcy/task/get".to_string(), json!({"taskId":"t-del"})));
    assert_eq!(calls[2].0, "/hcy/recyclebin/clear");
    assert_eq!(calls[2].1, json!({}), "清空请求体为空对象，不臆造参数");
    assert_eq!(calls[3], ("/hcy/task/get".to_string(), json!({"taskId":"t-clr"})));
}

#[tokio::test]
async fn recycle_clear_surfaces_business_errors_and_missing_task_id_never_fakes_success() {
    let mode = Arc::new(AtomicUsize::new(0));
    let m = mode.clone();
    let srv = start_mock(Arc::new(move |_req: &MockReq| match m.load(Ordering::SeqCst) {
        0 => MockResp::json(json!({"code":"10086","message":"清空失败：服务端拒绝"})),
        _ => MockResp::json(json!({"code":"0000","data":{}})),
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");

    let e = client.recycle_clear().await.unwrap_err();
    let text = to_ipc_err(e);
    assert!(text.starts_with("ERR_API:"), "待实测接口的服务端业务错误必须原样暴露：{text}");
    assert!(text.contains("清空失败：服务端拒绝"), "{text}");

    mode.store(1, Ordering::SeqCst);
    let e = client.recycle_clear().await.unwrap_err();
    let text = to_ipc_err(e);
    assert!(text.contains("未返回任务 ID"), "缺 taskId 时不能当成功：{text}");
    assert!(text.contains("清空回收站") && text.contains("刷新回收站核对"), "{text}");
}

#[tokio::test]
async fn recycle_missing_status_or_data_is_protocol_error_and_running_task_times_out() {
    let mode = Arc::new(AtomicUsize::new(0));
    let m = mode.clone();
    let srv = start_mock(Arc::new(move |req: &MockReq| match req.path.as_str() {
        "/hcy/recyclebin/batchRestore" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-shape"}})),
        "/hcy/task/get" => match m.load(Ordering::SeqCst) {
            0 => MockResp::json(json!({"code":"0000","data":{"taskId":"t-shape","taskType":3}})),
            1 => MockResp::json(json!({"code":"0000","data":null})),
            _ => MockResp::json(json!({"code":"0000","data":{"taskId":"t-shape","taskType":3,"taskStatus":"Running"}})),
        },
        _ => MockResp::json(json!({"code":"0000"})),
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");

    let e = client.recycle_restore(&["a".into()]).await.unwrap_err();
    assert!(e.message.contains("缺少 status 字段"), "缺 status 不得当成功：{}", e.message);
    assert!(to_ipc_err(e).starts_with("ERR_API:"));

    mode.store(1, Ordering::SeqCst);
    let e = client.recycle_restore(&["a".into()]).await.unwrap_err();
    assert!(e.message.contains("缺少 data 对象"), "{}", e.message);

    // 直接用较短超时验证轮询超时分支（不等待生产 60 秒）
    mode.store(2, Ordering::SeqCst);
    let t0 = std::time::Instant::now();
    let e = tokio::time::timeout(Duration::from_secs(10), client.recycle_wait_task("t-shape", 1))
        .await
        .expect("轮询必须在超时时间内返回，不能挂死")
        .unwrap_err();
    assert!(t0.elapsed() >= Duration::from_millis(900), "至少等待到超时后再返回");
    assert!(t0.elapsed() < Duration::from_secs(5), "不应超时后长时间滞留");
    let text = to_ipc_err(e);
    assert!(text.starts_with("ERR_TIMEOUT:"), "超时必须是明确的 ERR_TIMEOUT：{text}");
    assert!(text.contains("t-shape") && text.contains("最后状态=Running"), "{text}");
    assert!(text.contains("任务可能仍在服务端执行"), "超时文案不得暗示任务一定没发生：{text}");
}

#[tokio::test]
async fn recycle_empty_ids_fail_fast_and_other_domains_are_unsupported() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let srv = start_mock(Arc::new(move |_req: &MockReq| {
        h.fetch_add(1, Ordering::SeqCst);
        MockResp::json(json!({"code":"0000","data":{}}))
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");

    let e = client.recycle_restore(&["  ".into(), "".into()]).await.unwrap_err();
    assert!(e.message.contains("fileIds 不能为空"), "{}", e.message);
    let e = client.recycle_delete_forever(&[]).await.unwrap_err();
    assert!(e.message.contains("fileIds 不能为空"), "{}", e.message);
    assert_eq!(hits.load(Ordering::SeqCst), 0, "空 ids 必须本地快速失败，不得发出请求");

    for domain in ["family", "group", "personal"] {
        let c = make_client(&srv.base, domain);
        let e = c.recycle_list(None, 100).await.unwrap_err();
        let text = to_ipc_err(e);
        assert!(text.starts_with("ERR_UNSUPPORTED"), "[{domain}] 应返回 ERR_UNSUPPORTED：{text}");
        assert!(text.contains("回收站列表") && text.contains("personal_new"), "{text}");
        let e = to_ipc_err(c.recycle_restore(&["a".into()]).await.unwrap_err());
        assert!(e.starts_with("ERR_UNSUPPORTED") && e.contains("回收站还原"), "{e}");
        let e = to_ipc_err(c.recycle_delete_forever(&["a".into()]).await.unwrap_err());
        assert!(e.starts_with("ERR_UNSUPPORTED") && e.contains("回收站永久删除"), "{e}");
        let e = to_ipc_err(c.recycle_clear().await.unwrap_err());
        assert!(e.starts_with("ERR_UNSUPPORTED") && e.contains("清空回收站"), "{e}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0, "不支持的域不应发任何请求");
}

#[tokio::test]
async fn recycle_requires_login_and_fails_fast_with_err_auth() {
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    let srv = start_mock(Arc::new(move |_req: &MockReq| {
        h.fetch_add(1, Ordering::SeqCst);
        MockResp::json(json!({"code":"0000","data":{}}))
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");
    client.data.write().authorization.clear();
    for text in [
        to_ipc_err(client.recycle_list(None, 100).await.unwrap_err()),
        to_ipc_err(client.recycle_restore(&["a".into()]).await.unwrap_err()),
        to_ipc_err(client.recycle_delete_forever(&["a".into()]).await.unwrap_err()),
        to_ipc_err(client.recycle_clear().await.unwrap_err()),
    ] {
        assert!(text.starts_with("ERR_AUTH:"), "未登录必须是 ERR_AUTH：{text}");
        assert!(text.contains("请先登录") && text.contains("回收站"), "{text}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0, "未登录不应把空凭据发到远端");
}

#[tokio::test]
async fn trash_one_compat_polls_task_and_keeps_legacy_no_task_id_behavior() {
    // 场景 A：batchTrash 返回 taskId → 轮询到 Succeed；成功后回收站列表能看到该条目。
    let calls: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
    let c = calls.clone();
    let srv = start_mock(Arc::new(move |req: &MockReq| {
        let body = body_of(req);
        c.lock().unwrap().push((req.path.clone(), body.clone()));
        match req.path.as_str() {
            "/hcy/file/list" => MockResp::json(json!({"code":"0000","data":{"nextPageCursor":"","items":[
                {"fileId":"f1","name":"a.txt","type":"file","size":1}
            ]}})),
            "/hcy/recyclebin/batchTrash" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-trash"}})),
            "/hcy/task/get" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-trash","taskType":1,"status":"Succeed"}})),
            "/hcy/recyclebin/list" => MockResp::json(json!({"code":"0000","data":{"nextPageCursor":"","items":[
                {"fileId":"f1","name":"a.txt","type":"file","size":1,"trashedAt":"2026-12-26 10:00:00","trashedReason":"移入回收站"}
            ]}})),
            _ => MockResp::json(json!({"code":"0000"})),
        }
    }))
    .await;
    let client = make_client(&srv.base, "personal_new");
    client.trash_one("/a.txt").await.unwrap();
    let listed = client.recycle_list(None, 100).await.unwrap();
    assert_eq!(listed.items.len(), 1, "已删除条目应出现在回收站列表");
    assert_eq!(listed.items[0].id, "f1");
    {
        let calls = calls.lock().unwrap();
        let paths: Vec<&str> = calls.iter().map(|(p, _)| p.as_str()).collect();
        assert!(paths.contains(&"/hcy/recyclebin/batchTrash"), "{paths:?}");
        assert!(paths.contains(&"/hcy/task/get"), "带 taskId 的旧路径应等待任务结果：{paths:?}");
        let trash_body = &calls.iter().find(|(p, _)| p == "/hcy/recyclebin/batchTrash").unwrap().1;
        assert_eq!(trash_body, &json!({"fileIds":["f1"]}), "batchTrash 请求结构保持不变");
    }

    // 场景 B：batchTrash 只返回业务成功、无 taskId（旧桩）→ 仍然 Ok，不轮询任务。
    let polls = Arc::new(AtomicUsize::new(0));
    let p = polls.clone();
    let srv_legacy = start_mock(Arc::new(move |req: &MockReq| match req.path.as_str() {
        "/hcy/file/list" => MockResp::json(json!({"code":"0000","data":{"nextPageCursor":"","items":[
            {"fileId":"f9","name":"legacy.txt","type":"file","size":3}
        ]}})),
        "/hcy/recyclebin/batchTrash" => MockResp::json(json!({"code":"0000","data":{}})),
        "/hcy/task/get" => {
            p.fetch_add(1, Ordering::SeqCst);
            MockResp::json(json!({"code":"0000","data":{"taskId":"x","status":"Failed"}}))
        }
        _ => MockResp::json(json!({"code":"0000"})),
    }))
    .await;
    let legacy = make_client(&srv_legacy.base, "personal_new");
    legacy.trash_one("/legacy.txt").await.expect("无 taskId 的旧响应保持兼容成功");
    assert_eq!(polls.load(Ordering::SeqCst), 0, "无 taskId 时不应轮询任务");

    // 场景 C：batchTrash 带 taskId 且任务失败 → 不再静默成功。
    let srv_fail = start_mock(Arc::new(move |req: &MockReq| match req.path.as_str() {
        "/hcy/file/list" => MockResp::json(json!({"code":"0000","data":{"nextPageCursor":"","items":[
            {"fileId":"f7","name":"fail.txt","type":"file","size":3}
        ]}})),
        "/hcy/recyclebin/batchTrash" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-trash-bad"}})),
        "/hcy/task/get" => MockResp::json(json!({"code":"0000","data":{"taskId":"t-trash-bad","taskType":1,"status":"Failed",
            "batchFileResults":[{"fileId":"f7","success":false,"message":"删除被拒绝"}]}})),
        _ => MockResp::json(json!({"code":"0000"})),
    }))
    .await;
    let failing = make_client(&srv_fail.base, "personal_new");
    let e = failing.trash_one("/fail.txt").await.unwrap_err();
    let text = to_ipc_err(e);
    assert!(text.contains("移入回收站失败"), "{text}");
    assert!(text.contains("t-trash-bad") && text.contains("删除被拒绝"), "{text}");
}
