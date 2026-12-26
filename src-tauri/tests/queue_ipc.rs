//! F16 端到端集成测试：真实 Windows 命名管道 + 临时数据目录，不启动真实 GUI、aria2 或账号请求。
#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pannext_lib::ai::{catalog, AiContext};
use pannext_lib::queue_ipc::{self, EndpointState, WireResponse, PROTOCOL_VERSION};
use pannext_lib::state::AppState;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

fn temp_dir(tag: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(1);
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("f16-queue-ipc");
    let _ = std::fs::create_dir_all(&base);
    let dir = base.join(format!(
        "pannext-f16-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn raw_exchange(endpoint: &str, bytes: &[u8]) -> WireResponse {
    let mut client = ClientOptions::new().open(endpoint).expect("打开测试管道");
    let mut line = bytes.to_vec();
    line.push(b'\n');
    client.write_all(&line).await.unwrap();
    client.flush().await.unwrap();
    let mut out = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), client.read_to_end(&mut out))
        .await
        .expect("等待错误响应超时")
        .unwrap();
    serde_json::from_slice(&out).unwrap_or_else(|e| panic!("响应不是 WireResponse: {e}; {:?}", String::from_utf8_lossy(&out)))
}

async fn raw_send(endpoint: &str, req: Value) -> WireResponse {
    raw_exchange(endpoint, serde_json::to_string(&req).unwrap().as_bytes()).await
}

