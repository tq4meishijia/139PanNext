//! 无头能力层：CLI 与 MCP Server 共用同一套能力目录和调度入口。
//! 直接复用 `AppState` / `CmccClient` / `Aria2Manager` / `UploadManager`，不改动任何 Tauri 命令实现。

pub mod cli;
pub mod mcp;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};

use crate::commands::download::{add_cloud_items, path_err_for_validation};
use crate::credential::{
    legacy_config_path, read_legacy_config_at, save_credential_to, StoredCredential,
};
use crate::path_utils::validate_dir_common;
use crate::protocol::client::SessionData;
use crate::protocol::sign::{auth_account, strip_basic};
use crate::protocol::to_ipc_err;
use crate::state::AppState;
use crate::types::{
    AddDownloadsResult, BatchOpResult, DownloadEngineState, DownloadStatus, DownloadTask, FileItem,
    ListDirResult, TaskFailure, TransferSettings, TransferStatus,
};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

#[derive(Debug, Clone, Copy)]
pub struct ParamSpec {
    pub name: &'static str,
    pub kind: &'static str, // string | boolean | integer | string_array | array | object
    pub required: bool,
    pub description: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct OpSpec {
    pub name: &'static str,
    pub group: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    pub params: &'static [ParamSpec],
}

macro_rules! p {
    ($name:expr, $kind:expr, $req:expr, $desc:expr) => {
        ParamSpec { name: $name, kind: $kind, required: $req, description: $desc }
    };
}

const OPS: &[OpSpec] = &[
    // ── 会话与诊断 ─────────────────────────────────────────────────────────
    OpSpec { name: "get_status", group: "session", description: "获取当前登录状态、账号、存储域与授权过期时间（共享桌面 App 的 DPAPI 凭据）", read_only: true, params: &[] },
    OpSpec { name: "get_quota", group: "session", description: "查询云盘总容量、已用与剩余空间", read_only: true, params: &[] },
    OpSpec { name: "refresh_session", group: "session", description: "刷新登录会话，若授权轮换则同步写回 DPAPI", read_only: false, params: &[] },
    OpSpec { name: "login_with_authorization", group: "session", description: "用 Authorization 凭据登录并校验路由；仅将密文存入 DPAPI", read_only: false, params: &[
        p!("authorization", "string", true, "Authorization 值（可接受 Basic 前缀）"),
    ] },
    OpSpec { name: "import_legacy_config", group: "session", description: "只读导入旧版 ~/.cmcc139.json 的登录态，绝不修改原文件", read_only: false, params: &[] },
    OpSpec { name: "logout", group: "session", description: "清除当前会话与 DPAPI 凭据", read_only: false, params: &[] },
    OpSpec { name: "app_version", group: "diagnostics", description: "返回应用版本号", read_only: true, params: &[] },
    OpSpec { name: "get_app_paths", group: "diagnostics", description: "返回数据目录、凭据路径、设置路径与 aria2 程序路径", read_only: true, params: &[] },
    OpSpec { name: "get_security_info", group: "diagnostics", description: "返回凭据存储模式与旧版明文配置是否存在", read_only: true, params: &[] },

    // ── 文件与分享 ─────────────────────────────────────────────────────────
    OpSpec { name: "list_dir", group: "files", description: "列出目录内容；可按路径或 folderId 查询，支持切换 personal_new/personal/family/group/share 域", read_only: true, params: &[
        p!("path", "string", false, "云盘目录路径，默认 /"),
        p!("folderId", "string", false, "目录 ID，提供时优先于 path"),
        p!("domain", "string", false, "存储域：personal_new/personal/family/group/share"),
        p!("cloudId", "string", false, "家庭/群组云 ID"),
        p!("linkId", "string", false, "分享链接 ID"),
    ] },
    OpSpec { name: "create_folder", group: "files", description: "在指定父目录下新建文件夹", read_only: false, params: &[
        p!("parentPath", "string", true, "父目录路径"),
        p!("name", "string", true, "新文件夹名称"),
    ] },
    OpSpec { name: "rename_item", group: "files", description: "重命名云端文件或文件夹", read_only: false, params: &[
        p!("path", "string", true, "原路径"),
        p!("newName", "string", true, "新名称"),
    ] },
    OpSpec { name: "move_items", group: "files", description: "批量移动或复制云端条目", read_only: false, params: &[
        p!("srcPaths", "string_array", true, "源路径列表"),
        p!("dstDir", "string", true, "目标目录路径"),
        p!("copy", "boolean", true, "true=复制，false=移动"),
    ] },
    OpSpec { name: "remove_items", group: "files", description: "批量移入回收站（需 personal_new 域）；单次调用逐个返回结果", read_only: false, params: &[
        p!("paths", "string_array", true, "待删除路径列表"),
    ] },
    OpSpec { name: "get_download_url", group: "files", description: "获取云端文件的临时直链下载地址", read_only: true, params: &[
        p!("remotePath", "string", false, "云端文件路径，与 item 二选一"),
        p!("item", "object", false, "FileItem 对象，与 remotePath 二选一"),
        p!("domain", "string", false, "存储域"),
    ] },
    OpSpec { name: "get_preview", group: "files", description: "获取文件的应用内预览信息（不修改云端文件）：图片/音频/视频/PDF 返回临时预览直链，文本/代码由后端抓取最多 512KB 只读文本（超限截断，UTF-8 lossy 解码并拒绝二进制内容），Office/WPS 与未知类型返回不支持原因", read_only: true, params: &[
        p!("remotePath", "string", false, "云端文件路径，与 item 二选一"),
        p!("item", "object", false, "FileItem 对象，与 remotePath 二选一"),
        p!("domain", "string", false, "存储域"),
    ] },
    OpSpec { name: "share_list", group: "files", description: "列出分享链接内的文件", read_only: true, params: &[
        p!("linkId", "string", true, "分享链接 ID"),
        p!("password", "string", false, "提取码"),
        p!("nodeId", "string", false, "分享目录节点 ID，默认 root"),
    ] },
    OpSpec { name: "share_download_url", group: "files", description: "获取分享文件的临时直链", read_only: true, params: &[
        p!("linkId", "string", true, "分享链接 ID"),
        p!("password", "string", false, "提取码"),
        p!("coId", "string", true, "分享文件 coId"),
    ] },
    OpSpec { name: "search_files", group: "files", description: "全盘关键词搜索（跨目录，不限当前目录）；返回关键词命中页、total/count、hasMore 与条目的 namePath/idPath/parentFileId/type；type 筛选只在客户端对当前页生效（服务端为全类型计数），不支持时间/大小筛选", read_only: true, params: &[
        p!("keyword", "string", true, "关键词（去首尾空白，1..=100 字符，中文/特殊字符原样发送）"),
        p!("type", "string", false, "客户端当前页筛选：all（默认）/folder/file"),
        p!("page", "integer", false, "页码，从 1 开始（默认 1）"),
        p!("pageSize", "integer", false, "每页数量 1..=100（默认 50）"),
    ] },
    OpSpec { name: "create_share", group: "share_manage", description: "创建我的分享（仅 personal_new 域，1..=50 项）；成功后返回分享链接与提取码，请仅在用户需要时展示或复制", read_only: false, params: &[
        p!("itemIds", "string_array", true, "要分享的文件或文件夹 contentID 列表（1..=50）"),
        p!("expires", "string", true, "有效期：permanent（永久）/7d（7 天）/1d（1 天）"),
        p!("password", "string", true, "提取码：auto（需要提取码，由服务端生成）/none（无需提取码）"),
        p!("name", "string", false, "分享名称，缺省为“分享文件”"),
    ] },
    OpSpec { name: "list_shares", group: "share_manage", description: "列出我的分享：qryType=1 我发出的、2 我收到的；支持分页与加载更多", read_only: true, params: &[
        p!("qryType", "integer", false, "1=我发出的（默认），2=我收到的"),
        p!("page", "integer", false, "页码，从 1 开始，默认 1"),
        p!("pageSize", "integer", false, "每页条数 1..=100，默认 100"),
    ] },
    OpSpec { name: "revoke_shares", group: "share_manage", description: "取消我的分享：逐个调用 delOutLink（1..=50 条），返回逐项成败，部分失败如实列出", read_only: false, params: &[
        p!("linkIds", "string_array", true, "要取消的分享 linkID 列表（1..=50）"),
    ] },

    // ── 上传与传输设置 ─────────────────────────────────────────────────────
    OpSpec { name: "enqueue_upload", group: "transfer", description: "将本地文件加入上传队列；wait=true 可同步等待上传完成（适合非交互式编排）", read_only: false, params: &[
        p!("localPaths", "string_array", true, "本地文件绝对路径列表"),
        p!("remoteDir", "string", true, "云端目标目录路径"),
        p!("wait", "boolean", false, "是否等待任务结束，默认 false"),
        p!("timeoutMs", "integer", false, "wait=true 时的等待上限（毫秒），默认 60000"),
    ] },
    OpSpec { name: "list_transfers", group: "transfer", description: "列出上传任务及进度", read_only: true, params: &[] },
    OpSpec { name: "pause_transfer", group: "transfer", description: "暂停指定上传任务", read_only: false, params: &[
        p!("taskId", "string", true, "上传任务 ID"),
    ] },
    OpSpec { name: "resume_transfer", group: "transfer", description: "恢复指定上传任务", read_only: false, params: &[
        p!("taskId", "string", true, "上传任务 ID"),
    ] },
    OpSpec { name: "cancel_transfer", group: "transfer", description: "取消指定上传任务", read_only: false, params: &[
        p!("taskId", "string", true, "上传任务 ID"),
    ] },
    OpSpec { name: "retry_transfer", group: "transfer", description: "重试失败的上传任务", read_only: false, params: &[
        p!("taskId", "string", true, "上传任务 ID"),
    ] },
    OpSpec { name: "clear_completed_transfers", group: "transfer", description: "清除已完成/失败/取消的上传任务记录", read_only: false, params: &[] },
    OpSpec { name: "get_transfer_settings", group: "transfer", description: "读取上传/下载并发、限速与默认下载目录", read_only: true, params: &[] },
    OpSpec { name: "set_transfer_settings", group: "transfer", description: "更新传输设置并立即持久化生效", read_only: false, params: &[
        p!("settings", "object", true, "TransferSettings 对象（downloadConcurrency/uploadConcurrency/defaultDownloadDir/maxUploadBps/maxDownloadBps）"),
    ] },

    // ── 下载（aria2） ──────────────────────────────────────────────────────
    OpSpec { name: "add_cloud_downloads", group: "download", description: "把云端文件加入 aria2 下载队列；引擎未启动时自动拉起；wait=true 可同步等待下载完成", read_only: false, params: &[
        p!("remotePaths", "string_array", false, "云端文件路径列表"),
        p!("items", "array", false, "FileItem 对象数组"),
        p!("dir", "string", false, "本地保存目录，默认使用已配置的下载目录"),
        p!("wait", "boolean", false, "是否等待任务结束，默认 false（CLI 一次性进程默认 true）"),
        p!("timeoutMs", "integer", false, "wait=true 时的等待上限（毫秒），默认 60000"),
    ] },
    OpSpec { name: "add_url_downloads", group: "download", description: "把 HTTP/HTTPS 直链加入 aria2 下载队列；引擎未启动时自动拉起；wait=true 可同步等待下载完成", read_only: false, params: &[
        p!("urls", "string_array", true, "HTTP/HTTPS 直链列表（支持换行分隔）"),
        p!("dir", "string", false, "本地保存目录"),
        p!("wait", "boolean", false, "是否等待任务结束，默认 false（CLI 一次性进程默认 true）"),
        p!("timeoutMs", "integer", false, "wait=true 时的等待上限（毫秒），默认 60000"),
    ] },
    OpSpec { name: "list_downloads", group: "download", description: "列出全部下载任务（gid/状态/进度/速度/错误）", read_only: true, params: &[] },
    OpSpec { name: "pause_download", group: "download", description: "暂停指定下载任务", read_only: false, params: &[
        p!("gid", "string", true, "aria2 下载 gid"),
    ] },
    OpSpec { name: "resume_download", group: "download", description: "恢复指定下载任务", read_only: false, params: &[
        p!("gid", "string", true, "aria2 下载 gid"),
    ] },
    OpSpec { name: "remove_download", group: "download", description: "移除下载任务（契约硬约束：永不删除本地文件）", read_only: false, params: &[
        p!("gid", "string", true, "aria2 下载 gid"),
    ] },
    OpSpec { name: "retry_download", group: "download", description: "重新换取直链并重试下载任务，返回新 gid", read_only: false, params: &[
        p!("gid", "string", true, "aria2 下载 gid"),
    ] },
    OpSpec { name: "pause_all_downloads", group: "download", description: "暂停全部下载任务", read_only: false, params: &[] },
    OpSpec { name: "resume_all_downloads", group: "download", description: "恢复全部下载任务", read_only: false, params: &[] },
    OpSpec { name: "restart_aria2_engine", group: "download", description: "重启 aria2 下载引擎", read_only: false, params: &[] },
    OpSpec { name: "get_download_engine_status", group: "download", description: "查询 aria2 引擎运行状态", read_only: true, params: &[] },
    OpSpec { name: "get_download_dir", group: "download", description: "读取默认下载目录", read_only: true, params: &[] },
    OpSpec { name: "validate_download_dir", group: "download", description: "校验本地目录是否存在、可写及可用空间", read_only: true, params: &[
        p!("path", "string", true, "待校验的本地目录路径"),
    ] },
    OpSpec { name: "set_download_dir", group: "download", description: "校验并设置默认下载目录，立即生效并持久化", read_only: false, params: &[
        p!("path", "string", true, "新的本地下载目录路径"),
    ] },
    // ── F01 回收站（personal_new）──────────────────────────────────────────
    OpSpec { name: "recycle_list", group: "recycle", description: "列出回收站项目（个人云新版；分页，返回 items 与 nextCursor；其它存储域返回 ERR_UNSUPPORTED）", read_only: true, params: &[
        p!("cursor", "string", false, "上一页返回的 nextCursor；缺省为首页"),
        p!("pageSize", "integer", false, "每页条数，默认 100（上限 100）"),
    ] },
    OpSpec { name: "recycle_restore", group: "recycle", description: "从回收站还原指定项目并等待服务端异步任务完成（个人云新版）；任务失败/超时返回错误，批内部分失败在 failures 中如实返回", read_only: false, params: &[
        p!("fileIds", "string_array", true, "回收站列表返回的 fileId 列表（去重后提交）"),
    ] },
    OpSpec { name: "recycle_delete_forever", group: "recycle", description: "永久删除回收站指定项目（不可恢复，个人云新版）并等待异步任务；精确业务字段尚待真机复核，服务端报错会如实返回", read_only: false, params: &[
        p!("fileIds", "string_array", true, "回收站列表返回的 fileId 列表（去重后提交）"),
    ] },
    OpSpec { name: "recycle_clear", group: "recycle", description: "清空回收站（不可恢复，个人云新版）并等待异步任务；请求字段尚待真机复核，服务端报错会如实返回", read_only: false, params: &[] },
];

impl OpSpec {
    pub fn input_schema(&self) -> Value {
        let mut props = serde_json::Map::new();
        let mut required = Vec::new();
        for p in self.params {
            let (ty, items) = match p.kind {
                "boolean" => ("boolean", None),
                "integer" => ("integer", None),
                "string_array" => ("array", Some(json!({ "type": "string" }))),
                "array" => ("array", None),
                "object" => ("object", None),
                _ => ("string", None),
            };
            let mut obj = json!({ "type": ty, "description": p.description });
            if let Some(it) = items {
                obj["items"] = it;
            }
            props.insert(p.name.into(), obj);
            if p.required {
                required.push(json!(p.name));
            }
        }
        json!({
            "type": "object",
            "properties": Value::Object(props),
            "required": required,
            "additionalProperties": false
        })
    }

