//! F06 我的分享管理：本地回环 Mock 传输测试（不联网、不使用真实凭据/真实链接）。
//! 覆盖：加密请求体字段与枚举、列表分页/空/业务失败、取消逐项成败（部分失败）、
//! 创建接口 mcsCode 业务错误映射。所有链接、提取码、账号均为合成值。

use std::sync::{Arc, Mutex};

use pannext_lib::protocol::client::{CmccClient, HttpClients, SessionData, ShareSession};
use pannext_lib::protocol::crypto::{aes_cbc_decrypt, b64decode_py};
use pannext_lib::protocol::share_manage_api::{
    create_share, list_shares_at, revoke_shares_at, CreateShareInput, LIST_PATHNAME, DEL_PATHNAME, CREATE_PATH,
};
use pannext_lib::protocol::sign::make_auth;
use pannext_lib::protocol::SHARE_AES_KEY_HEX;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct MockReq {
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl MockReq {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

struct MockResp {
    status: u16,
    body: Vec<u8>,
}

impl MockResp {
    fn json(v: Value) -> Self {
        Self { status: 200, body: v.to_string().into_bytes() }
    }
    fn status(status: u16, v: Value) -> Self {
        Self { status, body: v.to_string().into_bytes() }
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
                    if buf.len() > 65536 { return; }
                }
                let head_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                let mut lines = head_text.lines();
                let first = lines.next().unwrap_or("").to_string();
                let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                let mut content_len = 0usize;
                let mut headers: Vec<(String, String)> = Vec::new();
                for l in lines {
                    if let Some((k, v)) = l.split_once(':') {
                        let k = k.trim().to_string();
                        let v = v.trim().to_string();
                        if k.eq_ignore_ascii_case("content-length") {
                            content_len = v.parse().unwrap_or(0);
                        }
                        headers.push((k, v));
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
                let req = MockReq { path, headers, body };
                let resp = tokio::task::spawn_blocking(move || h(&req)).await.unwrap();
                let reason = match resp.status {
                    200 => "OK",
                    500 => "Internal Server Error",
                    _ => "Status",
                };
                let hdr = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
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

fn logged_in_client(share_base: Option<&str>) -> CmccClient {
    let mut seed = SessionData {
        authorization: make_auth("13800138000", "SYNTH|a|b|1893456000000"),
        account: "13800138000".into(),
        user_domain_id: "dom-synthetic".into(),
        domain_type: "personal_new".into(),
        ..SessionData::default()
    };
    seed.share_session = share_base.map(|b| ShareSession {
        link_id: String::new(),
        password: String::new(),
        mock_share_base_url: b.to_string(),
    });
    CmccClient::new(seed, Arc::new(HttpClients::new()))
}

fn decrypt_share_request(body: &[u8]) -> Value {
    let key = hex::decode(SHARE_AES_KEY_HEX).unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    let raw = b64decode_py(&text).unwrap();
    assert!(raw.len() >= 16, "加密 payload 至少包含 IV");
    let plain = aes_cbc_decrypt(&raw[16..], &key, &raw[..16]).unwrap();
    serde_json::from_slice(&plain).unwrap()
}

fn create_input() -> CreateShareInput {
    CreateShareInput {
        item_ids: vec!["co-1".into(), " co-2 ".into(), "co-1".into()],
        expires: "7d".into(),
        password: "auto".into(),
        name: "测试分享".into(),
    }
}

#[tokio::test]
async fn create_share_posts_encrypted_verified_body_and_parses_result() {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_h = seen.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        assert_eq!(req.path, "/mock-share/richlifeApp/devapp/IOutLink/getOutLink");
        // 加密 POST 仍应带有登录会话头
        assert!(req.header("authorization").map(|v| v.starts_with("Basic ")).unwrap_or(false));
        let body = decrypt_share_request(&req.body);
        seen_h.lock().unwrap().push(body);
        MockResp::json(json!({
            "code": "0",
            "success": true,
            "data": {
                "getOutLinkResSet": [{
                    "linkID": "LID-SYNTH-1",
                    "linkUrl": "https://example.invalid/s/LID-SYNTH-1",
                    "passwd": "TEST",
                    "objID": "OBJ-SYNTH-1",
                    "autoFillPasswdLink": "https://example.invalid/auto/OBJ-SYNTH-1"
                }]
            }
        }))
    }))
    .await;
    let client = logged_in_client(Some(&format!("{}/mock-share", server.base)));
    let out = create_share(&client, &create_input()).await.unwrap();
    assert_eq!(out.link_id, "LID-SYNTH-1");
    assert_eq!(out.link_url, "https://example.invalid/s/LID-SYNTH-1");
    assert_eq!(out.passwd, "TEST");
    assert_eq!(out.obj_id, "OBJ-SYNTH-1");
    assert_eq!(out.auto_fill_passwd_link, "https://example.invalid/auto/OBJ-SYNTH-1");

    let bodies = seen.lock().unwrap();
    assert_eq!(bodies.len(), 1);
    let req = &bodies[0]["getOutLinkReq"];
    assert_eq!(req["linkType"], 0);
    assert_eq!(req["subLinkType"], 0);
    assert_eq!(req["encrypt"], 1);
    assert_eq!(req["passwdAutoFill"], 1);
    assert_eq!(req["pubType"], 1);
    assert_eq!(req["period"], 7);
    assert_eq!(req["periodUnit"], 1);
    assert_eq!(req["dedicatedName"], "测试分享");
    assert_eq!(req["coIDLst"]["item"], json!(["co-1", "co-2"]));
    assert_eq!(req["caIDLst"]["item"], json!([]));
    assert_eq!(req["userDomainId"], "dom-synthetic");
    assert_eq!(req["extInfo"]["shareChannel"], 3001);
    assert_eq!(req["commonAccountInfo"]["account"], json!(13800138000i64));
    assert_eq!(req["commonAccountInfo"]["accountType"], 1);
}

#[tokio::test]
async fn create_share_one_day_without_code_and_permanent_omit_period() {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_h = seen.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        let body = decrypt_share_request(&req.body);
        seen_h.lock().unwrap().push(body);
        MockResp::json(json!({
            "code": "0", "success": true,
            "data": { "getOutLinkResSet": [{
                "linkID": "LID-SYNTH-2", "linkUrl": "https://example.invalid/s/LID-SYNTH-2",
                "passwd": "", "objID": "OBJ-SYNTH-2"
            }] }
        }))
    }))
    .await;
    let client = logged_in_client(Some(&format!("{}/mock-share", server.base)));

    let mut input = create_input();
    input.item_ids = vec!["co-9".into()];
    input.expires = "1d".into();
    input.password = "none".into();
    let out = create_share(&client, &input).await.unwrap();
    assert_eq!(out.link_id, "LID-SYNTH-2");
    assert_eq!(out.passwd, "");

    input.expires = "permanent".into();
    input.password = "auto".into();
    create_share(&client, &input).await.unwrap();

    let bodies = seen.lock().unwrap();
    assert_eq!(bodies.len(), 2);
    let one_day = &bodies[0]["getOutLinkReq"];
    assert_eq!(one_day["period"], 1);
    assert_eq!(one_day["encrypt"], 0);
    assert_eq!(one_day["passwdAutoFill"], 0);
    assert_eq!(one_day["coIDLst"]["item"], json!(["co-9"]));
    let forever = &bodies[1]["getOutLinkReq"];
    assert!(forever.get("period").is_none(), "长期分享不应发送 period");
    assert_eq!(forever["encrypt"], 1);
}

