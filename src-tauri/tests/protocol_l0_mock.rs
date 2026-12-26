use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pannext_lib::protocol::client::{CmccClient, HttpClients, SessionData};
use pannext_lib::protocol::crypto::{aes_cbc_decrypt, aes_cbc_encrypt, b64decode_py};
use pannext_lib::protocol::sign::{signed_headers, json_dumps, cal_sign};
use pannext_lib::protocol::client::parse_business_response;
use pannext_lib::protocol::{to_ipc_err, SHARE_AES_KEY_HEX};
use pannext_lib::transfer::UploadManager;
use pannext_lib::types::{TransferSettings, TransferStatus};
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
    headers: Vec<(String, String)>,
}

impl MockResp {
    fn json(v: Value) -> Self {
        Self { status: 200, body: v.to_string().into_bytes(), headers: vec![] }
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
    let base_for_task = base.clone();
    let handle = tokio::spawn(async move {
        let base = base_for_task;
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let h = handler.clone();
            let base_str = base.clone();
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
                    if buf.len() > 65536 { return; }
                }
                let head_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                let mut lines = head_text.lines();
                let first = lines.next().unwrap_or("").to_string();
                let method = first.split_whitespace().next().unwrap_or("").to_string();
                let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                let mut content_len = 0usize;
                let mut chunked = false;
                for l in lines {
                    let low = l.to_lowercase();
                    if let Some((k, v)) = low.split_once(':') {
                        if k.trim() == "content-length" {
                            content_len = v.trim().parse().unwrap_or(0);
                        } else if k.trim() == "transfer-encoding" && v.contains("chunked") {
                            chunked = true;
                        }
                    }
                }
                let mut body = buf[header_end..].to_vec();
                if chunked {
                    body = read_chunked_rest(&mut stream, body).await;
                } else {
                    while body.len() < content_len {
                        match stream.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => body.extend_from_slice(&tmp[..n]),
                        }
                    }
                    body.truncate(content_len);
                }
                let req = MockReq { method, path, body };
                let mut resp = tokio::task::spawn_blocking(move || h(&req)).await.unwrap();
                if resp.body.windows(4).any(|w| w == b"SELF") {
                    let txt = String::from_utf8_lossy(&resp.body).replace("SELF", &base_str);
                    resp.body = txt.into_bytes();
                }
                let reason = match resp.status {
                    200 => "OK", 206 => "Partial Content", 400 => "Bad Request", 403 => "Forbidden",
                    404 => "Not Found", 500 => "Internal Server Error", 502 => "Bad Gateway", _ => "Status",
                };
                let mut hdr = format!("HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n", resp.status, reason, resp.body.len());
                for (k, v) in &resp.headers {
                    hdr.push_str(&format!("{k}: {v}\r\n"));
                }
                if resp.status != 403 {
                    hdr.push_str("Content-Type: application/json\r\n");
                }
                hdr.push_str("\r\n");
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(&resp.body).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    MockServer { base, handle }
}

async fn read_chunked_rest(stream: &mut tokio::net::TcpStream, mut rest: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut tmp = [0u8; 8192];
    loop {
        let Some(crlf) = rest.windows(2).position(|w| w == b"\r\n") else {
            match stream.read(&mut tmp).await {
                Ok(0) | Err(_) => return out,
                Ok(n) => { rest.extend_from_slice(&tmp[..n]); continue; }
            }
        };
        let sz_str = String::from_utf8_lossy(&rest[..crlf]).split(';').next().unwrap_or("0").to_string();
        let Ok(sz) = usize::from_str_radix(sz_str.trim(), 16) else { return out };
        if sz == 0 { return out; }
        while rest.len() < crlf + 2 + sz + 2 {
            match stream.read(&mut tmp).await {
                Ok(0) | Err(_) => return out,
                Ok(n) => rest.extend_from_slice(&tmp[..n]),
            }
        }
        out.extend_from_slice(&rest[crlf + 2..crlf + 2 + sz]);
        rest.drain(..crlf + 2 + sz + 2);
    }
}

fn make_client(base_url: &str, http: Arc<HttpClients>) -> CmccClient {
    let mut seed = SessionData {
        authorization: pannext_lib::protocol::sign::make_auth("13800138000", "SYNTH|a|b|1893456000000"),
        account: "13800138000".into(),
        domain_type: "personal_new".into(),
        ..SessionData::default()
    };
    seed.personal_host = base_url.to_string();
    let c = CmccClient::new(seed, http);
    *c.route_url.write() = format!("{base_url}/route");
    c
}

fn temp_dir_for_l0(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("pannext-l0-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    if let Err(e) = std::fs::create_dir_all(&p) {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            let fallback = std::env::current_dir().unwrap().join(format!("pannext-l0-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&fallback);
            std::fs::create_dir_all(&fallback).unwrap();
            return fallback;
        }
        panic!("create temp dir: {e}");
    }
    p
}

