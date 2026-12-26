//! F16：CLI/MCP 与桌面 GUI 的任务队列同步传输层（仅传输既有 F02/F03/F04 + AI 能力，不新增 AI op）。
//!
//! 安全边界：
//! - Windows named pipe，名称由规范化数据目录哈希得出；服务端每个实例都显式绑定
//!   “仅当前登录用户 SID 可访问”的 DACL，并使用 FIRST_PIPE_INSTANCE 保证 GUI 唯一监听者；
//! - 协议禁止凭据类字段（cookie / authorization / token / password / secret / credential / session），
//!   仅允许 transfer/download 组中已有的队列与设置操作；请求不落日志；
//! - 一连接一请求一响应（换行分隔 JSON），客户端每次新建独立连接以支持并发；
//! - 帧大小、版本、requestId、超时均校验；超时后客户端不会回退本进程执行，避免同一次提交被二次执行。
//!
//! 非 Windows 平台当前不是安全降级：不提供监听、不附着，CLI/MCP 保持本进程独立执行。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::ai::{self, is_queue_ipc_op, AiError};
use crate::features::queue_store::redact_sensitive;
use crate::state::AppState;

pub const PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_TIMEOUT_MS: u64 = 120_000;
pub const MIN_TIMEOUT_MS: u64 = 50;
pub const MAX_TIMEOUT_MS: u64 = 600_000;
/// 单帧（换行分隔的 JSON）上限，防止无界读取。
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_REQUEST_ID_LEN: usize = 128;
const PING_OP: &str = "__ping";
const SERVICE_NAME: &str = "139PanNext";
const PIPE_PREFIX: &str = "139pannext-queue-v1-";

/// 附着探测的三态结果。只有明确“端点不存在”才允许退回本进程任务所有者：
/// 管道存在但繁忙/超时/响应异常时，GUI 可能仍持有任务队列，此时退回本地会制造第二个引擎。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointState {
    Online,
    Offline,
    Indeterminate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WireRequest {
    pub version: u32,
    pub request_id: String,
    pub op: String,
    #[serde(default = "empty_args")]
    pub args: Value,
    pub timeout_ms: Option<u64>,
}

fn empty_args() -> Value {
    json!({})
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireResponse {
    pub version: u32,
    pub request_id: Value,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<WireError>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireError {
    pub code: String,
    pub message: String,
    pub exit_code: i32,
}

/// 客户端错误：直接映射到 CLI 退出码；永远不回退到本进程执行队列操作。
#[derive(Debug, Clone)]
pub struct IpcClientError {
    pub code: String,
    pub message: String,
    pub exit_code: i32,
}

impl IpcClientError {
    fn new(code: &str, message: impl Into<String>, exit_code: i32) -> Self {
        Self { code: code.to_string(), message: message.into(), exit_code }
    }
}

/// 对规范化数据目录派生确定性的本机管道名。大小写/末尾分隔符差异视为同一路径。
pub fn pipe_endpoint(data_dir: &std::path::Path) -> String {
    let raw = data_dir.to_string_lossy();
    let normalized = raw
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase();
    let mut hasher = Sha256::new();
    hasher.update(normalized.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
    format!(r"\\.\pipe\{PIPE_PREFIX}{hex}")
}

fn credential_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase().replace(['_', '-'], "");
    ["cookie", "authorization", "token", "password", "passwd", "secret", "credential", "session"]
        .iter()
        .any(|needle| k.contains(needle))
}

pub(crate) fn contains_credential_fields(v: &Value) -> bool {
    match v {
        Value::Object(map) => map
            .iter()
            .any(|(k, val)| credential_key(k) || contains_credential_fields(val)),
        Value::Array(items) => items.iter().any(contains_credential_fields),
        _ => false,
    }
}

fn redact_value(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(redact_sensitive(s)),
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        Value::Object(map) => Value::Object(
            map.iter().map(|(k, val)| (k.clone(), redact_value(val))).collect(),
        ),
        other => other.clone(),
    }
}

fn valid_request_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_REQUEST_ID_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn client_request_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("cli-{}-{ms}-{seq}", std::process::id())
}

