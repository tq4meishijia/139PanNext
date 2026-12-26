//! MCP Server（JSON-RPC 2.0 over stdio），工具目录直接来自 `ai::catalog()`。

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter};

use super::{catalog, AiContext, AiError, MCP_PROTOCOL_VERSION};

pub const MCP_HELP: &str = "\
139PanNext MCP Server — 通过 stdio 暴露中国移动云盘核心能力

用法:
  pannext-mcp [--data-dir <PATH>] [--stdio]
  pannext-mcp --help | --version

环境变量:
  PANNEXT_DATA_DIR    覆盖数据目录（默认 %APPDATA%\\139PanNext）

协议:
  JSON-RPC 2.0 / MCP 2024-11-05（stdio，每行一条 JSON）
  方法: initialize / notifications/initialized / ping / tools/list / tools/call
        resources/list / prompts/list
  工具业务失败返回 isError=true + JSON 错误体，不使用 JSON-RPC error。
";

pub fn parse_args(argv: &[String]) -> Result<Option<PathBuf>, AiError> {
    let mut data_dir = None;
    let mut i = 0;
    while i < argv.len() {
        let t = &argv[i];
        match t.as_str() {
            "-h" | "--help" => return Ok(None),
            "-V" | "--version" => return Ok(None),
            "--stdio" => {}
            _ => {
                let (flag, inline) = match t.split_once('=') {
                    Some((k, v)) => (k, Some(v.to_string())),
                    None => (t.as_str(), None),
                };
                if flag == "--data-dir" {
                    let v = match inline {
                        Some(v) => v,
                        None => {
                            i += 1;
                            argv.get(i).cloned().ok_or_else(|| AiError::new("ERR_USAGE", "--data-dir 缺少值", 2))?
                        }
                    };
                    data_dir = Some(PathBuf::from(v));
                } else {
                    return Err(AiError::new("ERR_USAGE", format!("未知选项：{t}"), 2));
                }
            }
        }
        i += 1;
    }
    Ok(Some(data_dir.unwrap_or_else(|| super::default_data_dir())))
}

fn rpc_result(id: Value, result: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

fn rpc_error(id: Value, code: i32, message: impl Into<String>) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } }).to_string()
}

pub async fn handle_message(ctx: &Arc<AiContext>, raw: &str) -> Option<String> {
    let msg: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(e) => return Some(rpc_error(Value::Null, -32700, format!("Parse error: {e}"))),
    };
    if !msg.is_object() || msg.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(rpc_error(Value::Null, -32600, "Invalid Request: 必须是 jsonrpc=2.0 的 JSON 对象"));
    }
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    let is_notification = id.is_none();

    let response = match method {
        "initialize" => rpc_result(id.unwrap_or(Value::Null), json!({
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "139pannext", "version": env!("CARGO_PKG_VERSION") },
            "instructions": format!("139PanNext 中国移动云盘能力集。先 tools/list 获取工具与参数，再按业务意图调用；写操作（删除/移动/上传/下载）执行前请先向用户确认。当前队列模式：{}（attached=任务队列/设置转发给运行中的桌面 GUI，本进程不建第二个引擎；local=本进程独立执行）。", ctx.mode())
        })),
        "notifications/initialized" | "notifications/cancelled" => return None,
        "ping" => rpc_result(id.unwrap_or(Value::Null), json!({})),
        "resources/list" => rpc_result(id.unwrap_or(Value::Null), json!({ "resources": [] })),
        "prompts/list" => rpc_result(id.unwrap_or(Value::Null), json!({ "prompts": [] })),
        "tools/list" => {
            let tools: Vec<Value> = catalog().iter().map(|s| json!({
                "name": s.name,
                "description": s.mcp_description(),
                "inputSchema": s.input_schema(),
            })).collect();
            rpc_result(id.unwrap_or(Value::Null), json!({ "tools": tools }))
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if name.is_empty() || !catalog().iter().any(|s| s.name == name) {
                return Some(rpc_error(id.unwrap_or(Value::Null), -32602, format!("Unknown tool: {name}")));
            }
            if !arguments.is_object() {
                return Some(rpc_error(id.unwrap_or(Value::Null), -32602, "Invalid params: arguments 必须是 JSON 对象"));
            }
            let mode = ctx.mode();
            let result = match ctx.dispatch(name, &arguments).await {
                Ok(data) => json!({
                    "content": [{ "type": "text", "text": serde_json::to_string(&data).unwrap_or_else(|_| "null".into()) }],
                    "isError": false,
                    "_meta": { "mode": mode }
                }),
                Err(e) => json!({
                    "content": [{ "type": "text", "text": serde_json::to_string(&json!({
                        "op": name, "error": e.to_json()
                    })).unwrap_or_else(|_| "{}".into()) }],
                    "isError": true,
                    "_meta": { "mode": mode }
                }),
            };
            rpc_result(id.unwrap_or(Value::Null), result)
        }
        _ => rpc_error(id.unwrap_or(Value::Null), -32601, format!("Method not found: {method}")),
    };
    if is_notification { None } else { Some(response) }
}

pub async fn serve_stdio(ctx: Arc<AiContext>) {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin).lines();
    let mut writer = BufWriter::new(stdout);
    while let Ok(Some(line)) = reader.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() { continue; }
        if let Some(resp) = handle_message(&ctx, trimmed).await {
            let _ = writer.write_all(resp.as_bytes()).await;
            let _ = writer.write_all(b"\n").await;
            let _ = writer.flush().await;
        }
    }
    ctx.shutdown().await;
}
