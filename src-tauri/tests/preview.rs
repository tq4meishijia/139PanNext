//! F11 应用内预览：远端文本抓取的 Mock HTTP 集成测试。
//!
//! 全部请求打向本机 127.0.0.1 的临时 Mock 服务器（不访问外网）；
//! 放宽策略 `allow_loopback_http=true` 仅用于把 http://127.0.0.1:<port> 指向 Mock。

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pannext_lib::protocol::preview::{
    fetch_text_preview, validate_preview_url, PreviewError, UrlPolicy, TEXT_PREVIEW_MAX_REDIRECTS,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

struct Mock {
    base: String,
    hits: Arc<AtomicUsize>,
    handle: tokio::task::JoinHandle<()>,
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn start_mock() -> Mock {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_for_task = hits.clone();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let hits = hits_for_task.clone();
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(1024);
                let mut tmp = [0u8; 2048];
                loop {
                    match stream.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 32 * 1024 {
                        break;
                    }
                }
                let head = String::from_utf8_lossy(&buf).into_owned();
                let path = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_string();
                if path.starts_with("/redirect-loop") {
                    // 统计重定向循环命中次数，验证不会无限跟随
                    let n = hits.fetch_add(1, Ordering::SeqCst);
                    if n > 20 {
                        return;
                    }
                }
                let (status, ctype, body): (&str, Option<&str>, Vec<u8>) = match path.as_str() {
                    "/text" => ("200 OK", Some("text/plain; charset=utf-8"), "hello 世界\nline2".as_bytes().to_vec()),
                    "/bom" => ("200 OK", Some("text/plain; charset=utf-8"), "\u{feff}bom-text".as_bytes().to_vec()),
                    "/json" => ("200 OK", Some("application/json"), br#"{"ok":true}"#.to_vec()),
                    "/octet" => ("200 OK", Some("application/octet-stream"), b"octet-stream text".to_vec()),
                    "/no-ct" => ("200 OK", None, b"no content-type".to_vec()),
                    "/empty" => ("200 OK", Some("text/plain"), Vec::new()),
                    "/lossy" => ("200 OK", Some("text/plain; charset=utf-8"), vec![b'a', 0xFF, b'b']),
                    "/big" => {
                        let mut v = vec![b'x'; 700 * 1024];
                        v[..5].copy_from_slice(b"START");
                        v[700 * 1024 - 3..].copy_from_slice(b"END");
                        ("200 OK", Some("text/plain"), v)
                    }
                    "/png" => ("200 OK", Some("image/png"), b"\x89PNG\r\n\x1a\nbinary".to_vec()),
                    "/binary-body" => ("200 OK", Some("text/plain"), b"abc\x00\x01\x02def".to_vec()),
                    "/magic-body" => ("200 OK", Some("application/octet-stream"), b"%PDF-1.7\nbody".to_vec()),
                    "/redirect-ok" => {
                        // 相对跳转，目标仍为回环地址
                        write_response(&mut stream, "302 Found", Some("text/plain"), b"", Some("/text")).await;
                        return;
                    }
                    "/redirect-evil" => {
                        write_response(&mut stream, "302 Found", Some("text/plain"), b"", Some("http://evil.example.com/x")).await;
                        return;
                    }
                    "/redirect-proto" => {
                        write_response(&mut stream, "302 Found", Some("text/plain"), b"", Some("file:///C:/Windows/win.ini")).await;
                        return;
                    }
                    "/redirect-missing" => {
                        write_response(&mut stream, "302 Found", Some("text/plain"), b"", None).await;
                        return;
                    }
                    p if p.starts_with("/redirect-loop") => {
                        write_response(&mut stream, "302 Found", Some("text/plain"), b"", Some("/redirect-loop")).await;
                        return;
                    }
                    "/status/401" => ("401 Unauthorized", Some("text/plain"), b"denied".to_vec()),
                    "/status/403" => ("403 Forbidden", Some("text/plain"), b"denied".to_vec()),
                    "/status/404" => ("404 Not Found", Some("text/plain"), b"missing".to_vec()),
                    "/status/410" => ("410 Gone", Some("text/plain"), b"gone".to_vec()),
                    "/status/429" => ("429 Too Many Requests", Some("text/plain"), b"slow down".to_vec()),
                    "/status/500" => ("500 Internal Server Error", Some("text/plain"), b"boom".to_vec()),
                    "/status/504" => ("504 Gateway Timeout", Some("text/plain"), b"timeout".to_vec()),
                    "/slow" => {
                        tokio::time::sleep(Duration::from_millis(900)).await;
                        ("200 OK", Some("text/plain"), b"late".to_vec())
                    }
                    _ => ("404 Not Found", Some("text/plain"), b"not found".to_vec()),
                };
                write_response(&mut stream, status, ctype, &body, None).await;
            });
        }
    });
    Mock { base, hits, handle }
}

