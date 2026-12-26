//! pannext-cli 参数解析与执行入口（零新增依赖，stdlib 解析）。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use serde_json::{json, Value};

use super::{catalog, AiContext, AiError, OpSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Json,
    Text,
}

#[derive(Debug, Clone)]
pub struct CliOptions {
    pub op: String,
    pub args: Value,
    pub data_dir: Option<PathBuf>,
    pub format: OutputFormat,
    pub compact: bool,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone)]
pub enum CliAction {
    Run(CliOptions),
    Help(Option<String>),
    Version,
    Ops { compact: bool, data_dir: Option<PathBuf> },
}

pub const USAGE: &str = "\
139PanNext CLI — 无头调用中国移动云盘核心能力（与桌面 App 共享 DPAPI 凭据）

用法:
  pannext-cli [全局选项] <能力名> [能力参数]
  pannext-cli ops                 # 列出全部能力（机器可读 JSON）
  pannext-cli help [能力名]       # 查看总帮助或某个能力的参数说明
  pannext-cli --version           # 输出版本号

全局选项:
  -h, --help              显示帮助
  -V, --version           显示版本号
      --data-dir <PATH>   覆盖数据目录（默认 %APPDATA%\\139PanNext，可用 PANNEXT_DATA_DIR）
      --format <json|text> 输出格式，默认 json（机器可读信封）
      --compact           JSON 单行紧凑输出
      --timeout <MS>      单次操作超时（毫秒，默认 120000）

能力参数:
  --key value / --key=value / --json '{\"key\": value}'
  布尔开关可直接写 --copy（等价于 --copy=true）；数组参数可重复写 --paths a --paths b

退出码:
  0 成功 | 2 用法错误 | 3 未知能力 | 4 认证失败 | 5 未找到
  6 参数/路径/存储域非法 | 7 网络错误 | 10 下载引擎错误
  11 任务启动失败 | 12 超时 | 1 其他业务错误

示例:
  pannext-cli get_status
  pannext-cli list_dir --path /
  pannext-cli add_url_downloads --urls https://example.com/a.zip
  pannext-cli enqueue_upload --localPaths C:\\tmp\\a.txt --remoteDir / --wait true
";

pub fn op_help(spec: &OpSpec) -> String {
    let mut out = format!("{} — {}\n分组: {}  |  {}\n", spec.name, spec.description, spec.group,
        if spec.read_only { "只读" } else { "写操作" });
    if spec.params.is_empty() {
        out.push_str("参数: 无\n");
    } else {
        out.push_str("参数:\n");
        for p in spec.params {
            out.push_str(&format!("  --{:<16} {:<14} {}\n", p.name, p.kind,
                if p.required { format!("[必填] {}", p.description) } else { format!("[可选] {}", p.description) }));
        }
    }
    out.push_str(&format!("调用: pannext-cli {} --json '{{...}}'\n", spec.name));
    out
}