fn error_response(request_id: Value, code: &str, message: impl Into<String>, exit_code: i32) -> WireResponse {
    WireResponse {
        version: PROTOCOL_VERSION,
        request_id,
        ok: false,
        data: None,
        error: Some(WireError { code: code.to_string(), message: message.into(), exit_code }),
    }
}

fn ok_response(request_id: Value, data: Value) -> WireResponse {
    WireResponse {
        version: PROTOCOL_VERSION,
        request_id,
        ok: true,
        data: Some(redact_value(&data)),
        error: None,
    }
}

/// 服务器端单请求处理。`allowed_op` 注入点用于单元测试超时/路由而不启动真实 aria2。
async fn process_request(state: Option<&Arc<AppState>>, raw: &[u8]) -> WireResponse {
    let raw_value: Value = match serde_json::from_slice(raw) {
        Ok(v) => v,
        Err(_) => {
            return error_response(Value::Null, "ERR_IPC_MALFORMED", "请求不是合法 JSON（已隐藏原始内容）", 6)
        }
    };
    let request_id_value = raw_value.get("requestId").cloned().unwrap_or(Value::Null);
    let req: WireRequest = match serde_json::from_value(raw_value) {
        Ok(r) => r,
        Err(e) => {
            return error_response(
                request_id_value,
                "ERR_IPC_BAD_REQUEST",
                format!("请求字段不符合协议（未识别/缺失字段或类型错误）：{e}"),
                6,
            )
        }
    };
    let rid = Value::String(req.request_id.clone());
    if req.version != PROTOCOL_VERSION {
        return error_response(
            rid,
            "ERR_IPC_VERSION",
            format!("协议版本不兼容：期望 {PROTOCOL_VERSION}，收到 {}", req.version),
            6,
        );
    }
    if !valid_request_id(&req.request_id) {
        return error_response(rid, "ERR_IPC_BAD_REQUEST", "requestId 非法（需 1..128 个 ASCII 安全字符）", 6);
    }
    let timeout_ms = req.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
    if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout_ms) {
        return error_response(
            rid,
            "ERR_IPC_BAD_REQUEST",
            format!("timeoutMs 必须在 {MIN_TIMEOUT_MS}..={MAX_TIMEOUT_MS} 之间"),
            6,
        );
    }
    if req.op == PING_OP {
        if !req.args.as_object().is_some_and(|m| m.is_empty()) {
            return error_response(rid, "ERR_IPC_BAD_REQUEST", "__ping 不接受参数", 6);
        }
        return ok_response(rid, json!({
            "service": SERVICE_NAME,
            "mode": "attached",
            "protocolVersion": PROTOCOL_VERSION,
            "appVersion": env!("CARGO_PKG_VERSION"),
        }));
    }
    if !is_queue_ipc_op(&req.op) {
        return error_response(
            rid,
            "ERR_IPC_UNSUPPORTED",
            "该操作不允许经队列 IPC 转发（只允许任务队列/传输设置；会话凭据始终留在本进程）",
            6,
        );
    }
    if !req.args.is_object() {
        return error_response(rid, "ERR_IPC_BAD_REQUEST", "args 必须是 JSON 对象", 6);
    }
    if contains_credential_fields(&req.args) {
        return error_response(
            rid,
            "ERR_IPC_FORBIDDEN",
            "队列 IPC 禁止传输凭据字段（cookie/authorization/token/password/secret/credential/session）",
            6,
        );
    }
    let Some(spec) = ai::catalog().iter().find(|s| s.name == req.op) else {
        return error_response(rid, "ERR_IPC_UNSUPPORTED", "能力不在当前协议版本目录中", 6);
    };
    if let Err(e) = ai::validate_args(spec, &req.args) {
        return error_response(rid, &e.code, e.message, e.exit_code);
    }
    let Some(state) = state else {
        return error_response(rid, "ERR_IPC_UNAVAILABLE", "GUI 任务所有者已退出或正在关闭", 1);
    };
    let st = state.clone();
    let op = req.op.clone();
    let args = req.args.clone();
    match tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        ai::run_local_state(&st, &op, &args),
    )
    .await
    {
        Ok(Ok(data)) => ok_response(rid, data),
        Ok(Err(raw_err)) => {
            let e = AiError::from_ipc(raw_err);
            error_response(rid, &e.code, redact_sensitive(&e.message), e.exit_code)
        }
        Err(_) => error_response(
            rid,
            "ERR_IPC_TIMEOUT",
            format!("GUI 在 {timeout_ms}ms 内未完成 {op}；结果未知，不会在本进程重放"),
            12,
        ),
    }
}