#[tokio::test]
async fn create_share_surfaces_mcs_code_business_errors() {
    for (code, expect) in [
        ("200000768", "名称含敏感词"),
        ("9470", "名称含敏感词"),
        ("200000400", "文件不存在"),
        ("200000403", "账号异常"),
        ("999999999", "错误码 999999999"),
    ] {
        let server = start_mock(Arc::new(move |_req: &MockReq| {
            MockResp::json(json!({
                "code": "0", "success": false, "mcsCode": code, "desc": ""
            }))
        }))
        .await;
        let client = logged_in_client(Some(&format!("{}/mock-share", server.base)));
        let err = create_share(&client, &create_input()).await.unwrap_err();
        assert!(
            err.message.contains(expect),
            "mcsCode {code} 的提示应包含 {expect}，实际：{}",
            err.message
        );
        if code != "999999999" {
            assert!(err.message.contains(code), "提示应附带服务端错误码 {code}");
        }
        assert!(!err.message.contains("TEST"), "错误消息不能泄露提取码");
    }
}

#[tokio::test]
async fn create_share_validation_errors_never_hit_network() {
    let calls = Arc::new(Mutex::new(0usize));
    let calls_h = calls.clone();
    let server = start_mock(Arc::new(move |_req: &MockReq| {
        *calls_h.lock().unwrap() += 1;
        MockResp::json(json!({"code": "0", "success": true}))
    }))
    .await;
    let client = logged_in_client(Some(&format!("{}/mock-share", server.base)));
    let mut bad = create_input();
    bad.item_ids.clear();
    let err = create_share(&client, &bad).await.unwrap_err();
    assert!(err.message.starts_with("ERR_PARAM:"), "{}", err.message);
    bad = create_input();
    bad.expires = "30d".into();
    let err = create_share(&client, &bad).await.unwrap_err();
    assert!(err.message.starts_with("ERR_PARAM:"), "{}", err.message);
    bad = create_input();
    bad.password = "1234".into();
    let err = create_share(&client, &bad).await.unwrap_err();
    assert!(err.message.starts_with("ERR_PARAM:"), "{}", err.message);
    assert_eq!(*calls.lock().unwrap(), 0);

    // 非 personal_new 域拒绝创建（网页端实测只在个人云创建）
    let mut seed = SessionData {
        authorization: make_auth("13800138000", "SYNTH|a|b|1893456000000"),
        account: "13800138000".into(),
        domain_type: "family".into(),
        ..SessionData::default()
    };
    seed.share_session = Some(ShareSession {
        link_id: String::new(),
        password: String::new(),
        mock_share_base_url: format!("{}/mock-share", server.base),
    });
    let family_client = CmccClient::new(seed, Arc::new(HttpClients::new()));
    let err = create_share(&family_client, &create_input()).await.unwrap_err();
    assert_eq!(err.kind, pannext_lib::protocol::ApiErrorKind::Unsupported);
    assert_eq!(*calls.lock().unwrap(), 0);
}