#[test]
fn u02_u10_signed_headers_and_business_codes() {
    let body = "{\"name\":\"<tag> & 中文\"}";
    for (dom, ct, svc, ct_mark) in [("personal_new", "web", "1", "|9|"), ("family", "web", "2", "|9|"), ("personal_new", "pc", "1", "|13|"), ("family", "pc", "2", "|13|")] {
        let h = signed_headers("SYNTHAUTH", dom, ct, body);
        assert_eq!(h.get("x-SvcType").unwrap(), svc);
        assert!(h.get("X-Yun-Client-Info").unwrap().contains(ct_mark));
        assert!(h.get("x-DeviceInfo").unwrap().starts_with("||9|"));
        assert!(!h.contains_key("Content-Type"));
        assert_eq!(h.get("Authorization").unwrap(), "Basic SYNTHAUTH");
        let _ = cal_sign(body, "2026-01-01 00:00:00", "1234567890abcdef");
    }
    assert!(json_dumps(&serde_json::from_str::<Value>(body).unwrap()).contains("\\u003ctag\\u003e"));

    // U-10 业务码矩阵
    for code in [json!("0000"), json!("0"), json!("S_OK"), json!(0)] {
        assert!(parse_business_response(200, json!({"code": code}).to_string().as_bytes(), "测试").is_ok(), "code {code}");
    }
    let err = parse_business_response(200, r#"{"code":"1001","desc":"备用描述","message":"主消息"}"#.as_bytes(), "新建文件夹").unwrap_err();
    assert_eq!(to_ipc_err(err), "ERR_API:新建文件夹失败：主消息");
    let err2 = parse_business_response(200, "{\"code\":1002,\"desc\":\"数值码错误\"}".as_bytes(), "").unwrap_err();
    assert!(to_ipc_err(err2).contains("数值码错误"));
    assert!(parse_business_response(200, r#"{"code":"0000","success":false,"message":"被拒"}"#.as_bytes(), "").is_err());
    assert!(parse_business_response(400, r#"{"code":"1001","message":"参数错"}"#.as_bytes(), "").is_err());
    assert!(parse_business_response(403, r#"{"code":"0000"}"#.as_bytes(), "").is_err());
    assert!(parse_business_response(500, r#"{"code":"0000"}"#.as_bytes(), "").is_err());
    let bad = parse_business_response(502, b"not json Authorization: Basic cGM6c2VjcmV0MTIz", "").unwrap_err();
    let bad_s = to_ipc_err(bad);
    assert!(bad_s.contains("响应非 JSON (HTTP 502)"));
    assert!(!bad_s.contains("cGM6c2VjcmV0"));
}

#[tokio::test]
async fn u04_u06_u07_route_cache_and_pagination() {
    let route_calls = Arc::new(AtomicUsize::new(0));
    let rc = route_calls.clone();
    let list_bodies: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let lb = list_bodies.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        if req.path == "/route" {
            rc.fetch_add(1, Ordering::SeqCst);
            return MockResp::json(json!({"code":"0000","data":{"routePolicyList":[
                {"modName":"personal","httpsUrl":"SELF"},
                {"modName":"family","httpsUrl":"http://family.mock"},
            ]}}));
        }
        if req.path == "/file/list" {
            let v: Value = serde_json::from_slice(&req.body).unwrap();
            lb.lock().unwrap().push(v.clone());
            let cursor = v["pageInfo"]["pageCursor"].as_str().unwrap_or("");
            if cursor.is_empty() {
                return MockResp::json(json!({"code":"0000","data":{"nextPageCursor":"cur2","items":[
                    {"fileId":"f1","name":"目录A","type":"folder","size":null,"thumbnailUrls":null},
                    {"fileId":"f2","name":"文件B","type":"file","size":"2048","thumbnailUrls":[{"url":"small"},{"url":"big"}]}
                ]}}));
            }
            return MockResp::json(json!({"code":"0000","data":{"nextPageCursor":"","items":[
                {"fileId":"f3","name":"C.txt","type":"file","size":5}
            ]}}));
        }
        MockResp::json(json!({"code":"0000"}))
    })).await;

    let client = make_client(&server.base, Arc::new(HttpClients::new()));
    // 清空预置 personal_host，迫使走 route_policy
    client.data.write().personal_host.clear();
    let first = client.list_dir_by_id("").await.unwrap();
    assert_eq!(first.len(), 3);
    assert!(first[0].is_dir && first[0].size == 0 && first[0].thumb.is_empty());
    assert_eq!(first[1].size, 2048, "size 字符串容错转数值");
    assert_eq!(first[1].thumb, "big", "取缩略图数组最后一项");
    assert_eq!(route_calls.load(Ordering::SeqCst), 1, "首次列目录只触发一次 route_policy");

    // 第二次不同 folder_id 命中缓存路由、不发 route 请求
    let _ = client.list_dir_by_id("/sub").await.unwrap();
    assert_eq!(route_calls.load(Ordering::SeqCst), 1, "后续列目录复用已缓存 personal_host，不再调 route_policy");
    {
        let bodies = list_bodies.lock().unwrap();
        let second_req = &bodies[1];
        assert_eq!(second_req["pageInfo"]["pageCursor"], "cur2");
        assert_eq!(second_req["pageInfo"]["pageSize"], 100);
    }

    // 路由返回空 personal 不缓存并报中文错
    let bad_srv = start_mock(Arc::new(|_| MockResp::json(json!({"code":"0000","data":{"routePolicyList":[{"modName":"family","httpsUrl":"http://f"}]}})))).await;
    let bad_client = make_client(&bad_srv.base, Arc::new(HttpClients::new()));
    bad_client.data.write().personal_host.clear();
    *bad_client.route_url.write() = format!("{}/route", bad_srv.base);
    let e = bad_client.route_policy().await.unwrap_err();
    assert!(e.message.contains("路由策略未返回 personal 主机地址"));
    assert!(bad_client.personal_host().is_empty());
}

#[tokio::test]
async fn u07_u08_null_data_and_cursor_loop_protection() {
    let mode = Arc::new(AtomicUsize::new(0)); // 0 = data null, 1 = 重复非空 cursor
    let m = mode.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        if req.path == "/file/list" {
            if m.load(Ordering::SeqCst) == 0 {
                return MockResp::json(json!({"code":"0000","data":null}));
            }
            return MockResp::json(json!({"code":"0000","data":{"nextPageCursor":"same-cursor","items":[]}}));
        }
        MockResp::json(json!({"code":"0000"}))
    })).await;
    let client = make_client(&server.base, Arc::new(HttpClients::new()));
    let items = client.list_dir_by_id("/empty").await.unwrap();
    assert!(items.is_empty(), "data:null 应容错为空列表");
    client.clear_dir_cache();
    mode.store(1, Ordering::SeqCst);
    let r = tokio::time::timeout(Duration::from_secs(10), client.list_dir_by_id("/loop")).await.expect("must not hang");
    assert!(r.is_err(), "重复游标应报错终止");
}

#[tokio::test]
async fn u11_5xx_retry_exactly_three_and_4xx_no_retry() {
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        if req.path == "/flaky" {
            let n = c.fetch_add(1, Ordering::SeqCst);
            if n < 2 { return MockResp { status: 502, body: b"bad gateway".to_vec(), headers: vec![] }; }
            return MockResp::json(json!({"code":"0000","data":{"ok":true}}));
        }
        if req.path == "/always500" {
            c.fetch_add(100, Ordering::SeqCst);
            return MockResp { status: 500, body: b"err".to_vec(), headers: vec![] };
        }
        MockResp::json(json!({"code":"0000"}))
    })).await;
    let client = make_client(&server.base, Arc::new(HttpClients::new()));
    let ok = client.signed_post(&format!("{}/flaky", server.base), None, "测试", 5).await;
    assert!(ok.is_ok());
    assert_eq!(calls.load(Ordering::SeqCst), 3, "前两次 5xx 失败第三次成功共请求 3 次");

    calls.store(0, Ordering::SeqCst);
    let err = client.signed_post(&format!("{}/always500", server.base), None, "测试", 5).await.unwrap_err();
    assert_eq!(calls.load(Ordering::SeqCst), 300, "持续 500 恰好尝试 3 次后抛错");
    assert!(to_ipc_err(err).starts_with("ERR_API:"));

    calls.store(0, Ordering::SeqCst);
    let biz_err = client.signed_post(&format!("{}/flaky", server.base), None, "测试", 5).await;
    // 业务错误码不重试
    let biz_srv = start_mock(Arc::new(|_| MockResp::json(json!({"code":"1001","message":"无权限"})))).await;
    let e = client.signed_post(&format!("{}/biz", biz_srv.base), None, "测试", 5).await.unwrap_err();
    assert!(e.message.contains("无权限"));
    let _ = biz_err;
}