#[cfg(windows)]
mod windows_transport {
    use super::*;
    use std::io;
    use std::ptr;
    use std::sync::{mpsc, Weak};
    use std::thread::JoinHandle;

    use parking_lot::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer, ServerOptions};
    use tokio::sync::oneshot;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, HANDLE};
    use windows_sys::Win32::Security::{
        AddAccessAllowedAceEx, GetLengthSid, GetTokenInformation, InitializeAcl,
        InitializeSecurityDescriptor, SetSecurityDescriptorDacl, TokenUser, ACL, ACL_REVISION,
        PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// 仅当前用户可访问的管道 DACL。所有缓冲保存在堆上，初始化完成后不再移动本体。
    struct UserOnlySecurity {
        sd: SECURITY_DESCRIPTOR,
        acl: [u32; 64],
        // TOKEN_USER 内的 SID 拷贝；保持存活直到命名管道创建完成。
        sid_buf: Vec<u64>,
    }

    impl UserOnlySecurity {
        fn new() -> io::Result<Box<Self>> {
            // SAFETY: 以下 Win32 调用按文档配对；SID/ACL/SD 的所有权与生命周期由本结构维护。
            unsafe {
                let mut token: HANDLE = ptr::null_mut();
                if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut needed = 0u32;
                let _ = GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
                if needed == 0 {
                    CloseHandle(token);
                    return Err(io::Error::last_os_error());
                }
                let mut sid_buf = vec![0u64; (needed as usize + 7) / 8];
                let ok = GetTokenInformation(
                    token,
                    TokenUser,
                    sid_buf.as_mut_ptr() as *mut _,
                    needed,
                    &mut needed,
                );
                CloseHandle(token);
                if ok == 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut sec = Box::new(Self {
                    sd: std::mem::zeroed(),
                    acl: [0u32; 64],
                    sid_buf,
                });
                let user = &*(sec.sid_buf.as_ptr() as *const TOKEN_USER);
                let sid = user.User.Sid;
                if sid.is_null() || GetLengthSid(sid) == 0 {
                    return Err(io::Error::new(io::ErrorKind::Other, "当前进程令牌没有可用用户 SID"));
                }
                let acl_len = std::mem::size_of_val(&sec.acl) as u32;
                let acl_ptr = sec.acl.as_mut_ptr() as *mut ACL;
                if InitializeAcl(acl_ptr, acl_len, ACL_REVISION) == 0 {
                    return Err(io::Error::last_os_error());
                }
                // 只授予当前用户 SID；不包含 Everyone / Authenticated Users / ANONYMOUS。
                if AddAccessAllowedAceEx(acl_ptr, ACL_REVISION, 0, FILE_ALL_ACCESS as u32, sid) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let sd_ptr: PSECURITY_DESCRIPTOR = &mut sec.sd as *mut SECURITY_DESCRIPTOR as _;
                if InitializeSecurityDescriptor(sd_ptr, 1) == 0 {
                    return Err(io::Error::last_os_error());
                }
                if SetSecurityDescriptorDacl(sd_ptr, 1, acl_ptr, 0) == 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(sec)
            }
        }

        fn attributes(&mut self) -> SECURITY_ATTRIBUTES {
            SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: &mut self.sd as *mut SECURITY_DESCRIPTOR as *mut _,
                bInheritHandle: 0,
            }
        }
    }

    fn create_server(endpoint: &str, first: bool) -> io::Result<NamedPipeServer> {
        let mut sec = UserOnlySecurity::new()?;
        let mut attrs = sec.attributes();
        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(first).reject_remote_clients(true);
        // SAFETY: attrs 指向在本次调用期间存活的合法 SECURITY_ATTRIBUTES，DACL/ACL/SD 同样存活。
        unsafe {
            opts.create_with_security_attributes_raw(endpoint, &mut attrs as *mut SECURITY_ATTRIBUTES as *mut _)
        }
    }

    async fn read_frame<R: tokio::io::AsyncRead + Unpin>(r: &mut R) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = r.read(&mut buf).await?;
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "连接在完整请求帧之前关闭"));
            }
            if let Some(pos) = buf[..n].iter().position(|b| *b == b'\n') {
                out.extend_from_slice(&buf[..pos]);
                if out.len() > MAX_FRAME_BYTES {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
                }
                return Ok(out);
            }
            out.extend_from_slice(&buf[..n]);
            if out.len() > MAX_FRAME_BYTES {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too large"));
            }
        }
    }

    async fn write_response(pipe: &mut NamedPipeServer, resp: &WireResponse) -> io::Result<()> {
        let mut bytes = serde_json::to_vec(resp).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if bytes.len() > MAX_FRAME_BYTES {
            bytes = serde_json::to_vec(&error_response(
                resp.request_id.clone(),
                "ERR_IPC_RESPONSE_TOO_LARGE",
                "响应超过单帧上限；请缩小查询范围或改用本地/其他接口",
                1,
            ))
            .unwrap_or_default();
        }
        bytes.push(b'\n');
        pipe.write_all(&bytes).await?;
        pipe.flush().await
    }

    async fn handle_connection(mut pipe: NamedPipeServer, state: Weak<AppState>) {
        let resp = match tokio::time::timeout(Duration::from_secs(5), read_frame(&mut pipe)).await {
            Ok(Ok(frame)) => process_request(state.upgrade().as_ref(), &frame).await,
            Ok(Err(e)) if e.kind() == io::ErrorKind::InvalidData => {
                error_response(Value::Null, "ERR_IPC_MALFORMED", "请求帧超长或格式非法", 6)
            }
            _ => return,
        };
        let _ = write_response(&mut pipe, &resp).await;
    }

    pub struct QueueIpcServer {
        endpoint: String,
        stop: Mutex<Option<oneshot::Sender<()>>>,
        join: Mutex<Option<JoinHandle<()>>>,
    }

    impl QueueIpcServer {
        pub fn endpoint(&self) -> &str {
            &self.endpoint
        }

        /// 通知监听线程退出并等待其结束。幂等；正在处理的请求由该线程的运行时在退出时取消。
        pub fn shutdown(&self) {
            if let Some(tx) = self.stop.lock().take() {
                let _ = tx.send(());
            }
            if let Some(handle) = self.join.lock().take() {
                let _ = handle.join();
            }
        }
    }

    /// 在独立线程启动 GUI 队列 IPC 服务，等待首个监听实例创建完成后返回。
    /// 同一数据目录已有监听者、ACL 创建失败或平台不支持时返回 None，GUI 正常启动不受影响。
    pub fn start(state: Arc<AppState>) -> Option<Arc<QueueIpcServer>> {
        let endpoint = pipe_endpoint(&state.app_data_dir);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let (stop_tx, mut stop_rx) = oneshot::channel::<()>();
        let endpoint_for_thread = endpoint.clone();
        let weak = Arc::downgrade(&state);
        let join = std::thread::Builder::new()
            .name("queue-ipc".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(rt) => rt,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("创建 IPC 运行时失败：{e}")));
                        return;
                    }
                };
                rt.block_on(async move {
                    let mut first = true;
                    loop {
                        let listener = match create_server(&endpoint_for_thread, first) {
                            Ok(l) => l,
                            Err(e) => {
                                if first {
                                    let _ = ready_tx.send(Err(format!("创建队列 IPC 管道失败：{e}")));
                                } else {
                                    eprintln!("[queue-ipc] 重新创建监听实例失败：{e}");
                                }
                                return;
                            }
                        };
                        if first {
                            let _ = ready_tx.send(Ok(()));
                            first = false;
                        }
                        tokio::select! {
                            _ = &mut stop_rx => return,
                            connected = listener.connect() => {
                                if connected.is_ok() {
                                    let weak = weak.clone();
                                    tokio::spawn(async move { handle_connection(listener, weak).await; });
                                }
                            }
                        }
                    }
                });
            })
            .ok()?;
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Some(Arc::new(QueueIpcServer {
                endpoint,
                stop: Mutex::new(Some(stop_tx)),
                join: Mutex::new(Some(join)),
            })),
            Ok(Err(e)) => {
                eprintln!("[queue-ipc] {e}；继续以无 IPC 模式运行");
                let _ = join.join();
                None
            }
            Err(_) => {
                let _ = stop_tx.send(());
                let _ = join.join();
                None
            }
        }
    }

    fn open_client(endpoint: &str) -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
        ClientOptions::new().open(endpoint)
    }

    async fn exchange(endpoint: &str, line: &[u8], budget: Duration) -> Result<WireResponse, IpcClientError> {
        let work = async {
            let deadline = tokio::time::Instant::now() + budget;
            let mut client = loop {
                match open_client(endpoint) {
                    Ok(c) => break c,
                    Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) || e.kind() == io::ErrorKind::NotConnected => {
                        if tokio::time::Instant::now() >= deadline {
                            return Err(IpcClientError::new("ERR_IPC_TIMEOUT", "GUI 队列 IPC 繁忙，等待连接超时", 12));
                        }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        return Err(IpcClientError::new("ERR_IPC_UNAVAILABLE", "GUI 队列服务不在线", 1));
                    }
                    Err(e) => {
                        return Err(IpcClientError::new(
                            "ERR_IPC_UNAVAILABLE",
                            format!("无法连接到 GUI 队列 IPC（权限或端点错误）：{e}"),
                            1,
                        ));
                    }
                }
            };
            client.write_all(line).await.map_err(|e| IpcClientError::new("ERR_IPC_IO", format!("发送请求失败：{e}"), 1))?;
            client.flush().await.map_err(|e| IpcClientError::new("ERR_IPC_IO", format!("刷新请求失败：{e}"), 1))?;
            let frame = read_frame(&mut client)
                .await
                .map_err(|e| IpcClientError::new("ERR_IPC_IO", format!("读取 GUI 响应失败：{e}"), 1))?;
            serde_json::from_slice::<WireResponse>(&frame)
                .map_err(|_| IpcClientError::new("ERR_IPC_MALFORMED", "GUI 返回了不合法的响应帧", 1))
        };
        tokio::time::timeout(budget, work)
            .await
            .map_err(|_| IpcClientError::new("ERR_IPC_TIMEOUT", "等待 GUI 队列 IPC 响应超时", 12))?
    }

    pub async fn probe_state(data_dir: &std::path::Path) -> EndpointState {
        let endpoint = pipe_endpoint(data_dir);
        let req = WireRequest {
            version: PROTOCOL_VERSION,
            request_id: client_request_id(),
            op: PING_OP.to_string(),
            args: json!({}),
            timeout_ms: Some(1_000),
        };
        let Ok(mut line) = serde_json::to_vec(&req) else { return EndpointState::Indeterminate };
        line.push(b'\n');
        let work = async {
            let mut client = match open_client(&endpoint) {
                Ok(client) => client,
                // 只有端点明确不存在才是离线。忙、权限拒绝、其他系统错误都不能证明没有 GUI 所有者。
                Err(e) if e.kind() == io::ErrorKind::NotFound => return EndpointState::Offline,
                Err(_) => return EndpointState::Indeterminate,
            };
            if client.write_all(&line).await.is_err() || client.flush().await.is_err() {
                return EndpointState::Indeterminate;
            }
            let Ok(frame) = read_frame(&mut client).await else { return EndpointState::Indeterminate };
            let Ok(resp) = serde_json::from_slice::<WireResponse>(&frame) else { return EndpointState::Indeterminate };
            let valid_ping = resp.version == PROTOCOL_VERSION
                && resp.ok
                && resp.request_id == Value::String(req.request_id)
                && resp.data.as_ref().and_then(|d| d.get("mode")).and_then(Value::as_str) == Some("attached");
            if valid_ping { EndpointState::Online } else { EndpointState::Indeterminate }
        };
        tokio::time::timeout(Duration::from_millis(1_500), work)
            .await
            .unwrap_or(EndpointState::Indeterminate)
    }

    pub async fn probe(data_dir: &std::path::Path) -> bool {
        probe_state(data_dir).await == EndpointState::Online
    }

    pub async fn request(
        data_dir: &std::path::Path,
        op: &str,
        args: Value,
        timeout_ms: u64,
    ) -> Result<Value, IpcClientError> {
        if !is_queue_ipc_op(op) {
            return Err(IpcClientError::new("ERR_IPC_UNSUPPORTED", "该操作不允许经队列 IPC 转发", 6));
        }
        if !args.is_object() {
            return Err(IpcClientError::new("ERR_IPC_BAD_REQUEST", "args 必须是 JSON 对象", 6));
        }
        if contains_credential_fields(&args) {
            return Err(IpcClientError::new("ERR_IPC_FORBIDDEN", "队列 IPC 禁止传输凭据字段", 6));
        }
        if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&timeout_ms) {
            return Err(IpcClientError::new(
                "ERR_IPC_BAD_REQUEST",
                format!("timeoutMs 必须在 {MIN_TIMEOUT_MS}..={MAX_TIMEOUT_MS} 之间"),
                6,
            ));
        }
        let req = WireRequest {
            version: PROTOCOL_VERSION,
            request_id: client_request_id(),
            op: op.to_string(),
            args,
            timeout_ms: Some(timeout_ms),
        };
        let mut line = serde_json::to_vec(&req)
            .map_err(|e| IpcClientError::new("ERR_IPC_BAD_REQUEST", format!("请求序列化失败：{e}"), 6))?;
        if line.len() > MAX_FRAME_BYTES {
            return Err(IpcClientError::new("ERR_IPC_BAD_REQUEST", "请求超过单帧上限，请拆分后再提交", 6));
        }
        line.push(b'\n');
        let endpoint = pipe_endpoint(data_dir);
        // 服务端在 timeout_ms 处先返回 ERR_IPC_TIMEOUT；客户端额外等一小段时间接收该响应。
        let budget = Duration::from_millis(timeout_ms.saturating_add(2_500));
        let resp = exchange(&endpoint, &line, budget).await?;
        if resp.version != PROTOCOL_VERSION {
            return Err(IpcClientError::new("ERR_IPC_VERSION", "GUI 响应协议版本不兼容", 6));
        }
        if resp.request_id != Value::String(req.request_id) {
            return Err(IpcClientError::new("ERR_IPC_MALFORMED", "GUI 响应的 requestId 不匹配", 1));
        }
        if resp.ok {
            Ok(resp.data.unwrap_or(Value::Null))
        } else {
            let e = resp.error.unwrap_or(WireError {
                code: "ERR_IPC_IO".into(),
                message: "GUI 返回失败但未携带错误信息".into(),
                exit_code: 1,
            });
            Err(IpcClientError::new(&e.code, redact_sensitive(&e.message), e.exit_code))
        }
    }
}

