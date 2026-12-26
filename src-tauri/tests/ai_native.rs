use std::collections::HashSet;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;

use pannext_lib::ai::cli::{parse_cli, CliAction, OutputFormat};
use pannext_lib::ai::mcp::handle_message;
use pannext_lib::ai::{catalog, exit_code_for, AiContext, AiError, MCP_PROTOCOL_VERSION};
use serde_json::{json, Value};

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn test_dir(tag: &str) -> std::path::PathBuf {
    std::env::current_dir().unwrap().join(format!("ai-native-test-{tag}-{}", std::process::id()))
}

#[test]
fn catalog_names_unique_and_schemas_valid() {
    let ops = catalog();
    assert!(ops.len() >= 35, "能力目录不完整");
    let mut names = HashSet::new();
    for op in ops {
        assert!(names.insert(op.name), "重复能力名：{}", op.name);
        assert!(!op.description.is_empty());
        let schema = op.input_schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        let required = schema["required"].as_array().unwrap();
        for p in op.params {
            assert!(schema["properties"].get(p.name).is_some(), "缺少参数定义：{}", p.name);
            assert_eq!(required.iter().any(|r| r == p.name), p.required);
        }
    }
}

#[test]
fn cli_parses_global_and_op_params() {
    let opts = match parse_cli(&argv(&[
        "--format", "text", "--compact", "--timeout", "5000", "--data-dir", "C:/tmp/d",
        "move_items", "--srcPaths", "/a.txt", "--srcPaths", "/b.txt", "--dstDir", "/dst", "--copy",
    ])).unwrap() {
        CliAction::Run(o) => o,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(opts.op, "move_items");
    assert_eq!(opts.format, OutputFormat::Text);
    assert!(opts.compact);
    assert_eq!(opts.timeout_ms, 5000);
    assert_eq!(opts.args["srcPaths"], json!(["/a.txt", "/b.txt"]));
    assert_eq!(opts.args["copy"], json!(true));
    assert_eq!(opts.args["dstDir"], json!("/dst"));

    let via_json = match parse_cli(&argv(&[
        "add_url_downloads", "--json", r#"{"urls":["https://a/1.zip"]}"#,
    ])).unwrap() {
        CliAction::Run(o) => o,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(via_json.args["urls"], json!(["https://a/1.zip"]));
    assert!(matches!(parse_cli(&argv(&["ops"])).unwrap(), CliAction::Ops { .. }));
    assert!(matches!(parse_cli(&argv(&["help", "list_dir"])).unwrap(), CliAction::Help(Some(_))));
}

#[test]
fn cli_error_codes_and_help() {
    assert_eq!(parse_cli(&argv(&[])).unwrap_err().exit_code, 2);
    assert_eq!(parse_cli(&argv(&["--format", "xml", "get_status"])).unwrap_err().exit_code, 2);
    assert_eq!(parse_cli(&argv(&["no_such_op"])).unwrap_err().exit_code, 3);
    assert_eq!(parse_cli(&argv(&["create_folder"])).unwrap_err().code, "ERR_PARAM");
    assert_eq!(parse_cli(&argv(&["create_folder", "--parentPath", "/", "--name", "x", "--bogus", "1"])).unwrap_err().code, "ERR_USAGE");
    assert!(matches!(parse_cli(&argv(&["--help"])).unwrap(), CliAction::Help(None)));
    assert!(matches!(parse_cli(&argv(&["--version"])).unwrap(), CliAction::Version));
    assert_eq!(exit_code_for("ERR_AUTH"), 4);
    assert_eq!(exit_code_for("ERR_NOT_FOUND"), 5);
    assert_eq!(exit_code_for("ERR_PATH_INVALID"), 6);
    assert_eq!(exit_code_for("ERR_NETWORK"), 7);
    assert_eq!(exit_code_for("ERR_ARIA2_CONNECT"), 10);
    assert_eq!(exit_code_for("ERR_TASK_START_FAILED"), 11);
    assert_eq!(exit_code_for("ERR_TIMEOUT"), 12);
    assert_eq!(AiError::from_ipc("ERR_AUTH_EXPIRED:登录已过期".into()).exit_code, 4);
}

#[tokio::test]
async fn dispatch_validates_op_and_params() {
    let ctx = AiContext::new(Some(test_dir("dispatch")));
    let e = ctx.dispatch("no_such_op", &json!({})).await.unwrap_err();
    assert_eq!(e.code, "ERR_UNKNOWN_OP");
    assert_eq!(e.exit_code, 3);
    let e = ctx.dispatch("create_folder", &json!({})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");
    assert_eq!(e.exit_code, 6);
    let e = ctx.dispatch("get_status", &json!({"unexpected": 1})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");
    let status = ctx.dispatch("get_status", &json!({})).await.unwrap();
    assert_eq!(status["loggedIn"], false);
    let quota = ctx.dispatch("get_quota", &json!({})).await.unwrap_err();
    assert_eq!(quota.code, "ERR_AUTH");
    let _ = ctx.dispatch("app_version", &json!({})).await.unwrap();
    ctx.shutdown().await;
}

#[tokio::test]
async fn share_manage_ops_are_catalogued_and_validated_before_network() {
    let ops = catalog();
    let find = |name: &str| ops.iter().find(|o| o.name == name).unwrap_or_else(|| panic!("缺少能力 {name}"));
    let create = find("create_share");
    assert_eq!(create.group, "share_manage");
    let req: Vec<&str> = create.params.iter().filter(|p| p.required).map(|p| p.name).collect();
    assert_eq!(req, vec!["itemIds", "expires", "password"]);
    let list = find("list_shares");
    assert_eq!(list.group, "share_manage");
    let names: Vec<&str> = list.params.iter().map(|p| p.name).collect();
    assert_eq!(names, vec!["qryType", "page", "pageSize"]);
    let revoke = find("revoke_shares");
    assert_eq!(revoke.group, "share_manage");
    assert_eq!(revoke.params.iter().filter(|p| p.required).map(|p| p.name).collect::<Vec<_>>(), vec!["linkIds"]);
    // 既有的外部分享链接解析能力必须保留。
    assert!(ops.iter().any(|o| o.name == "share_list"));
    assert!(ops.iter().any(|o| o.name == "share_download_url"));

    let ctx = AiContext::new(Some(test_dir("share-manage")));
    // 参数校验必须在访问网络/登录态之前失败，返回 ERR_PARAM（退出码 6 对应路径/参数错误由 CLI 层映射）。
    let cases: Vec<(&str, Value, &str)> = vec![
        ("create_share", json!({"itemIds": [], "expires": "7d", "password": "auto"}), "ERR_PARAM"),
        ("create_share", json!({"itemIds": ["co-1"], "expires": "30d", "password": "auto"}), "ERR_PARAM"),
        ("create_share", json!({"itemIds": ["co-1"], "expires": "7d", "password": "1234"}), "ERR_PARAM"),
        ("create_share", json!({"itemIds": ["co-1"], "expires": "7d"}), "ERR_PARAM"),
        ("list_shares", json!({"qryType": 9}), "ERR_PARAM"),
        ("list_shares", json!({"page": 0}), "ERR_PARAM"),
        ("list_shares", json!({"pageSize": 101}), "ERR_PARAM"),
        ("list_shares", json!({"page": -1}), "ERR_PARAM"),
        ("revoke_shares", json!({"linkIds": []}), "ERR_PARAM"),
        ("revoke_shares", json!({"linkIds": ["LID-1", "  "]}), "ERR_PARAM"),
    ];
    for (op, args, code) in cases {
        let err = ctx.dispatch(op, &args).await.expect_err(&format!("{op} {args} 应校验失败"));
        assert_eq!(err.code, code, "{op} {args} => {}", err.message);
        assert!(!err.message.contains("TEST"), "错误消息不能包含提取码");
    }
    ctx.shutdown().await;
}

#[tokio::test]
async fn mcp_handles_protocol_and_tools() {
    let ctx = Arc::new(AiContext::new(Some(test_dir("mcp"))));
    let init = handle_message(&ctx, r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#)
        .await.unwrap();
    let v: Value = serde_json::from_str(&init).unwrap();
    assert_eq!(v["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    assert_eq!(v["result"]["serverInfo"]["name"], "139pannext");
    assert!(handle_message(&ctx, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).await.is_none());

    let list = handle_message(&ctx, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#).await.unwrap();
    let v: Value = serde_json::from_str(&list).unwrap();
    assert_eq!(v["result"]["tools"].as_array().unwrap().len(), catalog().len());
    assert_eq!(v["result"]["tools"][0]["inputSchema"]["type"], "object");

    let call = handle_message(&ctx, r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_status","arguments":{}}}"#)
        .await.unwrap();
    let v: Value = serde_json::from_str(&call).unwrap();
    assert_eq!(v["result"]["isError"], false);
    let payload: Value = serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["loggedIn"], false);

    let failing = handle_message(&ctx, r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_quota","arguments":{}}}"#)
        .await.unwrap();
    let v: Value = serde_json::from_str(&failing).unwrap();
    assert_eq!(v["result"]["isError"], true);
    let payload: Value = serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["error"]["code"], "ERR_AUTH");

    let unknown_tool = handle_message(&ctx, r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"nope","arguments":{}}}"#)
        .await.unwrap();
    let v: Value = serde_json::from_str(&unknown_tool).unwrap();
    assert_eq!(v["error"]["code"], -32602);

    let bad_json = handle_message(&ctx, "{not-json").await.unwrap();
    let v: Value = serde_json::from_str(&bad_json).unwrap();
    assert_eq!(v["error"]["code"], -32700);

    let unknown_method = handle_message(&ctx, r#"{"jsonrpc":"2.0","id":6,"method":"foo/bar"}"#).await.unwrap();
    let v: Value = serde_json::from_str(&unknown_method).unwrap();
    assert_eq!(v["error"]["code"], -32601);

    let no_version = handle_message(&ctx, r#"{"id":7,"method":"ping"}"#).await.unwrap();
    let v: Value = serde_json::from_str(&no_version).unwrap();
    assert_eq!(v["error"]["code"], -32600);
    ctx.shutdown().await;
}

#[tokio::test]
async fn dispatch_partial_settings_and_download_wait_schema() {
    let ctx = AiContext::new(Some(test_dir("partial")));
    let before = ctx.dispatch("get_transfer_settings", &json!({})).await.unwrap();
    let updated = ctx.dispatch("set_transfer_settings", &json!({
        "settings": { "downloadConcurrency": 9 }
    })).await.unwrap();
    assert_eq!(updated["downloadConcurrency"], 9);
    assert_eq!(updated["uploadConcurrency"], before["uploadConcurrency"]);
    assert_eq!(updated["defaultDownloadDir"], before["defaultDownloadDir"]);
    for op in ["add_url_downloads", "add_cloud_downloads"] {
        let spec = catalog().iter().find(|s| s.name == op).unwrap();
        assert!(spec.params.iter().any(|p| p.name == "wait"));
        assert!(spec.params.iter().any(|p| p.name == "timeoutMs"));
    }
    ctx.shutdown().await;
}

#[test]
fn cli_binary_envelope_and_exit_code() {
    let exe = env!("CARGO_BIN_EXE_pannext-cli");
    let dir = test_dir("cli-bin");
    let out = Command::new(exe)
        .args(["--data-dir", dir.to_str().unwrap(), "get_status", "--compact"])
        .output().unwrap();
    assert!(out.status.success(), "stdout={} stderr={}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], true);
    assert_eq!(v["op"], "get_status");
    assert!(v.get("duration_ms").is_some());

    let out = Command::new(exe)
        .args(["--data-dir", dir.to_str().unwrap(), "get_quota", "--compact"])
        .output().unwrap();
    assert_eq!(out.status.code(), Some(4));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["code"], "ERR_AUTH");

    let out = Command::new(exe)
        .args(["--data-dir", dir.to_str().unwrap(), "bad_op", "--compact"])
        .output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["code"], "ERR_UNKNOWN_OP");
}

#[test]
fn mcp_binary_stdio_roundtrip() {
    let exe = env!("CARGO_BIN_EXE_pannext-mcp");
    let dir = test_dir("mcp-bin");
    let mut child = Command::new(exe)
        .args(["--data-dir", dir.to_str().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn().unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{}}}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"get_status","arguments":{{}}}}}}"#).unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "stderr={}", String::from_utf8_lossy(&output.stderr));
    let init: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
    let list: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), catalog().len());
    let call: Value = serde_json::from_str(lines[2]).unwrap();
    assert_eq!(call["result"]["isError"], false);
}