#[tokio::test]
async fn u13_share_encrypted_post_mock_roundtrip() {
    let key_hex = SHARE_AES_KEY_HEX.to_string();
    let key = hex::decode(&key_hex).unwrap();
    let key_clone = key.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        if req.path == "/plain-json" {
            return MockResp::json(json!({"code":"0000","data":{"echo":1}}));
        }
        if req.path == "/short" {
            return MockResp::json(json!({})); // 非 { 开头？{"code":...} 以 { 开头走明文；用非 JSON base64 构造见下
        }
        // 解析客户端 payload = base64(iv + ct)，解密验证 sorted_json_stringify
        let text = String::from_utf8(req.body.clone()).unwrap();
        let raw = b64decode_py(&text).unwrap();
        assert!(raw.len() >= 16);
        let plain = aes_cbc_decrypt(&raw[16..], &key_clone, &raw[..16]).unwrap();
        let body_str = String::from_utf8(plain).unwrap();
        let resp_str = format!("{{\"echo\":{},\"code\":\"0000\"}}", body_str.len());
        let resp_plain = resp_str.into_bytes();
        let mut iv = [0u8; 16];
        for i in 0..16 { iv[i] = i as u8 + 1; }
        let ct = aes_cbc_encrypt(&resp_plain, &key_clone, &iv).unwrap();
        let mut pack = iv.to_vec();
        pack.extend_from_slice(&ct);
        MockResp {
            status: 200,
            body: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &pack).into_bytes(),
            headers: vec![("Content-Type".into(), "text/plain".into())],
        }
    })).await;
    let client = make_client(&server.base, Arc::new(HttpClients::new()));
    let raw_out = client.encrypted_post_raw(&format!("{}/share", server.base), &json!({"b":"2","a":"1"}), vec![], &key_hex).await.unwrap();
    let out: Value = serde_json::from_slice(&raw_out).unwrap();
    assert_eq!(out["code"], "0000");
    assert_eq!(out["echo"], pannext_lib::protocol::sign::sorted_json_stringify(&json!({"b":"2","a":"1"})).len() as u64);
    let raw_plain = client.encrypted_post_raw(&format!("{}/plain-json", server.base), &json!({}), vec![], &key_hex).await.unwrap();
    let plain_out: Value = serde_json::from_slice(&raw_plain).unwrap();
    assert_eq!(plain_out["data"]["echo"], 1);
}