    pub fn mcp_description(&self) -> String {
        let mut out = format!("[{}|{}] {}", self.group, if self.read_only { "只读" } else { "写操作" }, self.description);
        if !self.params.is_empty() {
            out.push_str("\n参数：");
            let list: Vec<String> = self.params.iter().map(|p| {
                format!("{}{} ({}) — {}", p.name, if p.required { "*" } else { "" }, p.kind, p.description)
            }).collect();
            out.push_str(&list.join("；"));
        }
        out
    }
}

pub fn catalog() -> &'static [OpSpec] {
    OPS
}

#[derive(Debug, Clone)]
pub struct AiError {
    pub code: String,
    pub message: String,
    pub exit_code: i32,
}

impl AiError {
    pub fn new(code: impl Into<String>, message: impl Into<String>, exit_code: i32) -> Self {
        Self { code: code.into(), message: message.into(), exit_code }
    }

    pub fn from_ipc(raw: String) -> Self {
        let (code, message) = match raw.split_once(':') {
            Some((c, m)) if c.starts_with("ERR_") || c.starts_with("SMS_REQUIRED") => {
                (c.to_string(), m.to_string())
            }
            _ => ("ERR_API".to_string(), raw),
        };
        let exit_code = exit_code_for(&code);
        Self { code, message, exit_code }
    }