#[tokio::test]
async fn list_shares_sends_qry_type_pagination_and_parses_pages() {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_h = seen.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        assert_eq!(req.path, LIST_PATHNAME);
        assert!(req.header("authorization").map(|v| v.starts_with("Basic ")).unwrap_or(false));
        assert!(
            req.header("mcloud-sign").map(|v| !v.is_empty()).unwrap_or(false),
            "列表请求应带 mcloud-sign 签名头"
        );
        let body = req.json();
        let b_num = body["getOutLinkLstReq"]["bNum"].as_u64().unwrap();
        seen_h.lock().unwrap().push(body);
        let item = |id: &str, expire: i64, invalid: i64, owner: &str| json!({
            "linkID": id,
            "url": format!("https://example.invalid/s/{id}"),
            "passwd": "TEST",
            "encrypt": 1,
            "pubType": 1,
            "lkName": format!("合成分享-{id}"),
            "objType": 2,
            "owner": owner,
            "ctTime": 1_700_000_000_000i64,
            "expireTime": expire,
            "isOutLinkInvalid": invalid,
            "dlTimes": "12", "svTimes": "0", "brwTimes": 3,
            "smallThumbnail": "https://example.invalid/t.png"
        });
        if b_num == 1 {
            MockResp::json(json!({"code":"0","success":true,"data":{"getOutLinkLstRes":{
                "count": 101,
                "outLinks": [
                    item("LID-A", 0, 0, "+8613800138000"),
                    item("LID-B", 1_600_000_000_000i64, 0, "")
                ]
            }}}))
        } else {
            MockResp::json(json!({"code":"0","success":true,"data":{"getOutLinkLstRes":{
                "count": "101",
                "outLinks": [item("LID-C", 4_000_000_000_000i64, 1, "13900001111")]
            }}}))
        }
    }))
    .await;
    let client = logged_in_client(None);

    let page1 = list_shares_at(&client, &server.base, 2, 1, 100).await.unwrap();
    assert_eq!(page1.qry_type, 2);
    assert_eq!(page1.page, 1);
    assert_eq!(page1.page_size, 100);
    assert_eq!(page1.total, 101);
    assert!(page1.has_more);
    assert_eq!(page1.items.len(), 2);
    let a = &page1.items[0];
    assert_eq!(a.link_id, "LID-A");
    assert_eq!(a.url, "https://example.invalid/s/LID-A");
    assert_eq!(a.name, "合成分享-LID-A");
    assert_eq!(a.owner, "138****8000");
    assert_eq!(a.passwd, "TEST");
    assert_eq!(a.encrypt, 1);
    assert_eq!(a.pub_type, 1);
    assert_eq!(a.obj_type, 2);
    assert_eq!(a.dl_times, 12);
    assert_eq!(a.brw_times, 3);
    assert_eq!(a.status, "active");
    assert_eq!(a.expire_time, 0);
    assert_eq!(page1.items[1].status, "expired");
    assert_eq!(page1.items[1].owner, "");

    let page2 = list_shares_at(&client, &server.base, 2, 2, 100).await.unwrap();
    assert_eq!(page2.page, 2);
    assert_eq!(page2.total, 101);
    assert!(!page2.has_more);
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].link_id, "LID-C");
    assert_eq!(page2.items[0].owner, "139****1111");
    assert_eq!(page2.items[0].status, "expired");

    let bodies = seen.lock().unwrap();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[0]["getOutLinkLstReq"], json!({
        "needSetAccount": true, "srt": 1, "srtDr": 0, "bNum": 1, "eNum": 100, "qryType": 2
    }));
    assert_eq!(bodies[1]["getOutLinkLstReq"], json!({
        "needSetAccount": true, "srt": 1, "srtDr": 0, "bNum": 101, "eNum": 200, "qryType": 2
    }));
}