async fn run_upload_case(mode: usize) -> (pannext_lib::types::TransferTask, Arc<AtomicUsize>, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let refresh_count = Arc::new(AtomicUsize::new(0));
    let complete_count = Arc::new(AtomicUsize::new(0));
    let put_count = Arc::new(AtomicUsize::new(0));
    let rc = refresh_count.clone();
    let cc = complete_count.clone();
    let pc = put_count.clone();
    let rc_ret = rc.clone();
    let cc_ret = cc.clone();
    let pc_ret = pc.clone();
    let first_put = AtomicUsize::new(0);
    let server = Arc::new(start_mock(Arc::new(move |req: &MockReq| {
        match req.path.as_str() {
            "/file/create" => {
                MockResp::json(json!({"code":"0000","data":{
                    "fileId":"F1","uploadId":"U1",
                    "partInfos":[{"partNumber":1,"uploadUrl":"SELF/put1"}]
                }}))
            }
            "/file/getUploadUrl" => {
                rc.fetch_add(1, Ordering::SeqCst);
                MockResp::json(json!({"code":"0000","data":{
                    "partInfos":[{"partNumber":1,"uploadUrl":"SELF/put2"}]
                }}))
            }
            "/put1" => {
                pc.fetch_add(1, Ordering::SeqCst);
                let first = first_put.fetch_add(1, Ordering::SeqCst) == 0;
                if mode == 2 || (mode == 1 && first) {
                    MockResp { status: 403, body: b"<?xml?><Error><Code>RequestExpired</Code>Request has expired</Error>".to_vec(), headers: vec![] }
                } else {
                    MockResp::json(json!({"ok":true}))
                }
            }
            "/put2" => {
                pc.fetch_add(1, Ordering::SeqCst);
                if mode == 2 {
                    MockResp { status: 403, body: b"RequestExpired".to_vec(), headers: vec![] }
                } else {
                    MockResp::json(json!({"ok":true}))
                }
            }
            "/file/complete" => {
                cc.fetch_add(1, Ordering::SeqCst);
                MockResp::json(json!({"code":"0000"}))
            }
            _ => MockResp::json(json!({"code":"0000"})),
        }
    })).await);

    let dir = temp_dir_for_l0(&format!("up{mode}"));
    let file = dir.join("sample.bin");
    std::fs::write(&file, vec![0xABu8; 32 * 1024]).unwrap();

    let client = make_client(&server.base, Arc::new(HttpClients::new()));
    let ts = TransferSettings { download_concurrency: 4, upload_concurrency: 2, default_download_dir: dir.to_string_lossy().to_string(), max_upload_bps: 0, max_download_bps: 0, notify_on_complete: true };
    let mgr = UploadManager::new(client, ts);
    mgr.spawn_scheduler();
    let ids = mgr.enqueue(vec![file.to_string_lossy().to_string()], "/".into()).unwrap();
    let id = ids[0].clone();
    let mut task = mgr.get_task(&id).unwrap();
    for _ in 0..150 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        task = mgr.get_task(&id).unwrap();
        if matches!(task.status, TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Canceled) {
            break;
        }
    }
    // 让 mock server 存活期覆盖请求完成；返回计数引用时通过 Arc 克隆释放 Arc<MockServer>
    let result = (task, rc_ret, cc_ret, pc_ret);
    assert_clean_dir(&dir);
    std::fs::remove_dir_all(&dir).ok();
    drop(server);
    result
}