    pub fn to_json(&self) -> Value {
        json!({ "code": self.code, "message": self.message, "exit_code": self.exit_code })
    }
}

/// 统一退出码表；与 docs/AI_NATIVE.md 保持一致。
pub fn exit_code_for(code: &str) -> i32 {
    match code {
        "ERR_USAGE" => 2,
        "ERR_UNKNOWN_OP" => 3,
        "ERR_AUTH" | "ERR_AUTH_EXPIRED" | "ERR_AUTH_COOKIE" | "ERR_SMS_SEND" | "SMS_REQUIRED" => 4,
        "ERR_NOT_FOUND" => 5,
        "ERR_PARAM" | "ERR_SETTINGS_INVALID" | "ERR_PATH_INVALID" | "ERR_PATH_NOT_WRITABLE" | "ERR_NOT_DIR" => 6,
        "ERR_NETWORK" => 7,
        "ERR_ARIA2_CONNECT" | "ERR_ARIA2" | "ERR_TASK_STATE" => 10,
        "ERR_TASK_START_FAILED" => 11,
        "ERR_TIMEOUT" => 12,
        _ => 1,
    }
}

pub fn default_data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("PANNEXT_DATA_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(d);
    }
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("139PanNext"))
        .unwrap_or_else(|| PathBuf::from("139PanNext-data"))
}