async fn write_response(
    stream: &mut tokio::net::TcpStream,
    status: &str,
    ctype: Option<&str>,
    body: &[u8],
    location: Option<&str>,
) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(ct) = ctype {
        head.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if let Some(loc) = location {
        head.push_str(&format!("Location: {loc}\r\n"));
    }
    head.push_str("\r\n");
    // 客户端可能在读满上限后主动断开，忽略写入错误。
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(body).await;
    let _ = stream.flush().await;
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .unwrap()
}

fn relaxed() -> UrlPolicy {
    UrlPolicy { allow_loopback_http: true }
}

fn url_for(base: &str, path: &str) -> url::Url {
    validate_preview_url(&format!("{base}{path}"), &relaxed()).unwrap()
}

const T: Duration = Duration::from_secs(5);

#[tokio::test]
async fn fetch_text_plain_utf8_ok() {
    let mock = start_mock().await;
    let out = fetch_text_preview(&client(), &url_for(&mock.base, "/text"), &relaxed(), 512 * 1024, T)
        .await
        .unwrap();
    assert_eq!(out.text, "hello 世界\nline2");
    assert!(!out.truncated && !out.lossy);
}

#[tokio::test]
async fn fetch_text_strips_bom_and_accepts_json_octet_and_missing_ct() {
    let mock = start_mock().await;
    let c = client();
    for (path, want) in [("/bom", "bom-text"), ("/json", "{\"ok\":true}"), ("/octet", "octet-stream text"), ("/no-ct", "no content-type")] {
        let out = fetch_text_preview(&c, &url_for(&mock.base, path), &relaxed(), 1024, T).await.unwrap();
        assert_eq!(out.text, want, "{path}");
        assert!(!out.truncated);
    }
    let empty = fetch_text_preview(&c, &url_for(&mock.base, "/empty"), &relaxed(), 1024, T).await.unwrap();
    assert_eq!(empty.text, "");
    assert!(!empty.truncated);
}

#[tokio::test]
async fn fetch_text_invalid_utf8_is_lossy_not_error() {
    let mock = start_mock().await;
    let out = fetch_text_preview(&client(), &url_for(&mock.base, "/lossy"), &relaxed(), 1024, T)
        .await
        .unwrap();
    assert!(out.lossy);
    assert!(out.text.contains('a') && out.text.contains('b') && out.text.contains('\u{FFFD}'));
}

#[tokio::test]
async fn fetch_text_truncates_at_max_bytes_and_does_not_read_whole_body() {
    let mock = start_mock().await;
    // 700KB 的响应，上限只给 1KB：只保留前 1KB 并标记 truncated
    let out = fetch_text_preview(&client(), &url_for(&mock.base, "/big"), &relaxed(), 1024, T)
        .await
        .unwrap();
    assert!(out.truncated);
    assert_eq!(out.text.len(), 1024);
    assert!(out.text.starts_with("START"));
    assert!(!out.text.contains("END"));
    // 上限远大于响应时不截断
    let full = fetch_text_preview(&client(), &url_for(&mock.base, "/big"), &relaxed(), 2 * 1024 * 1024, T)
        .await
        .unwrap();
    assert!(!full.truncated);
    assert_eq!(full.text.len(), 700 * 1024);
    assert!(full.text.ends_with("END"));
    // 上限恰好等于响应长度：不算截断
    let exact = fetch_text_preview(&client(), &url_for(&mock.base, "/text"), &relaxed(), "hello 世界\nline2".len(), T)
        .await
        .unwrap();
    assert!(!exact.truncated);
    assert_eq!(exact.text, "hello 世界\nline2");
}

#[tokio::test]
async fn fetch_text_truncates_inside_multibyte_char_safely() {
    let mock = start_mock().await;
    // "hello 世界\nline2" 中 "世" 从字节偏移 6 开始（3 字节）；上限 7 会切开字符 → lossy 但不 panic
    let out = fetch_text_preview(&client(), &url_for(&mock.base, "/text"), &relaxed(), 7, T)
        .await
        .unwrap();
    assert!(out.truncated);
    assert!(out.text.starts_with("hello \u{FFFD}") || out.text.starts_with("hello "));
    assert!(out.lossy);
}

#[tokio::test]
async fn fetch_text_rejects_non_text_content_type_and_binary_body() {
    let mock = start_mock().await;
    let c = client();
    assert_eq!(
        fetch_text_preview(&c, &url_for(&mock.base, "/png"), &relaxed(), 1024, T).await,
        Err(PreviewError::NotText)
    );
    assert_eq!(
        fetch_text_preview(&c, &url_for(&mock.base, "/binary-body"), &relaxed(), 1024, T).await,
        Err(PreviewError::Binary)
    );
    assert_eq!(
        fetch_text_preview(&c, &url_for(&mock.base, "/magic-body"), &relaxed(), 1024, T).await,
        Err(PreviewError::Binary)
    );
}