#[tokio::test]
async fn list_shares_empty_null_data_and_business_failure() {
    let mode = Arc::new(Mutex::new(0u8));
    let mode_h = mode.clone();
    let server = start_mock(Arc::new(move |_req: &MockReq| {
        match *mode_h.lock().unwrap() {
            0 => MockResp::json(json!({"code":"0","success":true,"data":{"getOutLinkLstRes":{"count":0,"outLinks":[]}}})),
            1 => MockResp::json(json!({"code":"0","success":true,"data":null})),
            2 => MockResp::status(200, json!({"code":"200000403","success":false,"message":"账号异常，请重新登录"})),
            _ => MockResp::json(json!({"code":"0","success":true,"data":{"unexpected":{}}})),
        }
    }))
    .await;
    let client = logged_in_client(None);

    let empty = list_shares_at(&client, &server.base, 1, 1, 100).await.unwrap();
    assert!(empty.items.is_empty());
    assert_eq!(empty.total, 0);
    assert!(!empty.has_more);

    *mode.lock().unwrap() = 1;
    let null_data = list_shares_at(&client, &server.base, 1, 1, 100).await.unwrap();
    assert!(null_data.items.is_empty());
    assert!(!null_data.has_more);

    *mode.lock().unwrap() = 2;
    let err = list_shares_at(&client, &server.base, 1, 1, 100).await.unwrap_err();
    assert!(err.message.starts_with("ERR_API:获取分享列表失败："), "{}", err.message);
    assert!(err.message.contains("账号异常"), "{}", err.message);

    *mode.lock().unwrap() = 3;
    let err = list_shares_at(&client, &server.base, 1, 1, 100).await.unwrap_err();
    assert!(err.message.contains("缺少 getOutLinkLstRes"), "{}", err.message);
}

#[tokio::test]
async fn list_shares_validation_happens_before_network() {
    let calls = Arc::new(Mutex::new(0usize));
    let calls_h = calls.clone();
    let server = start_mock(Arc::new(move |_req: &MockReq| {
        *calls_h.lock().unwrap() += 1;
        MockResp::json(json!({"code":"0","success":true,"data":null}))
    }))
    .await;
    let client = logged_in_client(None);
    for (qry, page, size) in [(0, 1, 100), (3, 1, 100), (1, 0, 100), (1, 1, 0), (1, 1, 101)] {
        let err = list_shares_at(&client, &server.base, qry, page, size).await.unwrap_err();
        assert!(err.message.starts_with("ERR_PARAM:"), "qry={qry} page={page} size={size}: {}", err.message);
    }
    assert_eq!(*calls.lock().unwrap(), 0);

    // 未登录也应在发请求前被拒绝（使用不存在的端口地址即可证明没有网络调用）
    let anonymous = CmccClient::default();
    let err = list_shares_at(&anonymous, "http://127.0.0.1:1", 1, 1, 100).await.unwrap_err();
    assert_eq!(err.kind, pannext_lib::protocol::ApiErrorKind::Auth);
}

