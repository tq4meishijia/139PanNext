use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use pannext_lib::aria2::Aria2Manager;
use pannext_lib::aria2::rpc::Aria2RpcClient;
use pannext_lib::types::{DownloadSourceKind, DownloadStatus, TransferSettings};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn start_local_http(payload: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let data = payload.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut read_total = 0;
                loop {
                    let n = match stream.read(&mut buf[read_total..]).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    read_total += n;
                    if buf[..read_total].windows(4).any(|w| w == b"\r\n\r\n") { break; }
                    if read_total >= 4090 { return; }
                }
                let req_text = String::from_utf8_lossy(&buf[..read_total]).to_lowercase();
                let is_slow = req_text.contains("/slow");
                let mut start = 0usize;
                let mut end = data.len();
                let mut status_line = "HTTP/1.1 200 OK\r\n";
                if let Some(pos) = req_text.find("range: bytes=") {
                    let spec = &req_text[pos + 13..];
                    let spec = spec.split_whitespace().next().unwrap_or("");
                    if let Some((a, b)) = spec.split_once('-') {
                        if let Ok(s) = a.parse::<usize>() {
                            start = s.min(data.len());
                            if let Ok(e) = b.parse::<usize>() {
                                end = (e + 1).min(data.len());
                            }
                            if start > 0 || end < data.len() {
                                status_line = "HTTP/1.1 206 Partial Content\r\n";
                            }
                        }
                    }
                }
                if is_slow && start >= data.len() {
                    start = 0;
                    end = data.len();
                }
                let slice = if start <= end { &data[start..end] } else { &data[0..0] };
                let content_range = format!("Content-Range: bytes {}-{}/{}\r\n", start, end.saturating_sub(1), data.len());
                let header = format!(
                    "{status_line}Content-Length: {}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\n{content_range}Connection: close\r\n\r\n",
                    slice.len()
                );
                if stream.write_all(header.as_bytes()).await.is_err() { return; }
                if is_slow {
                    for chunk in slice.chunks(16 * 1024) {
                        if stream.write_all(chunk).await.is_err() { return; }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                } else {
                    let _ = stream.write_all(slice).await;
                    let _ = stream.shutdown().await;
                }
            });
        }
    });
    (format!("http://127.0.0.1:{}", addr.port()), handle)
}

fn assert_owned_temp_dir(p: &Path) {
    let prefix = p.file_name().unwrap().to_string_lossy();
    assert!(prefix.starts_with("pannext-aria2-test-") || prefix.starts_with("aria2-test-"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn aria2_real_engine_downloads_and_controls_tasks() {
    let mut dir: PathBuf = std::env::temp_dir().join(format!("pannext-aria2-test-{}-{}", std::process::id(), chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)));
    match std::fs::create_dir_all(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            // On some Windows sandboxes the process's temp root is not writable;
            // fall back to a unique workspace-local directory.
            let fallback = std::env::current_dir().unwrap().join(format!("aria2-test-{}-{}", std::process::id(), chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)));
            std::fs::create_dir_all(&fallback).expect("create aria2 test data directory");
            dir = fallback;
        }
        Err(e) => panic!("create aria2 test data directory: {e}"),
    }
    let payload: Vec<u8> = (0..2 * 1024 * 1024).map(|i| ((i * 31 + 7) % 251) as u8).collect();
    let (base_url, server_handle) = start_local_http(payload.clone()).await;

    let settings = TransferSettings {
        download_concurrency: 2,
        upload_concurrency: 2,
        default_download_dir: dir.to_string_lossy().to_string(),
        max_upload_bps: 0,
        max_download_bps: 0, notify_on_complete: true,
    };
    let mgr = Arc::new(Aria2Manager::new());
    let st = mgr.start(&settings).await.expect("start aria2 engine");
    assert_eq!(st.state, pannext_lib::types::DownloadEngineState::Running);

    // 1. getVersion 正常 + 错误 secret 鉴权失败
    let rpc = mgr.rpc().await.unwrap();
    assert_eq!(rpc.get_version().await.unwrap(), "1.37.0");
    let port: u16 = rpc.url.trim_start_matches("http://127.0.0.1:").trim_end_matches("/jsonrpc").parse().unwrap();
    let bad_rpc = Aria2RpcClient::new(port, "definitely-wrong-secret");
    assert!(bad_rpc.get_version().await.is_err());
    let pid = mgr.child_pid().await.unwrap();

    // 2. 真实下载 2MB 并逐字节比对
    let url = format!("{base_url}/file.bin");
    let gid = mgr.add_download(&url, &settings.default_download_dir, "test-file.bin", DownloadSourceKind::Url, None, None, None, 1000).await.expect("add uri");
    let mut completed = false;
    for _ in 0..80 {
        mgr.refresh_now().await;
        if let Some(t) = mgr.cached_task(&gid) {
            if t.status == DownloadStatus::Complete {
                assert_eq!(t.name, "test-file.bin");
                assert_eq!(t.total_bytes, payload.len() as u64);
                assert_eq!(t.completed_bytes, payload.len() as u64);
                assert!((t.progress - 1.0).abs() < 1e-6);
                completed = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(completed, "download did not complete in time");
    let on_disk = tokio::fs::read(dir.join("test-file.bin")).await.unwrap();
    assert_eq!(on_disk.len(), payload.len());
    assert_eq!(on_disk, payload);

    // 3. changeGlobalOption / getGlobalOption 热改并发
    mgr.change_global_options(serde_json::json!({"max-concurrent-downloads": "3"})).await.unwrap();
    assert_eq!(mgr.get_global_option("max-concurrent-downloads").await.unwrap(), serde_json::json!("3"));

    // 4. pause / unpause / remove（本地慢速流）
    let slow_gid = mgr.add_download(&format!("{base_url}/slow.bin"), &settings.default_download_dir, "slow.bin", DownloadSourceKind::Url, None, None, None, 2000).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    mgr.refresh_now().await;
    mgr.pause_gid(&slow_gid).await.unwrap();
    mgr.refresh_now().await;
    let paused_status = mgr.cached_task(&slow_gid).map(|t| t.status);
    assert!(matches!(paused_status, Some(DownloadStatus::Paused) | Some(DownloadStatus::Waiting)), "got {:?}", paused_status);
    mgr.resume_gid(&slow_gid).await.unwrap();
    mgr.refresh_now().await;
    mgr.remove_gid(&slow_gid).await.unwrap();
    assert!(mgr.cached_task(&slow_gid).is_none());

    // 5. 优雅退出并确认进程已退出
    mgr.shutdown_clean().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("aria2c"), "aria2c process still alive: {stdout}");

    server_handle.abort();
    assert_owned_temp_dir(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
}