#[cfg(windows)]
pub use windows_transport::{probe, probe_state, request, start, QueueIpcServer};

#[cfg(not(windows))]
pub struct QueueIpcServer;

#[cfg(not(windows))]
impl QueueIpcServer {
    pub fn endpoint(&self) -> &str {
        ""
    }
    pub fn shutdown(&self) {}
}

#[cfg(not(windows))]
pub fn start(_state: Arc<AppState>) -> Option<Arc<QueueIpcServer>> {
    None
}

#[cfg(not(windows))]
pub async fn probe(_data_dir: &std::path::Path) -> bool {
    false
}

#[cfg(not(windows))]
pub async fn probe_state(_data_dir: &std::path::Path) -> EndpointState {
    EndpointState::Offline
}

#[cfg(not(windows))]
pub async fn request(
    _data_dir: &std::path::Path,
    _op: &str,
    _args: Value,
    _timeout_ms: u64,
) -> Result<Value, IpcClientError> {
    Err(IpcClientError::new(
        "ERR_IPC_UNAVAILABLE",
        "当前平台未实现队列 IPC，CLI/MCP 仅支持本进程独立执行",
        1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_is_stable_and_path_scoped() {
        let a = pipe_endpoint(std::path::Path::new(r"C:\Users\One\AppData\Roaming\139PanNext"));
        let b = pipe_endpoint(std::path::Path::new(r"c:/users/one/appdata/roaming/139pannext/"));
        let c = pipe_endpoint(std::path::Path::new(r"C:\Users\Two\AppData\Roaming\139PanNext"));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with(r"\\.\pipe\139pannext-queue-v1-"));
        assert!(!a.contains("Users"));
    }

    #[test]
    fn credential_fields_are_detected_recursively() {
        assert!(contains_credential_fields(&json!({"items":[{"access_token":"x"}]})));
        assert!(contains_credential_fields(&json!({"mail-cookies":"x"})));
        assert!(contains_credential_fields(&json!({"settings":{"authorization":"x"}})));
        assert!(!contains_credential_fields(&json!({"gid":"g1","dir":"C:\\tmp"})));
        // 业务字段名里带 token 的 URL 文本不在键名检查范围；实际凭据型键被拒。
    }

    #[test]
    fn redaction_covers_urls_and_secret_values() {
        let red = redact_value(&json!({"error":"open https://x.test/a?sign=abc failed; token=xyz"}));
        let s = red.to_string();
        assert!(!s.contains("x.test"));
        assert!(!s.contains("xyz"));
    }

    #[tokio::test]
    async fn invalid_version_is_rejected_without_state() {
        let resp = process_request(None, br#"{"version":2,"requestId":"r1","op":"list_downloads","args":{}}"#).await;
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, "ERR_IPC_VERSION");
    }

    #[tokio::test]
    async fn credential_or_non_queue_operation_is_rejected() {
        let raw = br#"{"version":1,"requestId":"r1","op":"get_status","args":{}}"#;
        let resp = process_request(None, raw).await;
        assert_eq!(resp.error.unwrap().code, "ERR_IPC_UNSUPPORTED");
        let raw = br#"{"version":1,"requestId":"r1","op":"list_transfers","args":{"authorization":"Bearer x"}}"#;
        let resp = process_request(None, raw).await;
        assert_eq!(resp.error.unwrap().code, "ERR_IPC_FORBIDDEN");
    }

    #[tokio::test]
    async fn malformed_and_oversized_inputs_are_rejected() {
        let resp = process_request(None, b"not-json").await;
        assert_eq!(resp.error.unwrap().code, "ERR_IPC_MALFORMED");
        let huge = vec![b' '; MAX_FRAME_BYTES + 10];
        let resp = process_request(None, &huge).await;
        assert_eq!(resp.error.unwrap().code, "ERR_IPC_MALFORMED");
    }

    #[tokio::test]
    async fn ping_works_without_state_and_only_routed_ops_are_allowed() {
        let resp = process_request(None, br#"{"version":1,"requestId":"p1","op":"__ping","args":{}}"#).await;
        assert!(resp.ok);
        assert_eq!(resp.data.unwrap()["mode"], "attached");
        let names: Vec<&str> = ai::catalog().iter().map(|s| s.name).collect();
        assert_eq!(names.len(), 49, "F16 is transport only; existing AI catalog must stay unchanged");
        for name in &names {
            let expected = ai::catalog().iter().find(|s| s.name == *name).is_some_and(|s| {
                is_queue_ipc_op(name)
            });
            if is_queue_ipc_op(name) {
                assert!(matches!(ai::catalog().iter().find(|s| s.name == *name).map(|s| s.group), Some("transfer" | "download")));
            }
            let _ = expected;
        }
    }
}