pub struct AiContext {
    pub state: Arc<AppState>,
    /// F16：true 表示本进程附着到正在运行的桌面 GUI，仅借用其任务引擎；本进程没有队列写者/aria2。
    pub attached: bool,
}

impl AiContext {
    pub fn new(data_dir: Option<PathBuf>) -> Arc<Self> {
        let state = AppState::init(data_dir.unwrap_or_else(default_data_dir));
        state.aria2.set_cloud_client(state.client());
        state.uploads.spawn_scheduler();
        Arc::new(Self { state, attached: false })
    }

    /// F16：CLI/MCP 进程入口。先探测同一数据目录对应的本机 GUI 命名管道：
    /// 在线则附着（不恢复队列、不启动上传调度、不创建 aria2）；离线则保持原有独立进程执行。
    pub async fn open(data_dir: Option<PathBuf>) -> Arc<Self> {
        let dir = data_dir.unwrap_or_else(default_data_dir);
        #[cfg(windows)]
        {
            // 仅端点明确不存在才退回本进程。端点存在但忙/超时/响应异常时仍进入附着模式；
            // 随后的队列调用会明确失败，绝不在可能已有 GUI 队列时悄悄启动第二个任务引擎。
            if crate::queue_ipc::probe_state(&dir).await != crate::queue_ipc::EndpointState::Offline {
                let state = AppState::init_client_only(dir);
                return Arc::new(Self { state, attached: true });
            }
        }
        Self::new(Some(dir))
    }

    /// 结果/文档中用于明确区分执行位置：`attached`（共享 GUI 队列）或 `local`（本进程独立执行）。
    pub fn mode(&self) -> &'static str {
        if self.attached { "attached" } else { "local" }
    }

    pub async fn ensure_engine(&self) -> Result<(), String> {
        ensure_engine_state(&self.state).await
    }

    pub async fn shutdown(&self) {
        if self.attached {
            return;
        }
        self.state.aria2.shutdown_clean().await;
    }

    pub async fn dispatch(&self, op: &str, args: &Value) -> Result<Value, AiError> {
        self.dispatch_with_timeout(op, args, 120_000).await
    }

    /// F16：外层调用方（CLI）可以把自己的总超时预算作为 IPC 的服务端处理上限；
    /// 客户端等待额外留出传输余量，但最终仍受调用方 `tokio::time::timeout` 约束。
    pub async fn dispatch_with_timeout(&self, op: &str, args: &Value, timeout_ms: u64) -> Result<Value, AiError> {
        let spec = catalog().iter().find(|s| s.name == op).ok_or_else(|| {
            AiError::new("ERR_UNKNOWN_OP", format!("未知能力：{op}；运行 ops 查看全部能力"), 3)
        })?;
        if self.attached && crate::queue_ipc::contains_credential_fields(args) {
            // 在 schema 校验之前拒绝：无论字段是否合法，凭据都不该进入传输层。
            return Err(AiError::new("ERR_IPC_FORBIDDEN", "队列 IPC 禁止传输凭据字段", 6));
        }
        validate_args(spec, args)?;
        if self.attached {
            if !is_queue_ipc_op(op) {
                return Err(AiError::new(
                    "ERR_IPC_UNSUPPORTED",
                    format!("附着模式不转发 {op}：该能力不属于任务队列/传输设置；请关闭 GUI 后用独立进程模式执行"),
                    6,
                ));
            }
            return crate::queue_ipc::request(&self.state.app_data_dir, op, args.clone(), timeout_ms)
                .await
                .map_err(|e| AiError::new(e.code, e.message, e.exit_code));
        }
        self.run(op, args).await.map_err(AiError::from_ipc)
    }

    async fn run(&self, op: &str, a: &Value) -> Result<Value, String> {
        run_local_state(&self.state, op, a).await
    }
}

/// F16：可以经本机 IPC 转发给桌面 GUI 的能力（transfer + download 两组）。
/// 不包含任何会话/登录/凭据操作；`list_dir` 等只读且依赖账号态的能力也留在本进程。
pub fn is_queue_ipc_op(op: &str) -> bool {
    matches!(
        op,
        "enqueue_upload" | "list_transfers" | "pause_transfer" | "resume_transfer"
            | "cancel_transfer" | "retry_transfer" | "clear_completed_transfers"
            | "get_transfer_settings" | "set_transfer_settings"
            | "add_cloud_downloads" | "add_url_downloads" | "list_downloads"
            | "pause_download" | "resume_download" | "remove_download" | "retry_download"
            | "pause_all_downloads" | "resume_all_downloads" | "restart_aria2_engine"
            | "get_download_engine_status" | "get_download_dir" | "validate_download_dir"
            | "set_download_dir"
    )
}

pub(crate) async fn ensure_engine_state(st: &Arc<AppState>) -> Result<(), String> {
    if st.aria2.get_status().state == DownloadEngineState::Running && st.aria2.rpc().await.is_ok() {
        return Ok(());
    }
    let ts = st.transfer_settings();
    st.aria2.start(&ts).await.map(|_| ())
}