#[tokio::test]
async fn attached_context_routes_to_pipe_owner_without_creating_local_queue() {
    let dir = temp_dir("attach");
    let owner = AppState::init(dir.clone());
    let server = queue_ipc::start(owner.clone()).expect("GUI 测试所有者应能启动 IPC");
    assert_eq!(server.endpoint(), queue_ipc::pipe_endpoint(&dir));

    let ctx = AiContext::open(Some(dir.clone())).await;
    assert!(ctx.attached, "探测到在线 GUI 后必须附着");
    assert_eq!(ctx.mode(), "attached");
    assert!(ctx.state.queue_store.path().as_os_str().is_empty(), "附着客户端不得打开队列文件");

    // 变更经 IPC 落到 GUI 所有者状态；附着客户端自身的 settings 不变，证明不是本进程执行。
    let owner_before = owner.transfer_settings();
    let client_before = ctx.state.transfer_settings();
    let next_up = if owner_before.upload_concurrency == 3 { 2 } else { 3 };
    let patch = json!({ "uploadConcurrency": next_up });
    let got = ctx
        .dispatch("set_transfer_settings", &json!({"settings": patch}))
        .await
        .expect("经 GUI 修改设置");
    assert_eq!(got["uploadConcurrency"], json!(next_up));
    assert_eq!(owner.transfer_settings().upload_concurrency, next_up);
    assert_eq!(ctx.state.transfer_settings().upload_concurrency, client_before.upload_concurrency);

    let listed = ctx.dispatch("list_transfers", &json!({})).await.expect("经 GUI 查询任务");
    assert!(listed.is_object() || listed.is_array(), "列表结果应为结构化数据：{listed}");
    let downloads = ctx.dispatch("list_downloads", &json!({})).await.expect("经 GUI 查询下载");
    assert!(downloads.is_object() || downloads.is_array());

    // 非队列/凭据能力绝不经 IPC：即使附着也拒绝，不返回本地会话信息。
    let denied = ctx.dispatch("get_status", &json!({})).await.unwrap_err();
    assert_eq!(denied.code, "ERR_IPC_UNSUPPORTED");
    let denied = ctx.dispatch("set_transfer_settings", &json!({"authorization": "Bearer nope"})).await.unwrap_err();
    assert_eq!(denied.code, "ERR_IPC_FORBIDDEN");

    server.shutdown();
    drop(server);
    assert!(!queue_ipc::probe(&dir).await, "shutdown 后探测必须返回离线");
    drop(ctx);
    drop(owner);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn concurrent_requests_are_each_fulfilled_over_independent_connections() {
    let dir = temp_dir("concurrent");
    let owner = AppState::init(dir.clone());
    let server = queue_ipc::start(owner.clone()).expect("启动 IPC");
    let ctx = AiContext::open(Some(dir.clone())).await;
    assert!(ctx.attached);

    let mut tasks = Vec::new();
    let dir_text = dir.to_string_lossy().to_string();
    for i in 0..24 {
        let ctx = ctx.clone();
        let dir_text = dir_text.clone();
        tasks.push(tokio::spawn(async move {
            if i % 2 == 0 {
                let r = ctx.dispatch("get_transfer_settings", &json!({})).await.expect("并发读");
                assert!(r.is_object());
            } else {
                let r = ctx
                    .dispatch("validate_download_dir", &json!({"path": dir_text}))
                    .await
                    .expect("并发校验目录");
                assert!(r.is_object(), "validate_download_dir 返回对象：{r}");
            }
            i
        }));
    }
    let mut finished = Vec::new();
    for t in tasks {
        finished.push(t.await.expect("并发请求任务不得 panic"));
    }
    finished.sort_unstable();
    assert_eq!(finished, (0..24).collect::<Vec<_>>());

    server.shutdown();
    drop(ctx);
    drop(owner);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn offline_launcher_falls_back_to_local_mode() {
    let dir = temp_dir("offline");
    assert!(!queue_ipc::probe(&dir).await);
    let ctx = AiContext::open(Some(dir.clone())).await;
    assert!(!ctx.attached);
    assert_eq!(ctx.mode(), "local");
    let settings = ctx.dispatch("get_transfer_settings", &json!({})).await.expect("本地进程设置读取");
    assert!(settings.is_object());
    ctx.shutdown().await;
    drop(ctx);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn malformed_version_credential_and_unknown_requests_are_rejected() {
    let dir = temp_dir("reject");
    let owner = AppState::init(dir.clone());
    let server = queue_ipc::start(owner.clone()).expect("启动 IPC");
    let ep = queue_ipc::pipe_endpoint(&dir);

    let malformed = raw_exchange(&ep, b"{not json").await;
    assert!(!malformed.ok);
    assert_eq!(malformed.error.unwrap().code, "ERR_IPC_MALFORMED");
    assert_eq!(malformed.request_id, Value::Null);

    let bad_version = raw_send(&ep, json!({"version": 2, "requestId": "r-v", "op": "list_transfers", "args": {}})).await;
    let e = bad_version.error.unwrap();
    assert_eq!(e.code, "ERR_IPC_VERSION");
    assert_eq!(bad_version.request_id, "r-v");

    let unknown = raw_send(&ep, json!({"version": PROTOCOL_VERSION, "requestId": "r-u", "op": "get_status", "args": {}})).await;
    assert_eq!(unknown.error.unwrap().code, "ERR_IPC_UNSUPPORTED");

    let credential = raw_send(&ep, json!({
        "version": PROTOCOL_VERSION, "requestId": "r-c", "op": "list_transfers",
        "args": {"nested": {"mailCookies": "secret"}}
    })).await;
    assert_eq!(credential.error.unwrap().code, "ERR_IPC_FORBIDDEN");

    let bad_id = raw_send(&ep, json!({"version": PROTOCOL_VERSION, "requestId": "has space", "op": "__ping", "args": {}})).await;
    assert_eq!(bad_id.error.unwrap().code, "ERR_IPC_BAD_REQUEST");

    let bad_timeout = raw_send(&ep, json!({
        "version": PROTOCOL_VERSION, "requestId": "r-t", "op": "__ping", "args": {}, "timeoutMs": 1
    })).await;
    assert_eq!(bad_timeout.error.unwrap().code, "ERR_IPC_BAD_REQUEST");

    // 连接被拒绝响应后服务必须仍然健康。
    assert!(queue_ipc::probe(&dir).await);
    let ok = raw_send(&ep, json!({"version": PROTOCOL_VERSION, "requestId": "r-ok", "op": "list_downloads", "args": {}})).await;
    assert!(ok.ok, "{:?}", ok.error);
    assert_eq!(ok.request_id, "r-ok");

    server.shutdown();
    drop(owner);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn second_listener_is_refused_and_shutdown_releases_endpoint() {
    let dir = temp_dir("exclusive");
    let owner = AppState::init(dir.clone());
    let server = queue_ipc::start(owner.clone()).expect("第一个监听者");
    let duplicate_state = AppState::init_client_only(dir.clone());
    assert!(queue_ipc::start(duplicate_state).is_none(), "同目录第二个 GUI 监听者必须创建失败");
    assert!(queue_ipc::probe(&dir).await, "原监听者不受影响");
    server.shutdown();
    drop(server);
    assert!(!queue_ipc::probe(&dir).await);
    let next = queue_ipc::start(owner.clone()).expect("旧监听退出后应可重新监听");
    assert!(queue_ipc::probe(&dir).await);
    next.shutdown();
    drop(owner);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn client_timeout_never_replays_operation_in_local_process() {
    let dir = temp_dir("timeout");
    let endpoint = queue_ipc::pipe_endpoint(&dir);
    // 一个故意不回应的“假 GUI”服务端，模拟 GUI 卡死/处理超时。
    let listener = ServerOptions::new().first_pipe_instance(true).create(&endpoint).expect("创建挂起测试管道");
    let hung = tokio::spawn(async move {
        let mut buf = vec![0u8; 8192];
        if listener.connect().await.is_ok() {
            // 保持连接存活，读完请求后故意不回应，模拟 GUI 卡死或处理超时。
            let mut listener = listener;
            let _ = listener.read(&mut buf).await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });

    let ctx = AiContext {
        state: AppState::init_client_only(dir.clone()),
        attached: true,
    };
    let start = Instant::now();
    let err = ctx.dispatch_with_timeout("list_transfers", &json!({}), 150).await.unwrap_err();
    let elapsed = start.elapsed();
    assert_eq!(err.code, "ERR_IPC_TIMEOUT", "{err:?} after {elapsed:?}");
    assert_eq!(err.exit_code, 12);
    assert!(elapsed >= Duration::from_millis(140), "不应早于预算提前返回：{elapsed:?}");
    assert!(elapsed < Duration::from_secs(4), "必须有界等待：{elapsed:?}");
    assert_eq!(ctx.mode(), "attached", "超时不得静默切换为本地执行");
    assert!(ctx.state.queue_store.path().as_os_str().is_empty());
    hung.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn indeterminate_or_busy_endpoint_never_falls_back_to_a_second_local_queue() {
    let dir = temp_dir("indeterminate");
    let endpoint = queue_ipc::pipe_endpoint(&dir);
    let listener = ServerOptions::new().first_pipe_instance(true).create(&endpoint).expect("创建挂起测试管道");
    let hung = tokio::spawn(async move {
        let mut listener = listener;
        let _ = listener.connect().await;
        // 接受连接但不回复 ping：端点存在而无法确认 GUI 是否持有队列。
        tokio::time::sleep(Duration::from_secs(10)).await;
        let mut buf = [0u8; 256];
        let _ = listener.read(&mut buf).await;
    });
    // 先等假服务端进入 connect，确保探测面对的是“存活但不响应”的端点，而不是尚未就绪的空槽。
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(queue_ipc::probe_state(&dir).await, EndpointState::Indeterminate);
    assert!(!queue_ipc::probe(&dir).await, "探测不得把无法确认的端点报告为在线");

    // 即使在线探测不确定，启动器也必须选择附着所有权；队列存储保持未打开，不能创建本地任务引擎。
    let ctx = AiContext::open(Some(dir.clone())).await;
    assert!(ctx.attached, "端点存在但无 ping 响应时，不得静默退回本进程独立队列");
    assert_eq!(ctx.mode(), "attached");
    assert!(ctx.state.queue_store.path().as_os_str().is_empty(), "不确定态不得打开本地 QueueStore");

    // 真正离线（端点不存在）时才允许本地回退。
    hung.abort();
    let _ = tokio::time::timeout(Duration::from_secs(2), hung).await;
    let deadline = Instant::now() + Duration::from_secs(3);
    while queue_ipc::probe_state(&dir).await != EndpointState::Offline {
        assert!(Instant::now() < deadline, "中止假服务后端点应消失并明确报告 Offline");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let local = AiContext::open(Some(dir.clone())).await;
    assert!(!local.attached, "明确离线时才回到原有本进程模式");
    assert_eq!(local.mode(), "local");
    local.shutdown().await;
    drop(local);
    drop(ctx);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cli_binary_reports_attached_then_local_mode() {
    let dir = temp_dir("cli");
    let owner = AppState::init(dir.clone());
    let server = queue_ipc::start(owner.clone()).expect("启动 IPC");
    let exe = env!("CARGO_BIN_EXE_pannext-cli");
    let args = ["--data-dir", dir.to_str().unwrap(), "get_transfer_settings", "--compact"];

    let out = Command::new(exe).args(args).output().unwrap();
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(v["mode"], "attached", "{v}");

    server.shutdown();
    let out = Command::new(exe).args(args).output().unwrap();
    assert!(out.status.success(), "stderr={}", String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["mode"], "local", "{v}");
    drop(owner);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mcp_binary_reports_attached_mode_in_tool_meta() {
    let dir = temp_dir("mcp");
    let owner = AppState::init(dir.clone());
    let server = queue_ipc::start(owner.clone()).expect("启动 IPC");
    let exe = env!("CARGO_BIN_EXE_pannext-mcp");
    let mut child = tokio::process::Command::new(exe)
        .args(["--data-dir", dir.to_str().unwrap()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut lines = BufReader::new(stdout).lines();
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n").await.unwrap();
    stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"get_transfer_settings\",\"arguments\":{}}}\n").await.unwrap();
    stdin.flush().await.unwrap();
    let init: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    assert!(init["result"]["instructions"].as_str().unwrap().contains("attached"));
    let call: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    assert_eq!(call["result"]["_meta"]["mode"], "attached", "{call}");
    assert_eq!(call["result"]["isError"], false, "{call}");
    drop(stdin);
    let status = tokio::time::timeout(Duration::from_secs(5), child.wait()).await.expect("MCP 应随 stdin 关闭退出").unwrap();
    assert!(status.success(), "MCP status={status}");
    server.shutdown();
    drop(owner);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn catalog_still_has_exactly_49_ai_ops_and_routing_is_transfer_download_only() {
    let names: Vec<&str> = catalog().iter().map(|s| s.name).collect();
    assert_eq!(names.len(), 49, "F16 is transport only; existing AI catalog must stay unchanged");
    for name in &names {
        let spec = catalog().iter().find(|s| s.name == *name).unwrap();
        if pannext_lib::ai::is_queue_ipc_op(name) {
            assert!(matches!(spec.group, "transfer" | "download"), "{name} 分组异常：{}", spec.group);
        }
    }
}
