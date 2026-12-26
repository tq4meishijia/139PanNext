//! F05 全盘关键词搜索测试：纯函数、签名请求路径（本地 Mock HTTP）、响应解析稳健性。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pannext_lib::protocol::client::{CmccClient, HttpClients, SessionData};
use pannext_lib::protocol::search::{
    build_search_body, map_search_row, normalize_keyword, parse_search_payload,
    parse_search_response, resolve_paging, scrub_sensitive, search_files_at, search_window,
    signed_search_headers, SearchFileItem, SearchTypeFilter, SEARCH_URL,
};
use pannext_lib::protocol::sign::{json_dumps, make_auth};
use pannext_lib::protocol::ApiErrorKind;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PHONE: &str = "13800138000";

fn logged_in_client() -> CmccClient {
    let seed = SessionData {
        authorization: make_auth(PHONE, "SYNTH|a|b|1893456000000"),
        account: PHONE.into(),
        domain_type: "personal_new".into(),
        ..SessionData::default()
    };
    CmccClient::new(seed, Arc::new(HttpClients::new()))
}

#[derive(Debug, Clone)]
struct Captured {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Captured {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// 极简 HTTP/1.1 Mock：记录每个请求（方法/路径/头/体），按序号返回脚本化响应。
struct MockSearch {
    base: String,
    captured: Arc<Mutex<Vec<Captured>>>,
    hits: Arc<AtomicUsize>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for MockSearch {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

impl MockSearch {
    fn requests(&self) -> Vec<Captured> {
        self.captured.lock().unwrap().clone()
    }
    fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

async fn start_mock(
    respond: Arc<dyn Fn(usize, &Captured) -> (u16, String) + Send + Sync>,
) -> MockSearch {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let captured: Arc<Mutex<Vec<Captured>>> = Arc::new(Mutex::new(Vec::new()));
    let hits = Arc::new(AtomicUsize::new(0));
    let cap2 = captured.clone();
    let hits2 = hits.clone();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let respond = respond.clone();
            let cap = cap2.clone();
            let hits = hits2.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(2048);
                let mut tmp = [0u8; 4096];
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
                let mut headers: Vec<(String, String)> = Vec::new();
                for l in lines {
                    if let Some((k, v)) = l.split_once(':') {
                        let (k, v) = (k.trim().to_string(), v.trim().to_string());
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
                let req = Captured {
                    method,
                    path,
                    headers,
                    body: String::from_utf8_lossy(&body).into_owned(),
                };
                let idx = hits.fetch_add(1, Ordering::SeqCst);
                cap.lock().unwrap().push(req.clone());
                let (status, resp_body) = respond(idx, &req);
                let reason = match status {
                    200 => "OK",
                    400 => "Bad Request",
                    403 => "Forbidden",
                    500 => "Internal Server Error",
                    502 => "Bad Gateway",
                    503 => "Service Unavailable",
                    _ => "Status",
                };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n",
                    resp_body.as_bytes().len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(resp_body.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    MockSearch { base, captured, hits, handle }
}

// ───────────────────────────── 纯函数：请求构造 ─────────────────────────────

#[test]
fn search_url_and_body_match_measured_shape() {
    assert_eq!(SEARCH_URL, "https://search-njs.yun.139.com/search/SearchFile");
    let body = build_search_body(PHONE, "test", 1, 100);
    assert_eq!(
        body,
        json!({
            "conditions": { "keyword": "test", "type": 0, "owner": PHONE },
            "showInfo": {
                "returnTotalCountFlag": true,
                "sortInfos": [],
                "startNum": 1,
                "stopNum": 100
            }
        })
    );
    // 没有任何未实测的服务端排序/时间/大小字段
    assert!(body["showInfo"].get("sort").is_none());
    assert!(body["conditions"].get("startTime").is_none());
    assert!(body["conditions"].get("size").is_none());
    assert_eq!(body["showInfo"]["sortInfos"], json!([]));
}

#[test]
fn search_window_is_one_based_inclusive() {
    assert_eq!(search_window(1, 50), (1, 50));
    assert_eq!(search_window(2, 50), (51, 100));
    assert_eq!(search_window(3, 100), (201, 300));
    assert_eq!(search_window(1, 1), (1, 1));
    // 第 2 页的请求体
    let b = build_search_body(PHONE, "中文", 2, 50);
    assert_eq!(b["showInfo"]["startNum"], 51);
    assert_eq!(b["showInfo"]["stopNum"], 100);
    assert_eq!(b["conditions"]["keyword"], "中文");
}

#[test]
fn normalize_keyword_handles_blank_length_chinese_and_specials() {
    assert_eq!(normalize_keyword("  test  ").unwrap(), "test");
    assert_eq!(normalize_keyword("年度报告 2026").unwrap(), "年度报告 2026");
    for bad in ["", "   ", "\t\n"] {
        assert!(normalize_keyword(bad).is_err(), "应拒绝空白关键词 {bad:?}");
    }
    let max = "字".repeat(100);
    assert_eq!(normalize_keyword(&max).unwrap().chars().count(), 100);
    assert!(normalize_keyword(&"字".repeat(101)).is_err());
    assert!(normalize_keyword("a\u{0000}b").is_err());
    assert!(normalize_keyword("a\nb").is_err());
    // 特殊字符原样保留（JSON 序列化会转义）
    let tricky = r#"a"b\c%d_e*f(1)[x]中文'&<>/"#;
    assert_eq!(normalize_keyword(tricky).unwrap(), tricky);
    let payload = json_dumps(&build_search_body(PHONE, tricky, 1, 50));
    let parsed: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(parsed["conditions"]["keyword"], tricky);
}

#[test]
fn resolve_paging_defaults_and_bounds() {
    assert_eq!(resolve_paging(None, None).unwrap(), (1, 50));
    assert_eq!(resolve_paging(Some(2), Some(100)).unwrap(), (2, 100));
    assert!(resolve_paging(Some(0), None).is_err());
    assert!(resolve_paging(Some(10_001), None).is_err());
    assert!(resolve_paging(None, Some(0)).is_err());
    assert!(resolve_paging(None, Some(101)).is_err());
}

#[test]
fn type_filter_parse_accepts_reported_aliases() {
    assert_eq!(SearchTypeFilter::parse(None).unwrap(), SearchTypeFilter::All);
    assert_eq!(SearchTypeFilter::parse(Some("")).unwrap(), SearchTypeFilter::All);
    assert_eq!(SearchTypeFilter::parse(Some("all")).unwrap(), SearchTypeFilter::All);
    assert_eq!(SearchTypeFilter::parse(Some("0")).unwrap(), SearchTypeFilter::All);
    assert_eq!(SearchTypeFilter::parse(Some("folder")).unwrap(), SearchTypeFilter::Folder);
    assert_eq!(SearchTypeFilter::parse(Some("dir")).unwrap(), SearchTypeFilter::Folder);
    assert_eq!(SearchTypeFilter::parse(Some("2")).unwrap(), SearchTypeFilter::Folder);
    assert_eq!(SearchTypeFilter::parse(Some("file")).unwrap(), SearchTypeFilter::File);
    assert_eq!(SearchTypeFilter::parse(Some("FILE")).unwrap(), SearchTypeFilter::File);
    assert!(SearchTypeFilter::parse(Some("video")).is_err());
    assert!(SearchTypeFilter::parse(Some("1; delete")).is_err());
}

// ───────────────────────────── 纯函数：行映射 ─────────────────────────────

#[test]
fn map_row_type_string_2_is_dir_and_numeric_type_supported() {
    let dir = map_search_row(&json!({
        "fileId": "d1", "name": "照片", "type": "2", "category": "folder",
        "parentFileId": "root", "namePath": "/照片", "idPath": "/d1",
        "size": 0, "updatedAt": "2026-01-01 10:00:00"
    }))
    .unwrap();
    assert!(dir.is_dir);
    assert_eq!(dir.file_type, "2");
    assert_eq!(dir.parent_file_id, "root");
    assert_eq!(dir.name_path, "/照片");
    assert_eq!(dir.id_path, "/d1");
    assert_eq!(dir.id, "d1");

    let file_num = map_search_row(&json!({
        "fileId": "f1", "name": "a.pdf", "type": 1, "category": "file",
        "parentFileId": "d1", "size": "1024"
    }))
    .unwrap();
    assert!(!file_num.is_dir);
    assert_eq!(file_num.file_type, "1");
    assert_eq!(file_num.size, 1024);
    assert_eq!(file_num.parent_file_id, "d1");

    let dir_num = map_search_row(&json!({ "fileId": "d2", "name": "b", "type": 2 })).unwrap();
    assert!(dir_num.is_dir);
    assert_eq!(dir_num.file_type, "2");

    // 无 type 字段按文件处理，未崩溃
    let no_type = map_search_row(&json!({ "fileId": "f2", "name": "c.txt" })).unwrap();
    assert!(!no_type.is_dir);
    assert_eq!(no_type.file_type, "");
}

#[test]
fn map_row_falls_back_for_missing_fields_and_rejects_identityless_rows() {
    // 缺 name / fileId：从 namePath / idPath 末段推导
    let r = map_search_row(&json!({
        "namePath": "/我的文档/2026/报告.docx",
        "idPath": "/root/a/b/c42"
    }))
    .unwrap();
    assert_eq!(r.name, "报告.docx");
    assert_eq!(r.id, "c42");
    assert_eq!(r.size, 0);
    assert_eq!(r.updated, "");
    assert_eq!(r.category, "");
    assert!(!r.is_dir);

    // 别名：id / fileName / parentId / fileSize
    let alias = map_search_row(&json!({
        "id": "x9", "fileName": "别名.txt", "parentId": "p1",
        "fileSize": 7, "updateTime": "t", "type": "1"
    }))
    .unwrap();
    assert_eq!(alias.id, "x9");
    assert_eq!(alias.name, "别名.txt");
    assert_eq!(alias.parent_file_id, "p1");
    assert_eq!(alias.size, 7);
    assert_eq!(alias.updated, "t");

    // 完全无身份信息：丢弃
    assert!(map_search_row(&json!({})).is_none());
    assert!(map_search_row(&json!({"size": 3, "type": "1"})).is_none());
    assert!(map_search_row(&json!(null)).is_none());
    assert!(map_search_row(&json!("str")).is_none());
    assert!(map_search_row(&json!({"namePath": "/", "idPath": ""})).is_none());

    // id 兜底为名字
    let only_name = map_search_row(&json!({"name": "无名氏.txt"})).unwrap();
    assert_eq!(only_name.id, "无名氏.txt");
    assert_eq!(only_name.name, "无名氏.txt");

    // 非法 size 归零，不报错
    let bad_size = map_search_row(&json!({"id": "z", "name": "z", "size": "abc"})).unwrap();
    assert_eq!(bad_size.size, 0);
}

// ───────────────────────────── 纯函数：分页载荷解析 ─────────────────────────────

fn rows_payload(rows: Value) -> Value {
    json!({ "resultCode": 0, "count": rows.as_array().map(|a| a.len()).unwrap_or(0), "total": 5, "rows": rows })
}

#[test]
fn parse_payload_total_count_and_has_more() {
    let rows = json!([
        {"fileId": "f1", "name": "a.txt", "type": "1"},
        {"fileId": "d1", "name": "dir", "type": "2"},
        {"fileId": "f2", "name": "b.txt", "type": "1"}
    ]);
    // 实测形状：resultCode/count/total/rows（已解包）
    let r = parse_search_payload(&rows_payload(rows.clone()), "a", 1, 2, SearchTypeFilter::All);
    assert_eq!(r.keyword, "a");
    assert_eq!(r.page, 1);
    assert_eq!(r.page_size, 2);
    assert_eq!(r.start_num, 1);
    assert_eq!(r.stop_num, 2);
    assert_eq!(r.total, 5);
    assert_eq!(r.count, 3);
    assert!(r.total_exact);
    assert!(r.has_more); // seen_through=3 < total=5
    assert_eq!(r.items.len(), 3);
    assert_eq!(r.type_filter, "all");
    // 序列化是 camelCase，前端可直接吃
    let v = serde_json::to_value(&r).unwrap();
    for key in ["pageSize", "startNum", "stopNum", "hasMore", "totalExact", "typeFilter", "items"] {
        assert!(v.get(key).is_some(), "缺少字段 {key}");
    }
    assert_eq!(v["items"][0]["parentFileId"], "");
    assert_eq!(v["items"][1]["type"], "2");
    assert_eq!(v["items"][1]["isDir"], true);
    assert_eq!(v["items"][0]["isDir"], false);
}

#[test]
fn parse_payload_filters_only_current_page_items() {
    let rows = json!([
        {"fileId": "f1", "name": "a.txt", "type": "1"},
        {"fileId": "d1", "name": "dir", "type": "2"},
        {"fileId": "f2", "name": "b.txt", "type": "1"}
    ]);
    let folders = parse_search_payload(&rows_payload(rows.clone()), "x", 1, 50, SearchTypeFilter::Folder);
    assert_eq!(folders.items.len(), 1);
    assert_eq!(folders.items[0].id, "d1");
    assert_eq!(folders.total, 5, "total 保持服务端全类型计数");
    assert_eq!(folders.count, 3);
    assert_eq!(folders.type_filter, "folder");

    let files = parse_search_payload(&rows_payload(rows), "x", 1, 50, SearchTypeFilter::File);
    assert_eq!(files.items.len(), 2);
    assert!(files.items.iter().all(|i| !i.is_dir));
    assert_eq!(files.type_filter, "file");
}

#[test]
fn parse_payload_missing_or_inconsistent_total() {
    // total 缺失 → 回退 count
    let v = json!({"resultCode": 0, "count": 2, "rows": [{"fileId":"a","name":"a"},{"fileId":"b","name":"b"}]});
    let r = parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All);
    assert_eq!(r.total, 2);
    assert_eq!(r.count, 2);
    assert!(r.total_exact);
    assert!(!r.has_more);

    // total/count 都缺失 → 按已见条目推算，不精确
    let v = json!({"resultCode": 0, "rows": [{"fileId":"a","name":"a"}]});
    let r = parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All);
    assert_eq!(r.total, 1);
    assert!(!r.total_exact);
    assert!(!r.has_more);

    // 都缺失且整页 → 假定还有下一页
    let rows: Vec<Value> = (0..3).map(|i| json!({"fileId": format!("f{i}"), "name": "n"})).collect();
    let v = json!({"resultCode": 0, "rows": rows});
    let r = parse_search_payload(&v, "k", 1, 3, SearchTypeFilter::All);
    assert!(!r.total_exact);
    assert_eq!(r.total, 3);
    assert!(r.has_more);

    // total 小于已返回条目数（异常计数）→ 抬升到已见上界，不再声称 has_more
    let v = json!({"resultCode": 0, "total": 1, "count": 1, "rows": [
        {"fileId":"a","name":"a"},{"fileId":"b","name":"b"},{"fileId":"c","name":"c"}
    ]});
    let r = parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All);
    assert_eq!(r.total, 3);
    assert!(!r.has_more);
    assert_eq!(r.count, 1);

    // 字符串数字与负数/非数字
    let v = json!({"resultCode": 0, "total": "12", "count": "4", "rows": []});
    let r = parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All);
    assert_eq!(r.total, 12);
    assert_eq!(r.count, 4);
    assert!(!r.has_more);
    let v = json!({"resultCode": 0, "total": -3, "count": "x", "rows": [{"fileId":"a","name":"a"}]});
    let r = parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All);
    assert_eq!(r.total, 1);
    assert_eq!(r.count, 1);
    assert_eq!(r.count, r.items.len() as u64);

    // 空 rows + total>0 → 无更多
    let v = json!({"resultCode": 0, "total": 30, "count": 0, "rows": []});
    let r = parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All);
    assert!(r.items.is_empty());
    assert!(!r.has_more);
    assert_eq!(r.total, 30);
}

#[test]
fn parse_payload_second_page_offsets_and_filtered_empty_page_keeps_has_more() {
    // 第 2 页 startNum=51；返回 2 行，total=100 → 还有更多
    let v = json!({"resultCode": 0, "total": 100, "count": 2, "rows": [
        {"fileId":"a","name":"a.txt","type":"1"},{"fileId":"b","name":"b.txt","type":"1"}
    ]});
    let r = parse_search_payload(&v, "k", 2, 50, SearchTypeFilter::Folder);
    assert_eq!(r.start_num, 51);
    assert_eq!(r.stop_num, 100);
    assert!(r.items.is_empty(), "当前页没有目录");
    assert!(r.has_more, "不能因类型筛选清空本页而误判无更多");
    assert_eq!(r.total, 100);

    // 第 2 页 total 缺失 → total 至少为 51-1+2=52
    let v = json!({"resultCode": 0, "rows": [{"fileId":"a","name":"a"},{"fileId":"b","name":"b"}]});
    let r = parse_search_payload(&v, "k", 2, 50, SearchTypeFilter::All);
    assert_eq!(r.total, 52);
    assert!(!r.has_more);
}

#[test]
fn parse_payload_reads_aliased_row_containers_and_drops_bad_rows() {
    // rows 内混入无效行：无效行丢弃，但 total 仍按服务端值
    let v = json!({"resultCode": 0, "total": 9, "rows": [{"fileId":"a","name":"a"}, "bad", null, {"size": 1}]});
    let r = parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All);
    assert_eq!(r.items.len(), 1);
    assert_eq!(r.total, 9);