async fn download_result_state(st: &Arc<AppState>, base: AddDownloadsResult, wait: bool, timeout_ms: u64) -> Value {
    let tasks = |gids: &[String]| -> Vec<DownloadTask> {
        let cache = st.aria2.tasks.lock();
        gids.iter().filter_map(|g| cache.iter().find(|t| &t.gid == g).cloned()).collect()
    };
    let mut timed_out = false;
    if wait && !base.gids.is_empty() {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.clamp(1_000, 600_000));
        loop {
            let all_done = base.gids.iter().all(|gid| {
                st.aria2.cached_task(gid).map(|t| matches!(
                    t.status, DownloadStatus::Complete | DownloadStatus::Error | DownloadStatus::Removed
                )).unwrap_or(true)
            });
            if all_done || Instant::now() >= deadline {
                timed_out = !all_done;
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    json!({
        "gids": base.gids,
        "failed": base.failed,
        "tasks": tasks(&base.gids),
        "timedOut": timed_out,
    })
}

/// F16：脱离 `AiContext` 的直接执行内核，供本进程模式与 GUI IPC 服务共用。
/// GUI 是唯一所有者时，服务器直接对 GUI 自己的 `AppState` 执行这里的能力。
pub(crate) async fn run_local_state(st: &Arc<AppState>, op: &str, a: &Value) -> Result<Value, String> {
        let client = st.client();
        match op {
            // ── session / diagnostics ──
            "get_status" => ok(st.status()),
            "get_quota" => {
                if !client.is_logged_in() {
                    return Err("ERR_AUTH:当前未登录，请先登录后再查询容量".into());
                }
                ok(client.quota().await.map_err(to_ipc_err)?)
            }
            "refresh_session" => {
                client.refresh_session_flow().await.map_err(to_ipc_err)?;
                let d = client.data.read();
                let cred = StoredCredential {
                    authorization: d.authorization.clone(),
                    mail_cookies: d.mail_cookies.clone(),
                    user_domain_id: d.user_domain_id.clone(),
                    account: d.account.clone(),
                };
                let _ = save_credential_to(&st.app_data_dir, &cred);
                ok(st.status())
            }
            "login_with_authorization" => {
                let clean = strip_basic(&s(a, "authorization"));
                if clean.is_empty() {
                    return Err("ERR_AUTH:Authorization 不能为空".into());
                }
                let seed = SessionData {
                    authorization: clean.clone(),
                    account: auth_account(&clean),
                    client_type: st.settings.lock().client_type.clone(),
                    domain_type: "personal_new".into(),
                    ..SessionData::default()
                };
                let temp = client.fresh_with_http(seed);
                tokio::time::timeout(Duration::from_secs(15), temp.route_policy())
                    .await.map_err(|_| "ERR_NETWORK:验证登录路由超时".to_string())?
                    .map_err(to_ipc_err)?;
                st.install_client(temp)?;
                ok(st.status())
            }
            "import_legacy_config" => {
                let path = legacy_config_path();
                let obj = read_legacy_config_at(&path)?;
                let get_s = |k: &str| obj.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
                let auth = strip_basic(&get_s("authorization"));
                let mail_cookies = get_s("mail_cookies");
                if auth.is_empty() && mail_cookies.is_empty() {
                    return Err("ERR_CONFIG:旧版配置中缺少 authorization 与 mail_cookies".into());
                }
                let account = {
                    let u = get_s("username");
                    if !u.is_empty() { u } else { auth_account(&auth) }
                };
                let domain = match get_s("type").as_str() {
                    "personal_new" | "personal" | "family" | "group" | "share" => get_s("type"),
                    _ => "personal_new".into(),
                };
                let client_type = if get_s("client_type") == "pc" { "pc" } else { "web" }.to_string();
                let seed = SessionData {
                    authorization: auth.clone(),
                    mail_cookies: mail_cookies.clone(),
                    user_domain_id: get_s("user_domain_id"),
                    account,
                    domain_type: domain,
                    cloud_id: get_s("cloud_id"),
                    client_type,
                    link_id: get_s("link_id"),
                    ..SessionData::default()
                };
                let temp = client.fresh_with_http(seed);
                let mut verified = false;
                if !auth.is_empty() {
                    let _ = temp.refresh_token().await;
                    if tokio::time::timeout(Duration::from_secs(15), temp.route_policy())
                        .await.map(|r| r.is_ok()).unwrap_or(false) { verified = true; }
                }
                if !verified && !mail_cookies.is_empty() {
                    if temp.fast_login_with_cookies().await {
                        if tokio::time::timeout(Duration::from_secs(15), temp.route_policy())
                            .await.map(|r| r.is_ok()).unwrap_or(false) { verified = true; }
                    }
                }
                if !verified {
                    return Err("ERR_AUTH:旧版配置中的登录凭据已失效，验证未通过（未覆盖当前会话）".into());
                }
                st.install_client(temp)?;
                ok(st.status())
            }
            "logout" => {
                st.logout_all().await?;
                ok(json!({ "ok": true }))
            }
            "app_version" => ok(env!("CARGO_PKG_VERSION")),
            "get_app_paths" => {
                let _ = crate::credential::credential_path_in(&st.app_data_dir);
                let aria2_path = crate::aria2::resolve_aria2_binary(None)
                    .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("binaries/aria2c-x86_64-pc-windows-msvc.exe"));
                ok(json!({
                    "appDataDir": st.app_data_dir.to_string_lossy(),
                    "configDir": st.app_data_dir.to_string_lossy(),
                    "credentialPath": st.credential_path.to_string_lossy(),
                    "settingsPath": st.settings_path.to_string_lossy(),
                    "defaultDownloadDir": st.transfer_settings().default_download_dir,
                    "legacyConfigPath": legacy_config_path().to_string_lossy(),
                    "aria2BinPath": aria2_path.to_string_lossy(),
                }))
            }
            "get_security_info" => ok(json!({
                "storageMode": "dpapi",
                "credentialPath": st.credential_path.to_string_lossy(),
                "legacyPlaintextExists": legacy_config_path().exists(),
            })),

            // ── files ──
            "list_dir" => {
                const DOMAINS: [&str; 5] = ["personal_new", "personal", "family", "group", "share"];
                let eff_domain = opt_s(a, "domain").filter(|x| !x.is_empty())
                    .unwrap_or_else(|| client.domain_type());
                if !DOMAINS.contains(&eff_domain.as_str()) {
                    return Err(format!("ERR_SETTINGS_INVALID:不支持的存储域类型：{eff_domain}"));
                }
                let mut switched = false;
                {
                    let mut d = client.data.write();
                    if d.domain_type != eff_domain { d.domain_type = eff_domain.clone(); switched = true; }
                    if let Some(cid) = opt_s(a, "cloudId").filter(|x| !x.is_empty()) {
                        if d.cloud_id != cid { d.cloud_id = cid; switched = true; }
                    }
                    if let Some(lid) = opt_s(a, "linkId").filter(|x| !x.is_empty()) {
                        if d.link_id != lid { d.link_id = lid; switched = true; }
                    }
                    if switched { d.invalidate_dir_cache(); }
                }
                if switched { st.save_domain_settings_only(); }
                client.init_hosts().await.map_err(to_ipc_err)?;
                let (folder_id, out_path, items) = if let Some(fid) = opt_s(a, "folderId").filter(|x| !x.is_empty()) {
                    let items = client.list_dir_by_id(&fid).await.map_err(to_ipc_err)?;
                    (fid, opt_s(a, "path").unwrap_or_default(), items)
                } else {
                    let req_path = opt_s(a, "path").filter(|x| !x.is_empty()).unwrap_or_else(|| "/".into());
                    let target = client.resolve(&req_path).await.map_err(to_ipc_err)?;
                    if !target.is_dir { return Err(format!("ERR_NOT_DIR:不是目录：{req_path}")); }
                    let items = client.list_dir_by_id(&target.id).await.map_err(to_ipc_err)?;
                    (target.id, req_path, items)
                };
                let quota = client.data.read().quota_cache.clone();
                ok(ListDirResult { path: out_path, folder_id, domain: eff_domain, items, quota })
            }
            "create_folder" => { client.create_folder(&s(a, "parentPath"), &s(a, "name")).await.map_err(to_ipc_err)?; ok(json!({ "ok": true })) }
            "rename_item" => { client.rename_item(&s(a, "path"), &s(a, "newName")).await.map_err(to_ipc_err)?; ok(json!({ "ok": true })) }
            "move_items" => {
                client.need_personal_new("move/copy").map_err(to_ipc_err)?;
                let dst_dir = s(a, "dstDir");
                let target = client.resolve(&dst_dir).await.map_err(to_ipc_err)?;
                if !target.is_dir { return Err("ERR_NOT_DIR:目标不是目录".into()); }
                let copy = b(a, "copy");
                let paths = arr_s(a, "srcPaths");
                let mut succeeded = 0usize;
                let mut failed = Vec::new();
                for src in paths {
                    match client.move_one(&src, &dst_dir, copy).await {
                        Ok(()) => succeeded += 1,
                        Err(e) => failed.push(TaskFailure { path: src, error: to_ipc_err(e) }),
                    }
                }
                client.clear_dir_cache();
                ok(BatchOpResult { total: succeeded + failed.len(), succeeded, failed })
            }
            "remove_items" => {
                client.need_personal_new("remove").map_err(to_ipc_err)?;
                let paths = arr_s(a, "paths");
                let mut succeeded = 0usize;
                let mut failed = Vec::new();
                for p in paths {
                    match client.trash_one(&p).await {
                        Ok(()) => succeeded += 1,
                        Err(e) => failed.push(TaskFailure { path: p, error: to_ipc_err(e) }),
                    }
                }
                client.clear_dir_cache();
                ok(BatchOpResult { total: succeeded + failed.len(), succeeded, failed })
            }
            // ── F01 回收站（personal_new）──
            "recycle_list" => {
                let cursor = opt_s(a, "cursor").filter(|c| !c.trim().is_empty());
                let page_size = u64_arg(a, "pageSize").map(|n| n.min(100) as u32).unwrap_or(100);
                let res = client.recycle_list(cursor.as_deref(), page_size).await.map_err(to_ipc_err)?;
                ok(res)
            }
            "recycle_restore" => {
                let ids = arr_s(a, "fileIds");
                let res = client.recycle_restore(&ids).await.map_err(to_ipc_err)?;
                ok(res)
            }
            "recycle_delete_forever" => {
                let ids = arr_s(a, "fileIds");
                let res = client.recycle_delete_forever(&ids).await.map_err(to_ipc_err)?;
                ok(res)
            }
            "recycle_clear" => {
                let res = client.recycle_clear().await.map_err(to_ipc_err)?;
                ok(res)
            }
            "get_download_url" => {
                let eff_domain = opt_s(a, "domain").filter(|x| !x.is_empty()).unwrap_or_else(|| client.domain_type());
                let target_item = if let Some(it) = obj(a, "item") {
                    serde_json::from_value::<FileItem>(it).map_err(|e| format!("ERR_PARAM:item 不是合法的 FileItem：{e}"))?
                } else if let Some(rp) = opt_s(a, "remotePath").filter(|x| !x.is_empty()) {
                    client.resolve(&rp).await.map_err(to_ipc_err)?
                } else {
                    return Err("ERR_API:请提供 remotePath 或 item 参数".into());
                };
                ok(client.download_url_for(&target_item, &eff_domain).await.map_err(to_ipc_err)?)
            }
            "get_preview" => {
                let domain = opt_s(a, "domain").filter(|x| !x.is_empty());
                let target_item = if let Some(it) = obj(a, "item") {
                    serde_json::from_value::<FileItem>(it).map_err(|e| format!("ERR_PARAM:item 不是合法的 FileItem：{e}"))?
                } else {
                    crate::commands::preview::resolve_preview_target(st, None, opt_s(a, "remotePath").as_deref()).await?
                };
                ok(crate::commands::preview::preview_for_item(st, &target_item, domain.as_deref()).await?)
            }
            "share_list" => {
                let lid = s(a, "linkId");
                if lid.trim().is_empty() { return Err("ERR_API:linkId 不能为空".into()); }
                client.init_hosts().await.map_err(to_ipc_err)?;
                let raw_node = opt_s(a, "nodeId").filter(|x| !x.is_empty()).unwrap_or_else(|| "root".into());
                let nid = if raw_node.contains('|') { raw_node.rsplit('|').next().unwrap_or("root") } else { &raw_node };
                ok(client.share_list(lid.trim(), opt_s(a, "password").unwrap_or_default().trim(), nid).await.map_err(to_ipc_err)?)
            }
            "share_download_url" => {
                let lid = s(a, "linkId");
                let co_id = s(a, "coId");
                if lid.trim().is_empty() || co_id.trim().is_empty() {
                    return Err("ERR_API:linkId 与 coId 不能为空".into());
                }
                ok(client.share_download_url(lid.trim(), opt_s(a, "password").unwrap_or_default().trim(), co_id.trim()).await.map_err(to_ipc_err)?)
            }
            "search_files" => {
                let keyword = s(a, "keyword");
                let kind = opt_s(a, "type");
                let page = match u64_arg(a, "page") {
                    None => None,
                    Some(n) if (1..=crate::protocol::search::PAGE_MAX as u64).contains(&n) => Some(n as u32),
                    Some(_) => return Err("ERR_PARAM:page 需在 1..=10000 之间".into()),
                };
                let page_size = match u64_arg(a, "pageSize") {
                    None => None,
                    Some(n) if (1..=crate::protocol::search::PAGE_SIZE_MAX as u64).contains(&n) => Some(n as u32),
                    Some(_) => return Err("ERR_PARAM:pageSize 需在 1..=100 之间".into()),
                };
                ok(crate::protocol::search::search_files(&client, &keyword, kind.as_deref(), page, page_size).await.map_err(to_ipc_err)?)
            }

            // ── 我的分享管理（发出/收到列表、创建、取消；不涉及解析他人分享链接） ──
            "create_share" => {
                let input = crate::protocol::share_manage_api::CreateShareInput {
                    item_ids: arr_s(a, "itemIds"),
                    expires: s(a, "expires"),
                    password: s(a, "password"),
                    name: opt_s(a, "name").unwrap_or_default(),
                };
                ok(crate::commands::share_manage::create_share_impl(st, input).await?)
            }
            "list_shares" => {
                let qry_type = a.get("qryType").and_then(Value::as_i64).unwrap_or(1);
                let page = match a.get("page").and_then(Value::as_i64) {
                    Some(v) if (1..=u32::MAX as i64).contains(&v) => v as u32,
                    Some(_) => return Err("ERR_PARAM:page 必须是 1..=4294967295 的整数".into()),
                    None => 1,
                };
                let page_size = match a.get("pageSize").and_then(Value::as_i64) {
                    Some(v) if (1..=u32::MAX as i64).contains(&v) => v as u32,
                    Some(_) => return Err("ERR_PARAM:pageSize 必须是 1..=100 的整数".into()),
                    None => crate::protocol::share_manage_api::DEFAULT_PAGE_SIZE,
                };
                ok(crate::commands::share_manage::list_shares_impl(st, qry_type, page, page_size).await?)
            }
            "revoke_shares" => {
                ok(crate::commands::share_manage::revoke_shares_impl(st, arr_s(a, "linkIds")).await?)
            }

            // ── transfer ──
            "enqueue_upload" => {
                let ids = st.uploads.enqueue(arr_s(a, "localPaths"), s(a, "remoteDir"))?;
                let timeout_ms = u64_arg(a, "timeoutMs").unwrap_or(60_000).clamp(1_000, 600_000);
                let mut timed_out = false;
                if b(a, "wait") {
                    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
                    loop {
                        let all_done = ids.iter().all(|id| st.uploads.get_task(id)
                            .map(|t| matches!(t.status, TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Canceled))
                            .unwrap_or(true));
                        if all_done || Instant::now() >= deadline {
                            timed_out = !all_done;
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                }
                let tasks: Vec<_> = ids.iter().filter_map(|id| st.uploads.get_task(id)).collect();
                ok(json!({ "taskIds": ids, "tasks": tasks, "timedOut": timed_out }))
            }
            "list_transfers" => ok(st.uploads.list()),
            "pause_transfer" => { st.uploads.pause(&s(a, "taskId"))?; ok(json!({ "ok": true })) }
            "resume_transfer" => { st.uploads.resume(&s(a, "taskId"))?; ok(json!({ "ok": true })) }
            "cancel_transfer" => { st.uploads.cancel(&s(a, "taskId"))?; ok(json!({ "ok": true })) }
            "retry_transfer" => { st.uploads.retry(&s(a, "taskId"))?; ok(json!({ "ok": true })) }
            "clear_completed_transfers" => { st.uploads.clear_completed(); ok(json!({ "ok": true })) }
            "get_transfer_settings" => ok(st.transfer_settings()),
            "set_transfer_settings" => {
                let raw = obj(a, "settings").ok_or_else(|| "ERR_PARAM:settings 不能为空".to_string())?;
                const ALLOWED: &[&str] = &[
                    "downloadConcurrency", "uploadConcurrency", "defaultDownloadDir",
                    "maxUploadBps", "maxDownloadBps",
                ];
                let raw_obj = raw.as_object().unwrap();
                for k in raw_obj.keys() {
                    if !ALLOWED.contains(&k.as_str()) {
                        return Err(format!("ERR_PARAM:未知的传输设置字段：{k}"));
                    }
                }
                // 支持部分字段更新：与当前持久化设置合并后再反序列化（types::TransferSettings 无 serde default）。
                let mut merged = serde_json::to_value(st.transfer_settings())
                    .map_err(|e| format!("ERR_API:序列化当前设置失败：{e}"))?;
                if let (Some(m), Some(patch)) = (merged.as_object_mut(), raw.as_object()) {
                    for (k, v) in patch {
                        m.insert(k.clone(), v.clone());
                    }
                }
                let ts: TransferSettings = serde_json::from_value(merged)
                    .map_err(|e| format!("ERR_PARAM:settings 字段不合法：{e}"))?;
                let effective = st.update_transfer_settings(ts)?;
                let _ = st.aria2.apply_download_settings(&effective).await;
                ok(effective)
            }

            // ── download ──
            "add_cloud_downloads" => {
                ensure_engine_state(st).await?;
                let items = match obj(a, "items") {
                    Some(v) => Some(serde_json::from_value::<Vec<FileItem>>(v)
                        .map_err(|e| format!("ERR_PARAM:items 不是合法的 FileItem 数组：{e}"))?),
                    None => None,
                };
                let remote_paths = opt_arr_s(a, "remotePaths");
                if items.as_ref().map(|x| x.is_empty()).unwrap_or(true) && remote_paths.as_ref().map(|x| x.is_empty()).unwrap_or(true) {
                    return Err("ERR_PARAM:items 与 remotePaths 至少提供一个".into());
                }
                ok(download_result_state(st,
                    add_cloud_items(st, items, remote_paths, opt_s(a, "dir"), None).await?,
                    b(a, "wait"),
                    u64_arg(a, "timeoutMs").unwrap_or(60_000),
                ).await)
            }
            "add_url_downloads" => {
                ensure_engine_state(st).await?;
                ok(download_result_state(st,
                    crate::commands::download::add_url_items(st, arr_s(a, "urls"), opt_s(a, "dir")).await?,
                    b(a, "wait"),
                    u64_arg(a, "timeoutMs").unwrap_or(60_000),
                ).await)
            }
            "list_downloads" => ok(st.aria2.tasks.lock().clone()),
            "pause_download" => { st.aria2.pause_gid(&s(a, "gid")).await?; ok(json!({ "ok": true })) }
            "resume_download" => { st.aria2.resume_gid(&s(a, "gid")).await?; ok(json!({ "ok": true })) }
            "remove_download" => { st.aria2.remove_gid(&s(a, "gid")).await?; ok(json!({ "ok": true })) }
            "retry_download" => {
                let gid = s(a, "gid");
                let meta = st.aria2.meta_of(&gid)
                    .ok_or_else(|| "ERR_NOT_FOUND:未找到该下载任务的元数据，请重新添加下载".to_string())?;
                let new_url = crate::commands::download::refreshed_download_url(st, &meta).await?;
                ok(st.aria2.replace_retry(&gid, &new_url).await?)
            }
            "pause_all_downloads" => { st.aria2.pause_all().await?; ok(json!({ "ok": true })) }
            "resume_all_downloads" => { st.aria2.resume_all().await?; ok(json!({ "ok": true })) }
            "restart_aria2_engine" => {
                let ts = st.transfer_settings();
                ok(st.aria2.restart(&ts).await
                    .map_err(|e| if e.starts_with("ERR_") { e } else { format!("ERR_ARIA2_CONNECT:{e}") })?)
            }
            "get_download_engine_status" => ok(st.aria2.get_status()),
            "get_download_dir" => ok(st.transfer_settings().default_download_dir),
            "validate_download_dir" => ok(validate_dir_common(&s(a, "path"))),
            "set_download_dir" => {
                let v = validate_dir_common(&s(a, "path"));
                if !v.valid { return Err(path_err_for_validation(&v)); }
                st.settings.lock().default_download_dir = v.normalized_path.clone();
                st.persist_settings()?;
                let _ = st.aria2.change_global_options(json!({ "dir": v.normalized_path })).await;
                ok(st.transfer_settings())
            }
            _ => Err(format!("ERR_UNKNOWN_OP:未知能力：{op}")),
        }
}

pub(crate) fn validate_args(spec: &OpSpec, args: &Value) -> Result<(), AiError> {
    let obj = args.as_object().ok_or_else(|| AiError::new("ERR_PARAM", "参数必须是 JSON 对象", 6))?;
    for key in obj.keys() {
        if !spec.params.iter().any(|p| p.name == key.as_str()) {
            let allowed: Vec<&str> = spec.params.iter().map(|p| p.name).collect();
            return Err(AiError::new("ERR_PARAM", format!("未知参数：{key}；可用参数：{}", allowed.join(", ")), 6));
        }
    }
    for p in spec.params {
        let v = obj.get(p.name).filter(|v| !v.is_null());
        if p.required && v.is_none() {
            return Err(AiError::new("ERR_PARAM", format!("缺少必填参数：{}", p.name), 6));
        }
        if let Some(v) = v {
            let ok = match p.kind {
                "boolean" => v.is_boolean(),
                "integer" => v.is_u64() || v.is_i64(),
                "string_array" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
                "array" => v.is_array(),
                "object" => v.is_object(),
                _ => v.is_string(),
            };
            if !ok {
                return Err(AiError::new("ERR_PARAM", format!("参数 {} 类型错误，期望 {}", p.name, p.kind), 6));
            }
        }
    }
    Ok(())
}

fn ok<T: Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| format!("ERR_API:结果序列化失败：{e}"))
}

fn s(a: &Value, k: &str) -> String {
    a.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}
fn opt_s(a: &Value, k: &str) -> Option<String> {
    a.get(k).and_then(Value::as_str).map(str::to_string)
}
fn b(a: &Value, k: &str) -> bool {
    a.get(k).and_then(Value::as_bool).unwrap_or(false)
}
fn u64_arg(a: &Value, k: &str) -> Option<u64> {
    a.get(k).and_then(Value::as_u64)
}
fn obj(a: &Value, k: &str) -> Option<Value> {
    a.get(k).filter(|v| !v.is_null()).cloned()
}
fn arr_s(a: &Value, k: &str) -> Vec<String> {
    a.get(k).and_then(Value::as_array).map(|arr| {
        arr.iter().filter_map(Value::as_str).map(str::to_string).collect()
    }).unwrap_or_default()
}
fn opt_arr_s(a: &Value, k: &str) -> Option<Vec<String>> {
    a.get(k).and_then(Value::as_array).map(|arr| {
        arr.iter().filter_map(Value::as_str).map(str::to_string).collect()
    })
}