pub fn parse_cli(argv: &[String]) -> Result<CliAction, AiError> {
    let mut op: Option<String> = None;
    let mut args = BTreeMap::<String, Value>::new();
    let mut data_dir: Option<PathBuf> = None;
    let mut format = OutputFormat::Json;
    let mut compact = false;
    let mut timeout_ms = 120_000u64;

    let mut i = 0;
    while i < argv.len() {
        let token = &argv[i];
        if token == "-h" || token == "--help" {
            return Ok(CliAction::Help(op));
        }
        if token == "-V" || token == "--version" {
            return Ok(CliAction::Version);
        }
        if token == "--compact" {
            compact = true;
            i += 1;
            continue;
        }
        let (flag, inline) = match token.split_once('=') {
            Some((k, v)) => (k.to_string(), Some(v.to_string())),
            None => (token.clone(), None),
        };
        let take_value = |i: &mut usize, inline: Option<String>| -> Result<String, AiError> {
            if let Some(v) = inline { return Ok(v); }
            *i += 1;
            argv.get(*i).cloned().ok_or_else(|| usage_err(format!("选项 {flag} 缺少值")))
        };

        match flag.as_str() {
            "--format" => {
                let v = take_value(&mut i, inline.clone())?;
                format = match v.as_str() {
                    "json" => OutputFormat::Json,
                    "text" => OutputFormat::Text,
                    _ => return Err(usage_err(format!("--format 仅支持 json|text，收到：{v}"))),
                };
            }
            "--data-dir" => data_dir = Some(PathBuf::from(take_value(&mut i, inline.clone())?)),
            "--timeout" => {
                let v = take_value(&mut i, inline.clone())?;
                timeout_ms = v.parse::<u64>()
                    .ok()
                    .filter(|ms| *ms > 0)
                    .ok_or_else(|| usage_err(format!("--timeout 必须是正整数毫秒：{v}")))?;
            }
            "--json" => {
                let v = take_value(&mut i, inline.clone())?;
                let obj: Value = serde_json::from_str(&v)
                    .map_err(|e| usage_err(format!("--json 解析失败：{e}")))?;
                if !obj.is_object() { return Err(usage_err("--json 必须是 JSON 对象")); }
                for (k, val) in obj.as_object().unwrap() {
                    args.insert(k.clone(), val.clone());
                }
            }
            "--" => {
                if op.is_none() && i + 1 < argv.len() {
                    op = Some(argv[i + 1].clone());
                    i += 2;
                    continue;
                }
                return Err(usage_err("多余的 -- 参数"));
            }
            _ if flag.starts_with("--") => {
                let key = &flag[2..];
                let spec = op.as_deref().and_then(find_op)
                    .ok_or_else(|| usage_err(format!("请先指定能力名，再传参数 {flag}")))?;
                let ps = spec.params.iter().find(|p| p.name == key)
                    .ok_or_else(|| usage_err(format!("能力 {} 不支持参数 --{key}；运行 help {} 查看参数", spec.name, spec.name)))?;
                let raw = match ps.kind {
                    "boolean" => match inline {
                        Some(ref v) => Value::String(v.clone()),
                        None => Value::Bool(true),
                    },
                    "string_array" => Value::Null, // 由下方分支统一取一次值
                    _ => Value::String(take_value(&mut i, inline.clone())?),
                };
                let val = if ps.kind == "string_array" {
                    // 数组参数允许重复传值；--key=["a","b"] 形式按 JSON 数组解析。
                    match inline.as_deref().and_then(|v| serde_json::from_str::<Value>(v).ok()) {
                        Some(Value::Array(items)) => Value::Array(items),
                        _ => Value::String(take_value(&mut i, inline.clone())?),
                    }
                } else {
                    coerce_param(ps.kind, &raw)?
                };
                if ps.kind == "string_array" {
                    let entry = args.entry(key.to_string()).or_insert_with(|| json!([]));
                    let arr = entry.as_array_mut().ok_or_else(|| usage_err(format!("--{key} 不能与 --json 数组混用")))?;
                    match val {
                        Value::Array(items) => arr.extend(items),
                        Value::String(s) => arr.push(json!(s)),
                        _ => {}
                    }
                } else {
                    args.insert(key.to_string(), val);
                }
            }
            _ => {
                if op.is_none() {
                    if token == "help" {
                        return Ok(CliAction::Help(argv.get(i + 1).filter(|t| !t.starts_with('-')).cloned()));
                    }
                    op = Some(token.clone());
                } else {
                    return Err(usage_err(format!("无法识别的位置参数：{token}")));
                }
            }
        }
        i += 1;
    }

    let op = op.ok_or_else(|| usage_err("缺少能力名；运行 pannext-cli --help 查看用法"))?;
    if op == "version" {
        return Ok(CliAction::Version);
    }
    if op == "ops" {
        return Ok(CliAction::Ops { compact, data_dir });
    }
    if let Some(spec) = find_op(&op) {
        let args = Value::Object(args.into_iter().collect());
        for p in spec.params {
            if p.required && args.get(p.name).is_none_or(Value::is_null) {
                return Err(AiError::new("ERR_PARAM", format!("缺少必填参数：--{}（{}）", p.name, p.description), 6));
            }
        }
        return Ok(CliAction::Run(CliOptions { op, args, data_dir, format, compact, timeout_ms }));
    }
    Err(AiError::new("ERR_UNKNOWN_OP", format!("未知能力：{op}；运行 pannext-cli ops 查看全部能力"), 3))
}

fn coerce_param(kind: &str, raw: &Value) -> Result<Value, AiError> {
    match kind {
        "boolean" => match raw {
            Value::Bool(b) => Ok(json!(b)),
            Value::String(s) => match s.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Ok(json!(true)),
                "false" | "0" | "no" => Ok(json!(false)),
                _ => Err(usage_err(format!("布尔参数值非法：{s}"))),
            },
            _ => Err(usage_err("布尔参数值非法")),
        },
        "integer" => match raw {
            Value::Number(n) if n.is_u64() || n.is_i64() => Ok(raw.clone()),
            Value::String(s) => s.parse::<u64>().map(|v| json!(v))
                .map_err(|_| usage_err(format!("整数参数值非法：{s}"))),
            _ => Err(usage_err("整数参数值非法")),
        },
        "string_array" | "array" | "object" => match raw {
            Value::String(s) => serde_json::from_str::<Value>(s)
                .map_err(|e| usage_err(format!("JSON 参数解析失败：{e}"))),
            v => Ok(v.clone()),
        },
        _ => Ok(raw.clone()),
    }
}