#[tokio::test]
async fn fetch_text_follows_allowed_redirect() {
    let mock = start_mock().await;
    let out = fetch_text_preview(&client(), &url_for(&mock.base, "/redirect-ok"), &relaxed(), 1024, T)
        .await
        .unwrap();
    assert_eq!(out.text, "hello 世界\nline2");
}

#[tokio::test]
async fn fetch_text_refuses_redirect_to_disallowed_host_or_scheme() {
    let mock = start_mock().await;
    let c = client();
    assert_eq!(
        fetch_text_preview(&c, &url_for(&mock.base, "/redirect-evil"), &relaxed(), 1024, T).await,
        Err(PreviewError::RedirectNotAllowed)
    );
    assert_eq!(
        fetch_text_preview(&c, &url_for(&mock.base, "/redirect-proto"), &relaxed(), 1024, T).await,
        Err(PreviewError::RedirectNotAllowed)
    );
    assert_eq!(
        fetch_text_preview(&c, &url_for(&mock.base, "/redirect-missing"), &relaxed(), 1024, T).await,
        Err(PreviewError::MissingLocation)
    );
}

#[tokio::test]
async fn fetch_text_stops_redirect_loop_after_limit() {
    let mock = start_mock().await;
    let res = fetch_text_preview(&client(), &url_for(&mock.base, "/redirect-loop"), &relaxed(), 1024, T).await;
    assert_eq!(res, Err(PreviewError::TooManyRedirects));
    // 初始请求 + 最多 TEXT_PREVIEW_MAX_REDIRECTS 次跟随（每次 302 都计数）
    let hits = mock.hits.load(Ordering::SeqCst);
    assert!(hits <= TEXT_PREVIEW_MAX_REDIRECTS + 2, "hits={hits}");
    assert!(hits >= 2, "hits={hits}");
}

#[tokio::test]
async fn fetch_text_maps_http_errors_to_stable_codes() {
    let mock = start_mock().await;
    let c = client();
    let cases = [
        ("/status/401", 401, "ERR_AUTH_EXPIRED"),
        ("/status/403", 403, "ERR_AUTH_EXPIRED"),
        ("/status/404", 404, "ERR_NOT_FOUND"),
        ("/status/410", 410, "ERR_NOT_FOUND"),
        ("/status/429", 429, "ERR_API"),
        ("/status/500", 500, "ERR_NETWORK"),
        ("/status/504", 504, "ERR_TIMEOUT"),
    ];
    for (path, status, code) in cases {
        let err = fetch_text_preview(&c, &url_for(&mock.base, path), &relaxed(), 1024, T)
            .await
            .unwrap_err();
        assert_eq!(err, PreviewError::Http { status }, "{path}");
        let ipc = err.to_ipc_err();
        assert!(ipc.starts_with(&format!("{code}:")), "{path}: {ipc}");
        // 错误文案不包含 URL / 签名
        assert!(!ipc.contains("127.0.0.1") && !ipc.contains("http"), "{path}: {ipc}");
    }
}

#[tokio::test]
async fn fetch_text_times_out_on_slow_server() {
    let mock = start_mock().await;
    let t0 = std::time::Instant::now();
    let err = fetch_text_preview(
        &client(),
        &url_for(&mock.base, "/slow"),
        &relaxed(),
        1024,
        Duration::from_millis(150),
    )
    .await
    .unwrap_err();
    assert_eq!(err, PreviewError::Timeout);
    assert_eq!(err.code(), "ERR_TIMEOUT");
    assert!(t0.elapsed() < Duration::from_millis(900), "should abort before slow server responds");
}

#[tokio::test]
async fn fetch_text_connection_refused_is_network_error() {
    // 先占一个端口再释放，随后对其发起请求 → 连接被拒绝
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = validate_preview_url(&format!("http://127.0.0.1:{port}/text"), &relaxed()).unwrap();
    let err = fetch_text_preview(&client(), &url, &relaxed(), 1024, T).await.unwrap_err();
    assert_eq!(err, PreviewError::Network);
    assert_eq!(err.code(), "ERR_NETWORK");
}

#[tokio::test]
async fn strict_policy_rejects_loopback_before_any_request() {
    // 生产默认策略：即使是本地 Mock 的 http 地址也必须被拒绝（未发请求）
    let mock = start_mock().await;
    let raw = format!("{}/text", mock.base);
    assert!(validate_preview_url(&raw, &UrlPolicy::default()).is_err());
    assert!(mock.hits.load(Ordering::SeqCst) == 0);
}