    // 别名容器：list / data 为数组 / 顶层数组作为 rows 字段
    let v = json!({"resultCode": 0, "list": [{"fileId":"x","name":"x"}]});
    assert_eq!(parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All).items.len(), 1);
    let v = json!({"resultCode": 0, "data": [{"fileId":"y","name":"y"}]});
    assert_eq!(parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All).items.len(), 1);
    // 完全没有 rows → 空结果不报错
    let v = json!({"resultCode": 0, "total": 0});
    let r = parse_search_payload(&v, "k", 1, 50, SearchTypeFilter::All);
    assert!(r.items.is_empty());
    assert_eq!(r.total, 0);
    assert!(!r.has_more);
}

// ───────────────────────────── 纯函数：响应信封/错误 ─────────────────────────────

#[test]
fn parse_response_accepts_top_level_and_wrapped_envelopes() {
    let top = br#"{"resultCode":0,"count":1,"total":1,"rows":[]}"#;
    let v = parse_search_response(200, top).unwrap();
    assert_eq!(v["resultCode"], 0);

    let wrapped = br#"{"code":"0000","data":{"resultCode":0,"count":2,"total":2,"rows":[{"fileId":"a"}]}}"#;
    let v = parse_search_response(200, wrapped).unwrap();
    assert_eq!(v["data"]["count"], 2);

    let str_code = br#"{"resultCode":"0","rows":[]}"#;
    assert!(parse_search_response(200, str_code).is_ok());

    // resultCode 缺失但 rows 存在、无失败标记 → 视作成功
    assert!(parse_search_response(200, br#"{"rows":[{"fileId":"a"}]}"#).is_ok());
    assert!(parse_search_response(200, br#"{"code":"0000","rows":[]}"#).is_ok());
}

#[test]
fn parse_response_surfaces_failures_and_scrubs_account() {
    // 业务失败：resultCode != 0
    let raw = format!(
        "{{\"resultCode\":1001,\"message\":\"账号 {PHONE} 查询失败\",\"rows\":[]}}"
    );
    let e = parse_search_response(200, raw.as_bytes()).unwrap_err();
    assert_eq!(e.kind, ApiErrorKind::Business);
    assert!(e.message.starts_with("ERR_API:全局搜索失败："), "{}", e.message);
    assert!(e.message.contains("查询失败"));
    assert!(!e.message.contains(PHONE), "错误信息泄露手机号：{}", e.message);
    assert!(e.message.contains("1**********"));

    // 嵌套 data.resultCode 失败
    let e = parse_search_response(
        200,
        br#"{"code":"0000","data":{"resultCode":500,"desc":"backend busy","rows":[]}}"#,
    )
    .unwrap_err();
    assert!(e.message.contains("backend busy"), "{}", e.message);

    // HTTP 非 200 即使 body 成功也报错
    let e = parse_search_response(502, br#"{"resultCode":0,"rows":[]}"#).unwrap_err();
    assert!(e.message.contains("全局搜索失败"));
    assert!(e.message.contains("502") || e.message.contains("HTTP"));

    // success:false
    let e = parse_search_response(200, br#"{"success":false,"msg":"denied"}"#).unwrap_err();
    assert!(e.message.contains("denied"), "{}", e.message);

    // 非 JSON
    let e = parse_search_response(200, b"<html>phone 13800138000</html>").unwrap_err();
    assert!(e.message.contains("响应非 JSON"));
    assert!(!e.message.contains(PHONE));

    // JSON 但不是对象
    assert!(parse_search_response(200, b"[]").is_err());
    assert!(parse_search_response(200, b"null").is_err());

    // 业务失败没有 message 时给出码值，不 panic
    let e = parse_search_response(200, br#"{"resultCode":40004}"#).unwrap_err();
    assert!(e.message.contains("40004"), "{}", e.message);
    assert!(e.message.contains("HTTP 200"));
}

#[test]
fn scrub_sensitive_masks_phones_and_basic_tokens() {
    assert_eq!(scrub_sensitive("联系 13800138000 或 19912345678"), "联系 1********** 或 1**********");
    let masked = scrub_sensitive("Authorization: Basic QWJjZGVmZ2hpamtsbW5vcA==");
    assert!(!masked.contains("QWJjZGVmZ2hpamtsbW5vcA=="), "{masked}");
    assert!(masked.contains("Basic ***"));
    // 非手机号的短数字串不误伤
    assert_eq!(scrub_sensitive("共 42 项，大小 12345"), "共 42 项，大小 12345");
}

// ───────────────────────────── 签名请求路径（Mock HTTP） ─────────────────────────────

#[tokio::test]
async fn search_files_at_posts_signed_body_and_parses_rows() {
    let mock = start_mock(Arc::new(|_i, _req| {
        (
            200,
            json!({
                "resultCode": 0, "count": 2, "total": 3,
                "rows": [
                    {"fileId":"d1","name":"照片","type":"2","category":"folder","parentFileId":"root","namePath":"/照片","idPath":"/d1"},
                    {"fileId":"f1","name":"报告.pdf","type":"1","category":"file","parentFileId":"d1","namePath":"/照片/报告.pdf","idPath":"/d1/f1","size":1234,"updatedAt":"2026-01-01 10:00:00"}
                ]
            })
            .to_string(),
        )
    }))
    .await;
    let client = logged_in_client();
    let url = format!("{}/search/SearchFile", mock.base);
    let r = search_files_at(&client, &url, "  照片  ", None, Some(1), Some(100)).await.unwrap();

    assert_eq!(r.keyword, "照片");
    assert_eq!(r.total, 3);
    assert_eq!(r.count, 2);
    assert!(r.has_more);
    assert_eq!(r.items.len(), 2);
    assert!(r.items[0].is_dir);
    assert_eq!(r.items[0].file_type, "2");
    assert_eq!(r.items[0].parent_file_id, "root");
    assert!(!r.items[1].is_dir);
    assert_eq!(r.items[1].name_path, "/照片/报告.pdf");
    assert_eq!(r.items[1].size, 1234);
    assert_eq!(r.items[1].updated, "2026-01-01 10:00:00");

    // 校验真实发出的 HTTP 请求
    assert_eq!(mock.hits(), 1);
    let reqs = mock.requests();
    let req = &reqs[0];
    assert_eq!(req.method, "POST");
    assert_eq!(req.path, "/search/SearchFile");

    // 签名头齐全：Authorization(Basic 凭据)、Mcloud-Sign(ts,rnd,sign)、Mcloud-Route、Caller 等
    let auth = req.header("Authorization").expect("缺 Authorization");
    assert!(auth.starts_with("Basic "), "{auth}");
    assert!(!auth.contains(PHONE), "Authorization 不应是明文手机号");
    let sign = req.header("Mcloud-Sign").expect("缺 Mcloud-Sign");
    let parts: Vec<&str> = sign.split(',').collect();
    assert_eq!(parts.len(), 3, "Mcloud-Sign 应为 ts,rnd,sign：{sign}");
    assert!(!parts[2].is_empty(), "签名为空");
    // 指纹自校验：sign 必须是对「实际发出的 body + ts + rnd」计算的结果
    let expected = pannext_lib::protocol::sign::cal_sign(&req.body, parts[0], parts[1]);
    assert_eq!(parts[2], expected, "Mcloud-Sign 签名与请求体不匹配");
    assert_eq!(req.header("Mcloud-Route"), Some("001"));
    assert_eq!(req.header("Caller"), Some("web"));
    assert_eq!(req.header("Mcloud-Version"), Some("7.14.0"));
    assert!(req.header("Content-Type").unwrap_or("").starts_with("application/json"));
    // 搜索走 personal_new 域：x-SvcType 应为 1
    let svc = req.header("x-SvcType").or_else(|| req.header("X-SvcType"));
    if let Some(s) = svc {
        assert_eq!(s, "1");
    }

    // 请求体符合实测结构：owner 手机号只在请求体里；startNum/stopNum 按分页换算
    let body: Value = serde_json::from_str(&req.body).unwrap();
    assert_eq!(body["conditions"]["keyword"], "照片");
    assert_eq!(body["conditions"]["type"], 0);
    assert_eq!(body["conditions"]["owner"], PHONE);
    assert_eq!(body["showInfo"]["returnTotalCountFlag"], true);
    assert_eq!(body["showInfo"]["sortInfos"], json!([]));
    assert_eq!(body["showInfo"]["startNum"], 1);
    assert_eq!(body["showInfo"]["stopNum"], 100);
}

#[tokio::test]
async fn search_files_at_second_page_and_client_type_filter() {
    let mock = start_mock(Arc::new(|_i, _req| {
        (
            200,
            json!({
                "resultCode": 0, "count": 2, "total": 70,
                "rows": [
                    {"fileId":"f9","name":"a.txt","type":"1"},
                    {"fileId":"d9","name":"目录","type":"2"}
                ]
            })
            .to_string(),
        )
    }))
    .await;
    let client = logged_in_client();
    let url = format!("{}/search/SearchFile", mock.base);
    let r = search_files_at(&client, &url, "a", Some("folder"), Some(2), Some(50)).await.unwrap();
    assert_eq!(r.items.len(), 1);
    assert_eq!(r.items[0].id, "d9");
    assert_eq!(r.type_filter, "folder");
    assert_eq!(r.total, 70);
    assert!(r.has_more); // seen 51..52 < 70
    let req = &mock.requests()[0];
    let body: Value = serde_json::from_str(&req.body).unwrap();
    // 类型筛选是客户端行为：服务端 conditions.type 仍为 0
    assert_eq!(body["conditions"]["type"], 0);
    assert_eq!(body["showInfo"]["startNum"], 51);
    assert_eq!(body["showInfo"]["stopNum"], 100);
}

#[tokio::test]
async fn search_files_at_default_paging_uses_1_to_50() {
    let mock = start_mock(Arc::new(|_i, _req| {
        (200, json!({"resultCode":0,"count":0,"total":0,"rows":[]}).to_string())
    }))
    .await;
    let client = logged_in_client();
    let url = format!("{}/search/SearchFile", mock.base);
    let r = search_files_at(&client, &url, "x", None, None, None).await.unwrap();
    assert_eq!(r.page, 1);
    assert_eq!(r.page_size, 50);
    assert!(r.items.is_empty());
    let body: Value = serde_json::from_str(&mock.requests()[0].body).unwrap();
    assert_eq!(body["showInfo"]["startNum"], 1);
    assert_eq!(body["showInfo"]["stopNum"], 50);
}

#[tokio::test]
async fn invalid_params_never_hit_network() {
    let mock = start_mock(Arc::new(|_i, _req| (200, "{}".to_string()))).await;
    let url = format!("{}/search/SearchFile", mock.base);
    let client = logged_in_client();

    // 空关键词
    for kw in ["", "   ", "\t\n"] {
        let e = search_files_at(&client, &url, kw, None, None, None).await.unwrap_err();
        assert_eq!(e.kind, ApiErrorKind::Business);
        assert!(e.message.starts_with("ERR_PARAM"), "{}", e.message);
    }
    // 超长关键词
    let e = search_files_at(&client, &url, &"字".repeat(101), None, None, None).await.unwrap_err();
    assert!(e.message.starts_with("ERR_PARAM"));
    // 非法类型筛选
    let e = search_files_at(&client, &url, "x", Some("video"), None, None).await.unwrap_err();
    assert!(e.message.starts_with("ERR_PARAM"));
    // 分页越界
    for (p, s) in [(Some(0), None), (Some(10_001), None), (None, Some(0)), (None, Some(101))] {
        let e = search_files_at(&client, &url, "x", None, p, s).await.unwrap_err();
        assert!(e.message.starts_with("ERR_PARAM"), "{}", e.message);
    }
    assert_eq!(mock.hits(), 0, "参数非法不得发起网络请求");
}

#[tokio::test]
async fn not_logged_in_or_missing_account_is_auth_error_without_request() {
    let mock = start_mock(Arc::new(|_i, _req| (200, "{}".to_string()))).await;
    let url = format!("{}/search/SearchFile", mock.base);

    let anon = CmccClient::new(SessionData::default(), Arc::new(HttpClients::new()));
    let e = search_files_at(&anon, &url, "x", None, None, None).await.unwrap_err();
    assert_eq!(e.kind, ApiErrorKind::Auth);

    // 有鉴权但账号为空
    let seed = SessionData {
        authorization: make_auth(PHONE, "SYNTH|a|b|1893456000000"),
        account: "".into(),
        ..SessionData::default()
    };
    let no_account = CmccClient::new(seed, Arc::new(HttpClients::new()));
    let e = search_files_at(&no_account, &url, "x", None, None, None).await.unwrap_err();
    assert_eq!(e.kind, ApiErrorKind::Auth);
    assert!(e.message.contains("账号"), "{}", e.message);
    assert_eq!(mock.hits(), 0);
}

#[tokio::test]
async fn server_business_error_is_not_retried_and_phone_is_scrubbed() {
    let mock = start_mock(Arc::new(move |_i, _req| {
        (
            200,
            format!("{{\"resultCode\":20001,\"message\":\"用户 {PHONE} 无权限\",\"rows\":[]}}"),
        )
    }))
    .await;
    let client = logged_in_client();
    let url = format!("{}/search/SearchFile", mock.base);
    let e = search_files_at(&client, &url, "x", None, None, None).await.unwrap_err();
    assert_eq!(e.kind, ApiErrorKind::Business);
    assert!(e.message.starts_with("ERR_API:全局搜索失败："), "{}", e.message);
    assert!(!e.message.contains(PHONE), "{}", e.message);
    assert_eq!(mock.hits(), 1, "业务失败不应重试");
}

#[tokio::test]
async fn server_5xx_is_retried_then_succeeds() {
    let mock = start_mock(Arc::new(|i, _req| {
        if i < 2 {
            (503, json!({"resultCode": 0, "rows": []}).to_string())
        } else {
            (
                200,
                json!({"resultCode":0,"count":1,"total":1,"rows":[{"fileId":"ok","name":"ok","type":"1"}]}).to_string(),
            )
        }
    }))
    .await;
    let client = logged_in_client();
    let url = format!("{}/search/SearchFile", mock.base);
    let r = search_files_at(&client, &url, "x", None, None, None).await.unwrap();
    assert_eq!(r.items.len(), 1);
    assert_eq!(r.items[0].id, "ok");
    assert_eq!(mock.hits(), 3, "503 两次后第三次成功");
}

#[tokio::test]
async fn server_5xx_exhausted_returns_error() {
    let mock = start_mock(Arc::new(|_i, _req| (500, "oops".to_string()))).await;
    let client = logged_in_client();
    let url = format!("{}/search/SearchFile", mock.base);
    let e = search_files_at(&client, &url, "x", None, None, None).await.unwrap_err();
    assert_eq!(e.kind, ApiErrorKind::Business);
    assert!(e.message.contains("全局搜索失败"));
    assert_eq!(mock.hits(), 3, "5xx 共重试 2 次（3 次尝试）");
}

#[tokio::test]
async fn network_failure_returns_network_error_after_retries() {
    // 占一个端口后立即释放，得到一个基本确定无人监听的地址
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let client = logged_in_client();
    let url = format!("http://{addr}/search/SearchFile");
    let started = std::time::Instant::now();
    let e = search_files_at(&client, &url, "x", None, None, None).await.unwrap_err();
    assert_eq!(e.kind, ApiErrorKind::Network);
    assert!(e.message.contains("已自动重试 2 次"), "{}", e.message);
    assert!(started.elapsed() >= std::time::Duration::from_millis(800), "应等待两次退避");
}

#[test]
fn signed_search_headers_include_signature_and_personal_domain() {
    // 即使用户当前域是 family，搜索签名域也固定 personal_new
    let mut seed = SessionData {
        authorization: make_auth(PHONE, "SYNTH|a|b|1893456000000"),
        account: PHONE.into(),
        domain_type: "family".into(),
        ..SessionData::default()
    };
    seed.client_type = "web".into();
    let client = CmccClient::new(seed, Arc::new(HttpClients::new()));
    let payload = json_dumps(&build_search_body(PHONE, "k", 1, 50));
    let headers = signed_search_headers(&client, &payload);
    let find = |name: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str());
    assert!(find("Authorization").unwrap().starts_with("Basic "));
    assert_eq!(find("Mcloud-Sign").unwrap().split(',').count(), 3);
    assert_eq!(find("x-SvcType"), Some("1"), "personal_new 域 SvcType=1（family 才是 2）");
    assert_eq!(find("Content-Type"), Some("application/json"));
    assert!(find("Mcloud-Route").is_some());
}

#[test]
fn search_file_item_serde_roundtrip() {
    let item: SearchFileItem = serde_json::from_value(json!({
        "id": "f1", "name": "a.txt", "isDir": false, "type": "1", "category": "file",
        "parentFileId": "d1", "namePath": "/d/a.txt", "idPath": "/d/f1", "size": 5, "updated": ""
    }))
    .unwrap();
    assert_eq!(item.file_type, "1");
    let back = serde_json::to_value(&item).unwrap();
    assert_eq!(back["type"], "1");
    assert!(back.get("fileType").is_none());
}