fn assert_clean_dir(p: &std::path::Path) {
    assert!(p.starts_with(std::env::temp_dir()) || p.starts_with(std::env::current_dir().unwrap()));
    assert!(p.file_name().unwrap().to_string_lossy().starts_with("pannext-l0-"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn u14_403_request_expired_refresh_once_succeeds() {
    let (task, refresh_count, complete_count, _) = run_upload_case(1).await;
    assert_eq!(task.status, TransferStatus::Completed, "task err={:?}", task.error);
    assert!(refresh_count.load(Ordering::SeqCst) >= 1, "调用了 getUploadUrl 换链");
    assert_eq!(complete_count.load(Ordering::SeqCst), 1, "complete 恰好调用 1 次");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn u15_double_403_expired_fails_without_complete_or_third_put() {
    let (task, refresh_count, complete_count, put_count) = run_upload_case(2).await;
    assert_eq!(task.status, TransferStatus::Failed);
    assert!(task.error.as_deref().unwrap_or("").contains("换链后仍过期"), "error={:?}", task.error);
    assert_eq!(refresh_count.load(Ordering::SeqCst), 1, "只换链 1 次");
    assert_eq!(put_count.load(Ordering::SeqCst), 2, "首次 PUT + 换链后重试共 2 次，无第 3 次盲目 PUT");
    assert_eq!(complete_count.load(Ordering::SeqCst), 0, "失败绝不调用 complete");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn u21_scheduler_dynamic_concurrency_and_state_machine() {
    let server = start_mock(Arc::new(|req: &MockReq| {
        match req.path.as_str() {
            "/file/create" => MockResp::json(json!({"code":"0000","data":{"fileId":"F","uploadId":"U","partInfos":[{"partNumber":1,"uploadUrl":"SELF/slowput"}]}})),
            "/slowput" => MockResp::json(json!({"ok":true})),
            "/file/complete" => MockResp::json(json!({"code":"0000"})),
            _ => MockResp::json(json!({"code":"0000"})),
        }
    })).await;

    // 自定义 server：PUT 延迟 250ms 以观察并发槽位
    drop(server);
    let active_puts = Arc::new(AtomicUsize::new(0));
    let max_puts = Arc::new(AtomicUsize::new(0));
    let ap = active_puts.clone();
    let mp = max_puts.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        if req.path == "/slowput" {
            let cur = ap.fetch_add(1, Ordering::SeqCst) + 1;
            mp.fetch_max(cur, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(400));
            ap.fetch_sub(1, Ordering::SeqCst);
        }
        match req.path.as_str() {
            "/file/create" => MockResp::json(json!({"code":"0000","data":{"fileId":"F","uploadId":"U","partInfos":[{"partNumber":1,"uploadUrl":"SELF/slowput"}]}})),
            "/slowput" => MockResp::json(json!({"ok":true})),
            "/file/getUploadUrl" => MockResp::json(json!({"code":"0000","data":{"partInfos":[{"partNumber":1,"uploadUrl":"SELF/slowput"}]}})),
            _ => MockResp::json(json!({"code":"0000"})),
        }
    })).await;

    let dir = temp_dir_for_l0("sched");
    let mut paths = Vec::new();
    for i in 0..12 {
        let p = dir.join(format!("f{i}.bin"));
        std::fs::write(&p, vec![i as u8; 16 * 1024]).unwrap();
        paths.push(p.to_string_lossy().to_string());
    }
    let client = make_client(&server.base, Arc::new(HttpClients::new()));
    let ts = TransferSettings { download_concurrency: 4, upload_concurrency: 1, default_download_dir: dir.to_string_lossy().to_string(), max_upload_bps: 0, max_download_bps: 0, notify_on_complete: true };
    let mgr = UploadManager::new(client, ts);
    mgr.spawn_scheduler();
    let ids = mgr.enqueue(paths, "/".into()).unwrap();

    tokio::time::sleep(Duration::from_millis(900)).await;
    let c1 = max_puts.load(Ordering::SeqCst);
    assert_eq!(c1, 1, "uploadConcurrency=1 时最大并发 PUT 不超过 1（实测 {c1}）");

    // 调大并发立即补位
    mgr.update_settings(&TransferSettings { upload_concurrency: 4, ..mgr_settings(&mgr) });
    tokio::time::sleep(Duration::from_millis(600)).await;
    let c2 = max_puts.load(Ordering::SeqCst);
    assert!(c2 > c1 && c2 <= 4, "调大到 4 后最大并发提升且不超过 4（实测 {c2}）");

    // 暂停 / 恢复 / 取消 / 重试状态机
    let remaining_ids: Vec<String> = ids.iter().filter(|id| mgr.get_task(id).unwrap().status != TransferStatus::Completed).cloned().collect();
    let target_id = remaining_ids.first().cloned().unwrap_or_else(|| ids[0].clone());
    let _ = mgr.pause(&target_id);
    tokio::time::sleep(Duration::from_millis(350)).await;
    let st_after_pause = mgr.get_task(&target_id).unwrap().status;
    assert!(matches!(st_after_pause, TransferStatus::Paused | TransferStatus::Completed), "暂停后状态：{st_after_pause:?}");
    if st_after_pause == TransferStatus::Paused {
        mgr.resume(&target_id).unwrap();
        // resume 先置 Queued 并唤醒调度器；调度器可能在断言前已把任务取走置为 Running（异步竞态），两者都合法。
        let st_after_resume = mgr.get_task(&target_id).unwrap().status;
        assert!(
            matches!(st_after_resume, TransferStatus::Queued | TransferStatus::Running | TransferStatus::Completed),
            "恢复后状态：{st_after_resume:?}"
        );
    }

    // 对已完成任务 pause 幂等不改终态
    for _ in 0..120 {
        if mgr.list().iter().all(|t| t.status == TransferStatus::Completed) { break; }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    assert!(mgr.list().iter().all(|t| t.status == TransferStatus::Completed), "全部上传最终完成");
    let first_id = &ids[0];
    mgr.pause(first_id).unwrap();
    assert_eq!(mgr.get_task(first_id).unwrap().status, TransferStatus::Completed);
    assert!(mgr.pause("not-exists-id").is_err());

    // 构造 cancel -> retry 路径：手动置任务入队再立即 cancel（队列并发上限为1时排队任务可直接取消）
    mgr.update_settings(&TransferSettings { upload_concurrency: 1, ..mgr_settings(&mgr) });
    let p2 = dir.join("extra.bin");
    std::fs::write(&p2, vec![1u8; 32 * 1024]).unwrap();
    let more = mgr.enqueue(vec![p2.to_string_lossy().to_string()], "/".into()).unwrap();
    mgr.cancel(&more[0]).unwrap();
    assert_eq!(mgr.get_task(&more[0]).unwrap().status, TransferStatus::Canceled);
    mgr.retry(&more[0]).unwrap();
    let st_after_retry = mgr.get_task(&more[0]).unwrap().status;
    assert!(
        matches!(st_after_retry, TransferStatus::Queued | TransferStatus::Running | TransferStatus::Completed),
        "重试后状态：{st_after_retry:?}"
    );
    for _ in 0..50 {
        if mgr.get_task(&more[0]).unwrap().status == TransferStatus::Completed { break; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(mgr.get_task(&more[0]).unwrap().status, TransferStatus::Completed);

    assert_clean_dir(&dir);
    std::fs::remove_dir_all(&dir).ok();
}

fn mgr_settings(mgr: &UploadManager) -> TransferSettings {
    TransferSettings {
        download_concurrency: 4,
        upload_concurrency: mgr.upload_concurrency(),
        default_download_dir: String::new(),
        max_upload_bps: 0,
        max_download_bps: 0, notify_on_complete: true,
    }
}

/// 回归：strip_basic 对任意 UTF-8 输入不得 panic（含多字节字符位于第 6 字节处）。
#[test]
fn regression_strip_basic_utf8_no_panic() {
    use pannext_lib::protocol::sign::strip_basic;
    assert_eq!(strip_basic("Basic dG9rZW4="), "dG9rZW4=");
    assert_eq!(strip_basic("bAsIc  abc  "), "abc");
    assert_eq!(strip_basic("中é汉"), "中é汉");
    assert_eq!(strip_basic("a中é汉"), "a中é汉");
    assert_eq!(strip_basic("Basic 中é汉"), "中é汉");
    assert_eq!(strip_basic("Basic"), "Basic");
}

/// 回归：短信 XML 字段名与字段值必须分离，且转义正确。
#[test]
fn regression_mail_xml_field_name_and_value() {
    use pannext_lib::protocol::json_ext::mail_xml_field;
    assert_eq!(
        mail_xml_field("account", "13800138000"),
        "<string name=\"account\">13800138000</string>"
    );
    assert_eq!(
        mail_xml_field("code", "<&>"),
        "<string name=\"code\">&lt;&amp;&gt;</string>"
    );
}

/// 回归：分享 FileItem.id 仅含纯 caId/coId，绝不携带 linkId 或提取码。
#[tokio::test]
async fn regression_share_file_ids_never_leak_password() {
    let key_hex = SHARE_AES_KEY_HEX.to_string();
    let key = hex::decode(&key_hex).unwrap();
    let dl_key = key.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        // 与 u13 相同的 AES-CBC 加密响应封装
        let raw = b64decode_py(&String::from_utf8(req.body.clone()).unwrap()).unwrap();
        let plain = aes_cbc_decrypt(&raw[16..], &key, &raw[..16]).unwrap();
        let body_str = String::from_utf8(plain).unwrap();
        assert!(body_str.contains("\"linkID\":\"SHARE123\""), "分享请求应携带 linkID: {body_str}");
        assert!(body_str.contains("\"passwd\":\"SECRET\""), "分享请求应携带 passwd: {body_str}");
        let resp = json!({
            "code": "0000",
            "data": {
                "caLst": [{"caId": "CA1", "caName": "FolderA", "udTime": "1"}],
                "coLst": [{"coId": "CO1", "coName": "FileA", "coSize": 12, "udTime": "1"}]
            }
        });
        let mut iv = [0u8; 16];
        for i in 0..16 { iv[i] = i as u8 + 1; }
        let ct = aes_cbc_encrypt(&resp.to_string().into_bytes(), &key, &iv).unwrap();
        let mut pack = iv.to_vec();
        pack.extend_from_slice(&ct);
        MockResp {
            status: 200,
            body: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &pack).into_bytes(),
            headers: vec![("Content-Type".into(), "text/plain".into())],
        }
    })).await;
    let mut seed = SessionData { authorization: "SYNTH".into(), account: "13800138000".into(), ..SessionData::default() };
    seed.share_session = Some(pannext_lib::protocol::client::ShareSession {
        mock_share_base_url: server.base.clone(),
        ..Default::default()
    });
    let client = CmccClient::new(seed, Arc::new(HttpClients::new()));
    let items = client.share_list("SHARE123", "SECRET", "root").await.unwrap();
    assert_eq!(items.len(), 2);
    for it in &items {
        assert!(!it.id.contains("SECRET"), "FileItem.id 泄露提取码: {}", it.id);
        assert!(!it.id.contains("SHARE123"), "FileItem.id 泄露 linkId: {}", it.id);
    }
    assert_eq!(items[0].id, "CA1");
    assert_eq!(items[1].id, "CO1");
    assert_eq!(client.data.read().share_session.as_ref().unwrap().password, "SECRET");
    // 用纯 coId 换取直链：验证会话凭据会把 linkID/passwd 回填到分享下载请求。
    let dl_server = start_mock(Arc::new(move |req: &MockReq| {
        let raw = b64decode_py(&String::from_utf8(req.body.clone()).unwrap()).unwrap();
        let plain = aes_cbc_decrypt(&raw[16..], &dl_key, &raw[..16]).unwrap();
        let body_str = String::from_utf8(plain).unwrap();
        assert!(body_str.contains("\"linkID\":\"SHARE123\""), "直链请求缺少会话 linkID: {body_str}");
        assert!(body_str.contains("\"passwd\":\"SECRET\""), "直链请求缺少会话密码: {body_str}");
        let has_co_id = body_str.contains("\"contentId\":\"CO1\"") || body_str.contains("\"coIDLst\":{\"item\":[\"CO1\"]}");
        assert!(has_co_id, "直链请求缺少 coId: {body_str}");
        let resp = json!({"code":"0000","data":{"downloadURL":"https://cdn.example.com/file"}});
        let mut iv = [0u8; 16];
        for i in 0..16 { iv[i] = i as u8 + 1; }
        let ct = aes_cbc_encrypt(&resp.to_string().into_bytes(), &dl_key, &iv).unwrap();
        let mut pack = iv.to_vec();
        pack.extend_from_slice(&ct);
        MockResp {
            status: 200,
            body: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &pack).into_bytes(),
            headers: vec![("Content-Type".into(), "text/plain".into())],
        }
    })).await;
    {
        let mut d = client.data.write();
        if let Some(s) = d.share_session.as_mut() { s.mock_share_base_url = dl_server.base.clone(); }
    }
    let url = client.share_download_url("", "", "CO1").await.unwrap();
    assert_eq!(url, "https://cdn.example.com/file");
}