#[tokio::test]
async fn revoke_shares_reports_partial_failure_honestly_and_calls_one_id_per_request() {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_h = seen.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        assert_eq!(req.path, DEL_PATHNAME);
        let body = req.json();
        let ids = body["delOutLinkReq"]["linkIDs"].as_array().cloned().unwrap_or_default();
        assert_eq!(ids.len(), 1, "逐个取消：每次 delOutLink 只带一个 linkID");
        seen_h.lock().unwrap().push(body);
        match ids[0].as_str().unwrap_or("") {
            "LID-FAIL" => MockResp::json(json!({
                "code": "500001", "success": false, "message": "系统繁忙，请稍后再试"
            })),
            "LID-AUTH" => MockResp::json(json!({
                "code": "400001", "success": false, "message": "分享已失效或无权取消"
            })),
            _ => MockResp::json(json!({"code": "0", "success": true, "data": true})),
        }
    }))
    .await;
    let client = logged_in_client(None);
    let result = revoke_shares_at(
        &client,
        &server.base,
        &[
            "LID-OK1".into(),
            "LID-FAIL".into(),
            "LID-AUTH".into(),
            "LID-OK2".into(),
        ],
    )
    .await
    .unwrap();
    assert_eq!(result.total, 4);
    assert_eq!(result.succeeded, 2);
    assert!(!result.all_succeeded);
    assert_eq!(result.failed.len(), 2);
    assert_eq!(result.failed[0].link_id, "LID-FAIL");
    assert!(result.failed[0].error.starts_with("ERR_API:取消分享失败："), "{}", result.failed[0].error);
    assert!(result.failed[0].error.contains("系统繁忙"), "{}", result.failed[0].error);
    assert_eq!(result.failed[1].link_id, "LID-AUTH");
    assert!(result.failed[1].error.contains("分享已失效或无权取消"));

    let bodies = seen.lock().unwrap();
    assert_eq!(bodies.len(), 4);
    let sent: Vec<String> = bodies
        .iter()
        .map(|b| b["delOutLinkReq"]["linkIDs"][0].as_str().unwrap().to_string())
        .collect();
    assert_eq!(sent, vec!["LID-OK1", "LID-FAIL", "LID-AUTH", "LID-OK2"]);
}

#[tokio::test]
async fn revoke_shares_all_success_dedupes_and_rejects_bad_input() {
    let seen: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_h = seen.clone();
    let server = start_mock(Arc::new(move |req: &MockReq| {
        let body = req.json();
        seen_h.lock().unwrap().push(body);
        MockResp::json(json!({"code": "0", "success": true, "data": true}))
    }))
    .await;
    let client = logged_in_client(None);

    let result = revoke_shares_at(&client, &server.base, &["LID-1".into(), " LID-2 ".into(), "LID-1".into()]).await.unwrap();
    assert_eq!(result.total, 2);
    assert_eq!(result.succeeded, 2);
    assert!(result.failed.is_empty());
    assert!(result.all_succeeded);
    {
        let bodies = seen.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies[0], json!({"delOutLinkReq": {"linkIDs": ["LID-1"]}}));
        assert_eq!(bodies[1], json!({"delOutLinkReq": {"linkIDs": ["LID-2"]}}));
    }

    let err = revoke_shares_at(&client, &server.base, &[]).await.unwrap_err();
    assert!(err.message.starts_with("ERR_PARAM:"), "{}", err.message);
    let err = revoke_shares_at(&client, &server.base, &[" ".into()]).await.unwrap_err();
    assert!(err.message.starts_with("ERR_PARAM:"), "{}", err.message);
    let many: Vec<String> = (0..51).map(|i| format!("LID-{i}")).collect();
    let err = revoke_shares_at(&client, &server.base, &many).await.unwrap_err();
    assert!(err.message.contains("50"), "{}", err.message);
    assert_eq!(seen.lock().unwrap().len(), 2, "非法输入不应发出请求");
}

#[tokio::test]
async fn revoke_shares_reports_failure_when_server_returns_false_with_http_200() {
    let server = start_mock(Arc::new(move |_req: &MockReq| {
        MockResp::status(500, json!({"code": "500", "success": false, "message": "服务暂时不可用"}))
    }))
    .await;
    let client = logged_in_client(None);
    let result = revoke_shares_at(&client, &server.base, &["LID-ONLY".into()]).await.unwrap();
    assert_eq!(result.total, 1);
    assert_eq!(result.succeeded, 0);
    assert!(!result.all_succeeded);
    assert_eq!(result.failed.len(), 1);
    assert_eq!(result.failed[0].link_id, "LID-ONLY");
    assert!(result.failed[0].error.contains("服务暂时不可用") || result.failed[0].error.contains("HTTP 500"),
        "应真实反馈失败原因：{}", result.failed[0].error);
}

#[test]
fn constants_match_verified_endpoints() {
    assert_eq!(CREATE_PATH, "/richlifeApp/devapp/IOutLink/getOutLink");
    assert_eq!(LIST_PATHNAME, "/orchestration/personalCloud-rebuild/outlink/v1.0/getOutLinkList");
    assert_eq!(DEL_PATHNAME, "/orchestration/personalCloud-rebuild/outlink/v1.0/delOutLink");
}