fn usage_err(msg: impl Into<String>) -> AiError {
    AiError::new("ERR_USAGE", msg, 2)
}

fn find_op(name: &str) -> Option<&'static OpSpec> {
    catalog().iter().find(|s| s.name == name)
}

pub fn envelope(ok: bool, op: &str, data: Value, error: Option<Value>, duration_ms: u128) -> Value {
    json!({ "ok": ok, "op": op, "data": data, "error": error, "duration_ms": duration_ms })
}

/// F16：业务结果信封附带 `mode`（attached = 已转发到桌面 GUI 的唯一队列；local = 本进程独立执行）。
pub fn envelope_with_mode(ok: bool, op: &str, data: Value, error: Option<Value>, duration_ms: u128, mode: &str) -> Value {
    let mut v = envelope(ok, op, data, error, duration_ms);
    v["mode"] = json!(mode);
    v
}

fn print_json(v: &Value, compact: bool) {
    if compact {
        println!("{}", serde_json::to_string(v).unwrap_or_else(|_| "{}".into()));
    } else {
        println!("{}", serde_json::to_string_pretty(v).unwrap_or_else(|_| "{}".into()));
    }
}

fn print_text(op: &str, data: &Value) {
    match data {
        Value::String(s) => println!("{s}"),
        Value::Array(items) => {
            println!("{op}: {} 项", items.len());
            for item in items {
                println!("  {}", serde_json::to_string(item).unwrap_or_default());
            }
        }
        Value::Object(_) => println!("{}", serde_json::to_string_pretty(data).unwrap_or_default()),
        other => println!("{op}: {other}"),
    }
}

pub fn run_cli(argv: &[String]) -> i32 {
    let action = match parse_cli(argv) {
        Ok(a) => a,
        Err(e) => {
            let is_text = argv.iter().any(|a| a == "--format=text")
                || argv.windows(2).any(|w| w[0] == "--format" && w[1] == "text");
            if is_text {
                eprintln!("ERROR [{}] {}", e.code, e.message);
                eprintln!("{}", USAGE);
            } else {
                print_json(&envelope(false, "", Value::Null, Some(e.to_json()), 0), argv.iter().any(|a| a == "--compact"));
                eprintln!("ERROR [{}] {}", e.code, e.message);
            }
            return e.exit_code;
        }
    };
    match action {
        CliAction::Help(op) => {
            match op.as_deref().and_then(find_op) {
                Some(spec) => print!("{}", op_help(spec)),
                None => print!("{USAGE}"),
            }
            0
        }
        CliAction::Version => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            0
        }
        CliAction::Ops { compact, .. } => {
            let list: Vec<Value> = catalog().iter().map(|s| json!({
                "name": s.name,
                "group": s.group,
                "description": s.description,
                "readOnly": s.read_only,
                "inputSchema": s.input_schema(),
            })).collect();
            print_json(&envelope(true, "ops", json!(list), None, 0), compact);
            0
        }
        CliAction::Run(opts) => {
            // CLI 为一次性进程，默认同步等待下载完成，避免退出回收 aria2 中断任务。
            let mut args = opts.args.clone();
            if matches!(opts.op.as_str(), "add_url_downloads" | "add_cloud_downloads") {
                if let Some(obj) = args.as_object_mut() {
                    obj.entry("wait").or_insert_with(|| json!(true));
                    obj.entry("timeoutMs").or_insert_with(|| json!(opts.timeout_ms));
                }
            }
            let start = Instant::now();
            let (mode, res) = tauri::async_runtime::block_on(async {
                let ctx = AiContext::open(opts.data_dir.clone()).await;
                let mode = ctx.mode();
                let out = match tokio::time::timeout(
                    std::time::Duration::from_millis(opts.timeout_ms),
                    ctx.dispatch_with_timeout(&opts.op, &args, opts.timeout_ms),
                ).await {
                    Ok(r) => r,
                    Err(_) => Err(AiError::new("ERR_TIMEOUT", format!("操作 {} 超过 {}ms 未完成", opts.op, opts.timeout_ms), 12)),
                };
                ctx.shutdown().await;
                (mode, out)
            });
            let ms = start.elapsed().as_millis();
            match res {
                Ok(data) => {
                    match opts.format {
                        OutputFormat::Json => print_json(&envelope_with_mode(true, &opts.op, data, None, ms, mode), opts.compact),
                        OutputFormat::Text => print_text(&opts.op, &data),
                    }
                    0
                }
                Err(e) => {
                    let code = e.exit_code;
                    match opts.format {
                        OutputFormat::Json => print_json(&envelope_with_mode(false, &opts.op, Value::Null, Some(e.to_json()), ms, mode), opts.compact),
                        OutputFormat::Text => eprintln!("ERROR [{}] {}", e.code, e.message),
                    }
                    code
                }
            }
        }
    }
}
