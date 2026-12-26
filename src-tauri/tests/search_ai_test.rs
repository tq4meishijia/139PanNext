//! F05 AI CLI / MCP 契约与分发测试（独立成文件，避免与共享的 ai_native.rs 产生合并冲突）。

use std::sync::Arc;

use pannext_lib::ai::cli::{parse_cli, CliAction};
use pannext_lib::ai::mcp::handle_message;
use pannext_lib::ai::{catalog, AiContext};
use serde_json::{json, Value};

fn argv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn test_dir(tag: &str) -> std::path::PathBuf {
    let p = std::env::current_dir().unwrap().join(format!("search-ai-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

#[test]
fn catalog_exposes_search_files_contract() {
    let spec = catalog().iter().find(|s| s.name == "search_files").expect("目录缺少 search_files");
    assert_eq!(spec.group, "files");
    assert!(spec.read_only);
    assert!(spec.description.contains("全盘"));
    assert!(spec.description.contains("当前页"), "应如实说明筛选范围：{}", spec.description);
    assert!(!spec.description.to_lowercase().contains("sort"), "未实测的排序不可宣称支持");

    let schema = spec.input_schema();
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["additionalProperties"], false);
    assert_eq!(schema["required"], json!(["keyword"]));
    let props = schema["properties"].as_object().unwrap();
    assert_eq!(props.len(), 4, "参数应为 keyword/type/page/pageSize：{:?}", props.keys().collect::<Vec<_>>());
    assert_eq!(props["keyword"]["type"], "string");
    assert_eq!(props["type"]["type"], "string");
    assert_eq!(props["page"]["type"], "integer");
    assert_eq!(props["pageSize"]["type"], "integer");
    // 名字与顺序稳定（docs/AI_NATIVE.md 与 SKILL.md 依赖）
    let names: Vec<&str> = spec.params.iter().map(|p| p.name).collect();
    assert_eq!(names, vec!["keyword", "type", "page", "pageSize"]);

    // 既有能力未被破坏
    for existing in ["list_dir", "get_download_url", "add_cloud_downloads", "move_items", "get_status"] {
        assert!(catalog().iter().any(|s| s.name == existing), "缺少既有能力 {existing}");
    }
    assert!(catalog().len() >= 41);
}

#[test]
fn cli_parses_search_files_flags_and_json() {
    let opts = match parse_cli(&argv(&[
        "search_files", "--keyword", "年度报告", "--type", "folder", "--page", "2", "--pageSize", "20",
    ]))
    .unwrap()
    {
        CliAction::Run(o) => o,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(opts.op, "search_files");
    assert_eq!(opts.args["keyword"], json!("年度报告"));
    assert_eq!(opts.args["type"], json!("folder"));
    assert_eq!(opts.args["page"], json!(2), "integer 参数应被强转为数字");
    assert_eq!(opts.args["pageSize"], json!(20));

    let via_json = match parse_cli(&argv(&[
        "search_files", "--json", r#"{"keyword":"a \"b\"","page":3,"pageSize":100}"#,
    ]))
    .unwrap()
    {
        CliAction::Run(o) => o,
        other => panic!("unexpected: {other:?}"),
    };
    assert_eq!(via_json.args["keyword"], json!("a \"b\""));
    assert_eq!(via_json.args["page"], json!(3));

    // 必填校验
    let e = parse_cli(&argv(&["search_files"])).unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");
    // 未知参数
    let e = parse_cli(&argv(&["search_files", "--keyword", "x", "--sort", "time"])).unwrap_err();
    assert_eq!(e.code, "ERR_USAGE");
    // integer 参数类型校验（CLI 层统一报 ERR_USAGE）
    let e = parse_cli(&argv(&["search_files", "--keyword", "x", "--page", "abc"])).unwrap_err();
    assert_eq!(e.code, "ERR_USAGE");

    // 既有 CLI 行为不变
    assert!(matches!(parse_cli(&argv(&["ops"])).unwrap(), CliAction::Ops { .. }));
    assert!(matches!(parse_cli(&argv(&["list_dir", "--path", "/"])).unwrap(), CliAction::Run(_)));
}

#[tokio::test]
async fn ai_dispatch_validates_search_files_and_requires_login() {
    let dir = test_dir("dispatch");
    let ctx = AiContext::new(Some(dir.clone()));

    // 缺必填
    let e = ctx.dispatch("search_files", &json!({})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");
    assert_eq!(e.exit_code, 6);

    // 未知参数
    let e = ctx.dispatch("search_files", &json!({"keyword": "x", "sort": "time"})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");

    // 类型错误
    let e = ctx.dispatch("search_files", &json!({"keyword": 123})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");
    let e = ctx.dispatch("search_files", &json!({"keyword": "x", "page": "1"})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");

    // 关键词为空白：进入分发后在协议层被拒（网络前）
    let e = ctx.dispatch("search_files", &json!({"keyword": "   "})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");

    // 超长关键词
    let e = ctx.dispatch("search_files", &json!({"keyword": "字".repeat(101)})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");

    // 类型筛选白名单
    for bad in ["video", "all;drop", "image"] {
        let e = ctx.dispatch("search_files", &json!({"keyword": "x", "type": bad})).await.unwrap_err();
        assert_eq!(e.code, "ERR_PARAM", "type={bad} 应被拒绝");
    }

    // 分页越界在分发层被拒
    let e = ctx.dispatch("search_files", &json!({"keyword": "x", "page": 0})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");
    let e = ctx.dispatch("search_files", &json!({"keyword": "x", "page": 10001})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");
    let e = ctx.dispatch("search_files", &json!({"keyword": "x", "pageSize": 0})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");
    let e = ctx.dispatch("search_files", &json!({"keyword": "x", "pageSize": 101})).await.unwrap_err();
    assert_eq!(e.code, "ERR_PARAM");

    // 合法参数但未登录 → ERR_AUTH，退出码 4，无网络请求（不会真的访问 139 搜索域名）
    let e = ctx.dispatch("search_files", &json!({"keyword": "报告"})).await.unwrap_err();
    assert_eq!(e.code, "ERR_AUTH", "{}", e.message);
    assert_eq!(e.exit_code, 4);
    let e = ctx
        .dispatch("search_files", &json!({"keyword": "报告", "type": "folder", "page": 2, "pageSize": 20}))
        .await
        .unwrap_err();
    assert_eq!(e.code, "ERR_AUTH");

    // 既有 op 仍正常
    let status = ctx.dispatch("get_status", &json!({})).await.unwrap();
    assert_eq!(status["loggedIn"], false);
    ctx.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn mcp_lists_and_calls_search_files() {
    let dir = test_dir("mcp");
    let ctx = Arc::new(AiContext::new(Some(dir.clone())));

    let list = handle_message(&ctx, r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).await.unwrap();
    let v: Value = serde_json::from_str(&list).unwrap();
    let tools = v["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), catalog().len());
    let tool = tools.iter().find(|t| t["name"] == "search_files").expect("MCP tools/list 缺少 search_files");
    assert_eq!(tool["inputSchema"]["required"], json!(["keyword"]));
    assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    assert!(tool["inputSchema"]["properties"].get("pageSize").is_some());
    assert!(tool["description"].as_str().unwrap().contains("全盘"));

    // 合法参数、未登录 → isError 且 ERR_AUTH
    let call = handle_message(
        &ctx,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"search_files","arguments":{"keyword":"报告","type":"file","page":1,"pageSize":20}}}"#,
    )
    .await
    .unwrap();
    let v: Value = serde_json::from_str(&call).unwrap();
    assert_eq!(v["result"]["isError"], true);
    let payload: Value =
        serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["error"]["code"], "ERR_AUTH");

    // 缺 keyword → ERR_PARAM，不产生网络访问
    let bad = handle_message(
        &ctx,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_files","arguments":{"page":1}}}"#,
    )
    .await
    .unwrap();
    let v: Value = serde_json::from_str(&bad).unwrap();
    assert_eq!(v["result"]["isError"], true);
    let payload: Value =
        serde_json::from_str(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["error"]["code"], "ERR_PARAM");

    // 既有工具不受影响
    let ok = handle_message(
        &ctx,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"get_status","arguments":{}}}"#,
    )
    .await
    .unwrap();
    let v: Value = serde_json::from_str(&ok).unwrap();
    assert_eq!(v["result"]["isError"], false);
    ctx.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}
