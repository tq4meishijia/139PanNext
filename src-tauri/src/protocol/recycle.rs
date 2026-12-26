//! F01 回收站：服务端响应解析与任务状态归一化（纯函数，便于单测）。
//!
//! 证据边界（见 docs/功能可行性与实现评估.md F01）：
//! - 回收站列表、移入回收站、任务状态查询：真实账号实测结构。
//! - 还原 `/recyclebin/batchRestore`、清空 `/recyclebin/clear`：网页 JS 路由表确认端点，
//!   请求业务字段尚未真机实测（按同族 `fileIds` / 空体约定实现，服务端返回错误时如实上抛）。
//! - 永久删除：网页先 `file/batchDelete` 或任务动作，再轮询 `/hcy/task/get`；精确业务字段待实测。
//!
//! 解析一律“缺字段容错、有失败就报失败”，不得把未知当作成功。

use std::collections::HashSet;

use serde_json::Value;

use super::json_ext::{v_str};
use super::client::normalize_code;
use crate::protocol::now_ms;
use crate::types::{RecycleItem, RecycleListResult, RecycleTaskResult, TaskFailure};

/// 回收站列表默认/最大每页条数（实测抓包 pageSize:100）。
pub const RECYCLE_PAGE_SIZE: u32 = 100;
/// 每页条数上限，防止超大 pageSize 拖垮界面。
pub const RECYCLE_PAGE_SIZE_MAX: u32 = 100;
/// 异步任务轮询间隔（毫秒）。
pub const TASK_POLL_INTERVAL_MS: u64 = 500;
/// 还原 / 永久删除 / 清空任务轮询超时（秒）。
pub const TASK_TIMEOUT_SECS: u64 = 60;
/// `trash_one` 兼容路径的任务轮询超时（秒）；比批量操作短，避免批量删除时单任务长期卡住。
pub const TRASH_TASK_TIMEOUT_SECS: u64 = 30;
/// 失败明细最多保留条数（防止异常响应撑爆 IPC 结果）。
const MAX_FAILURES: usize = 50;

/// 把 `remainingTime` 归一化成“剩余天数（估算）”。
///
/// 实测响应只证实字段存在、未留证量纲，因此采用有注释的启发式：
/// - `<= 3650`：按“天数”直接使用（前端/网页常见写法 `remainingTime: 30`）；
/// - `(3650, 3650*86400]`：按“秒”向上取整为天；
/// - 更大：按“毫秒时间戳（到期时刻）”与当前时间差向上取整为天，已过期返回 0。
/// - 字符串取前导数字（"30天" → 30）；无法识别返回 `None`，界面只展示原始 `remainingTime`。
pub fn remaining_days_from(raw: Option<&Value>, now: i64) -> Option<i64> {
    let s = match raw {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.trim().to_string(),
        _ => return None,
    };
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    let n: i64 = digits.parse().ok()?;
    const MAX_PLAIN_DAYS: i64 = 3650;
    const TEN_YEARS_SECS: i64 = 3650 * 86_400;
    if n <= MAX_PLAIN_DAYS {
        return Some(n.max(0));
    }
    if n <= TEN_YEARS_SECS {
        return Some((n + 86_399) / 86_400);
    }
    let diff = n - now;
    if diff <= 0 {
        Some(0)
    } else {
        Some((diff + 86_399_999) / 86_400_000)
    }
}

/// 解析单条回收站记录。只要求 `fileId` 非空；其余字段缺失时用安全默认值。
/// 字段取舍：`fileId/name/type/size` 与文件列表同族；`trashedAt/trashedReason/remainingTime`
/// 为回收站列表实测字段。
pub fn parse_recycle_item(it: &Value, now: i64) -> Option<RecycleItem> {
    let id = v_str(it.get("fileId"));
    if id.trim().is_empty() {
        return None;
    }
    let raw_name = v_str(it.get("name"));
    let name = if raw_name.trim().is_empty() {
        "未命名".to_string()
    } else {
        raw_name
    };
    let remaining_raw = it.get("remainingTime").filter(|v| !v.is_null());
    let remaining_time = remaining_raw.map(|v| v_str(Some(v))).unwrap_or_default();
    Some(RecycleItem {
        id,
        name,
        size: super::json_ext::v_u64(it.get("size")),
        is_dir: v_str(it.get("type")) == "folder",
        trashed_at: v_str(it.get("trashedAt")),
        trashed_reason: v_str(it.get("trashedReason")),
        remaining_days: remaining_days_from(remaining_raw, now),
        remaining_time,
        parent_id: v_str(it.get("parentFileId")),
        trash_path: v_str(it.get("trashPath")),
    })
}

/// 解析回收站列表：`items[]` 逐项容错，`nextPageCursor` 缺失视为最后一页。
pub fn parse_recycle_list(d: &Value, now: i64) -> RecycleListResult {
    let mut items = Vec::new();
    if let Some(arr) = d.get("items").and_then(Value::as_array) {
        for it in arr {
            if let Some(item) = parse_recycle_item(it, now) {
                items.push(item);
            }
        }
    }
    let mut next = v_str(d.get("nextPageCursor"));
    if next.trim().is_empty() {
        next = d
            .get("pageInfo")
            .and_then(|p| p.get("nextPageCursor"))
            .map(|v| v_str(Some(v)))
            .unwrap_or_default();
    }
    RecycleListResult { items, next_cursor: next.trim().to_string() }
}

/// 归一化任务状态：只认明确的成功/失败/取消；其余（Running/Pending/未知）继续轮询到超时。
pub fn normalize_task_status(raw: &str) -> &'static str {
    let r = raw.trim().to_ascii_lowercase();
    match r.as_str() {
        "succeed" | "success" | "succeeded" | "completed" | "complete" | "done" | "finished" => "Succeed",
        "failed" | "fail" | "error" | "failure" | "partialfailed" | "partial_failed" => "Failed",
        "canceled" | "cancelled" | "cancel" => "Canceled",
        _ => "Running",
    }
}

/// 单条 `batchFileResults` 是否失败：`None` 表示该条无成功/失败标记，不计为失败。
fn entry_failed(e: &Value) -> Option<bool> {
    if let Some(b) = e.get("success").and_then(Value::as_bool) {
        return Some(!b);
    }
    if let Some(b) = e.get("isSuccess").and_then(Value::as_bool) {
        return Some(!b);
    }
    if let Some(c) = e.get("code").or_else(|| e.get("resultCode")) {
        let code = normalize_code(Some(c));
        let ok = code == "0000" || code == "0" || code == "S_OK";
        return Some(!ok);
    }
    if let Some(st) = e.get("status").and_then(Value::as_str) {
        let n = normalize_task_status(st);
        if n == "Succeed" {
            return Some(false);
        }
        if n == "Failed" || n == "Canceled" {
            return Some(true);
        }
    }
    // 既没有显式成功/失败标记，也没有成功/失败 code/status 时：
    // 若条目带有明确的错误字段（errorMsg/errorMessage/error），说明服务端按失败描述了该项。
    // 仅 `message`/`desc` 等中性文案不足以判失败（成功项也可能带说明），避免误报。
    if !entry_text(e, &["errorMsg", "errorMessage", "error"]).is_empty() {
        return Some(true);
    }
    None
}

fn entry_text(e: &Value, keys: &[&str]) -> String {
    for k in keys {
        let s = v_str(e.get(*k));
        if !s.trim().is_empty() {
            return s;
        }
    }
    String::new()
}

/// 从 `batchFileResults` 提取失败明细（部分失败）。缺失/非数组视为无明细。
pub fn parse_batch_failures(batch: Option<&Value>) -> Vec<TaskFailure> {
    let mut out = Vec::new();
    let Some(arr) = batch.and_then(Value::as_array) else {
        return out;
    };
    for (idx, e) in arr.iter().enumerate() {
        if entry_failed(e) != Some(true) {
            continue;
        }
        if out.len() >= MAX_FAILURES {
            break;
        }
        let path = entry_text(e, &["fileId", "id", "name", "fileName"]);
        let path = if path.is_empty() { format!("第 {} 项", idx + 1) } else { path };
        let mut reason = entry_text(e, &["message", "msg", "desc", "reason", "errorMsg", "error", "errorMessage"]);
        if reason.is_empty() {
            let code = v_str(e.get("code").or_else(|| e.get("resultCode")));
            reason = if code.is_empty() {
                "服务端未说明失败原因".to_string()
            } else {
                format!("服务端返回失败（code={code}）")
            };
        }
        out.push(TaskFailure { path, error: reason });
    }
    out
}

/// 解析后的任务状态（`/hcy/task/get` 的 `data`）。
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedTask {
    pub task_id: String,
    pub task_type: i64,
    /// 服务端原始状态文本（用于错误提示/超时提示）。
    pub raw_status: String,
    /// 归一化状态：`Succeed` / `Failed` / `Canceled` / `Running`。
    pub status: String,
    pub failures: Vec<TaskFailure>,
    /// `batchFileResults` 条目总数（无该字段时为 0，表示服务端未返回逐项结果）。
    pub batch_total: usize,
}

fn v_i64(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

/// 解析任务状态响应体。`status` 缺失（或为空）视为协议异常错误，避免把未知状态当成功。
pub fn parse_task_data(d: &Value, fallback_task_id: &str) -> Result<ParsedTask, String> {
    let mut raw_status = v_str(d.get("status"));
    if raw_status.trim().is_empty() {
        raw_status = v_str(d.get("taskStatus"));
    }
    if raw_status.trim().is_empty() {
        return Err("回收站任务状态响应缺少 status 字段".to_string());
    }
    let mut task_id = v_str(d.get("taskId"));
    if task_id.trim().is_empty() {
        task_id = fallback_task_id.to_string();
    }
    let batch = d.get("batchFileResults");
    let batch_total = batch.and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
    let failures = parse_batch_failures(batch);
    Ok(ParsedTask {
        task_id,
        task_type: v_i64(d.get("taskType")),
        status: normalize_task_status(&raw_status).to_string(),
        raw_status,
        failures,
        batch_total,
    })
}

/// 清洗批量操作的 id 列表：去空白、去重（保序）；为空返回 `ERR_PARAM` 文本错误。
pub fn normalize_ids(ids: &[String]) -> Result<Vec<String>, String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in ids {
        let t = id.trim();
        if t.is_empty() {
            continue;
        }
        if seen.insert(t.to_string()) {
            out.push(t.to_string());
        }
    }
    if out.is_empty() {
        return Err("ERR_PARAM:fileIds 不能为空（未选择任何项目）".to_string());
    }
    Ok(out)
}

/// 把终态任务转换为对外结果：仅 `Succeed` 返回 Ok；失败/取消一律错误并附带失败明细摘要。
pub fn task_outcome(task: ParsedTask, op_name: &str) -> Result<RecycleTaskResult, String> {
    if task.status == "Succeed" {
        return Ok(RecycleTaskResult {
            task_id: task.task_id,
            status: "Succeed".to_string(),
            task_type: task.task_type,
            failures: task.failures,
        });
    }
    let mut msg = format!(
        "ERR_API:{op_name}失败（taskId={}，服务端状态={}，taskType={}）",
        task.task_id, task.raw_status, task.task_type
    );
    if !task.failures.is_empty() {
        msg.push_str(&format!("；{} 项失败：{}", task.failures.len(), summarize_failures(&task.failures)));
    }
    Err(msg)
}

/// 失败明细摘要：最多列前 3 条，其余折叠为总数。
pub fn summarize_failures(failures: &[TaskFailure]) -> String {
    let mut s = failures
        .iter()
        .take(3)
        .map(|f| format!("{}：{}", f.path, f.error))
        .collect::<Vec<_>>()
        .join("；");
    if failures.len() > 3 {
        s.push_str(&format!("；…共 {} 项失败", failures.len()));
    }
    s
}

/// 组装 `parse_recycle_list` 需要的“当前时间”，单测可直接传固定时间。
pub fn parse_recycle_list_now(d: &Value) -> RecycleListResult {
    parse_recycle_list(d, now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn remaining_days_heuristic_covers_days_seconds_ms_and_garbage() {
        let now = 1_800_000_000_000i64;
        assert_eq!(remaining_days_from(Some(&json!(30)), now), Some(30));
        assert_eq!(remaining_days_from(Some(&json!("7天")), now), Some(7));
        assert_eq!(remaining_days_from(Some(&json!(0)), now), Some(0));
        // 2,592,000 秒 = 30 天
        assert_eq!(remaining_days_from(Some(&json!(2_592_000)), now), Some(30));
        // 到期毫秒时间戳：now + 3 天
        assert_eq!(remaining_days_from(Some(&json!(now + 3 * 86_400_000)), now), Some(3));
        // 已过期的时间戳 → 0
        assert_eq!(remaining_days_from(Some(&json!(now - 1)), now), Some(0));
        assert_eq!(remaining_days_from(Some(&json!("")), now), None);
        assert_eq!(remaining_days_from(Some(&json!("未知")), now), None);
        assert_eq!(remaining_days_from(None, now), None);
        assert_eq!(remaining_days_from(Some(&Value::Null), now), None);
    }

    #[test]
    fn item_parsing_is_tolerant_and_maps_evidence_fields() {
        let full = json!({
            "fileId": "f-1", "name": "报告.docx", "type": "file", "size": "2048",
            "trashedAt": 1735689600000i64, "trashedReason": 1, "remainingTime": 15,
            "parentFileId": "p-1"
        });
        let it = parse_recycle_item(&full, 1_800_000_000_000).expect("valid item");
        assert_eq!(it.id, "f-1");
        assert_eq!(it.name, "报告.docx");
        assert!(!it.is_dir);
        assert_eq!(it.size, 2048);
        assert_eq!(it.trashed_at, "1735689600000");
        assert_eq!(it.trashed_reason, "1");
        assert_eq!(it.remaining_days, Some(15));
        assert_eq!(it.remaining_time, "15");
        assert_eq!(it.parent_id, "p-1");

        // 目录 + 缺失所有可选字段
        let dir = json!({"fileId": "d-1", "type": "folder"});
        let it = parse_recycle_item(&dir, 0).expect("valid dir");
        assert!(it.is_dir);
        assert_eq!(it.name, "未命名");
        assert_eq!(it.size, 0);
        assert_eq!(it.trashed_at, "");
        assert_eq!(it.trashed_reason, "");
        assert_eq!(it.remaining_days, None);
        assert_eq!(it.remaining_time, "");
        assert_eq!(it.parent_id, "");

        // 缺 fileId 的脏记录被跳过
        assert!(parse_recycle_item(&json!({"name": "无 id", "type": "file"}), 0).is_none());
        assert!(parse_recycle_item(&json!({"fileId": "  "}), 0).is_none());
        assert!(parse_recycle_item(&json!("not-an-object"), 0).is_none());
    }

    #[test]
    fn list_parsing_supports_empty_pages_and_nested_cursor() {
        let empty = parse_recycle_list(&json!({}), 0);
        assert!(empty.items.is_empty());
        assert_eq!(empty.next_cursor, "");

        let page = parse_recycle_list(
            &json!({
                "items": [
                    {"fileId": "a", "name": "a.txt", "type": "file", "size": 1},
                    {"fileId": "", "name": "脏数据"},
                    {"fileId": "b", "name": "b", "type": "folder"}
                ],
                "nextPageCursor": "cursor-2"
            }),
            0,
        );
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[1].is_dir, true);
        assert_eq!(page.next_cursor, "cursor-2");

        // 游标在 pageInfo 里也容错读取
        let nested = parse_recycle_list(&json!({"items": [], "pageInfo": {"nextPageCursor": "c-3"}}), 0);
        assert_eq!(nested.next_cursor, "c-3");
        // 顶层为空字符串时回落 pageInfo
        let fallback = parse_recycle_list(
            &json!({"items": [], "nextPageCursor": "", "pageInfo": {"nextPageCursor": "c-4"}}),
            0,
        );
        assert_eq!(fallback.next_cursor, "c-4");
    }

    #[test]
    fn task_status_normalization_is_conservative() {
        for s in ["Succeed", "succeed", "SUCCESS", " completed "] {
            assert_eq!(normalize_task_status(s), "Succeed", "{s}");
        }
        for s in ["Failed", "FAIL", "error"] {
            assert_eq!(normalize_task_status(s), "Failed", "{s}");
        }
        for s in ["Canceled", "cancelled"] {
            assert_eq!(normalize_task_status(s), "Canceled", "{s}");
        }
        // 运行中与未知状态都继续轮询，不提前当作成功
        for s in ["Running", "Processing", "Pending", "INIT", "", "weird-state"] {
            assert_eq!(normalize_task_status(s), "Running", "{s}");
        }
    }

    #[test]
    fn task_without_status_is_protocol_error() {
        let err = parse_task_data(&json!({"taskId": "t-1"}), "t-1").unwrap_err();
        assert!(err.contains("status"), "{err}");
        let err = parse_task_data(&json!({"taskId": "t-1", "status": "  "}), "t-1").unwrap_err();
        assert!(err.contains("status"), "{err}");
    }

    #[test]
    fn task_parsing_reads_status_type_and_fallback_task_id() {
        let t = parse_task_data(&json!({"taskType": "3", "status": "Succeed"}), "t-fallback").unwrap();
        assert_eq!(t.task_id, "t-fallback");
        assert_eq!(t.task_type, 3);
        assert_eq!(t.status, "Succeed");
        assert_eq!(t.raw_status, "Succeed");
        assert!(t.failures.is_empty());
        assert_eq!(t.batch_total, 0);

        let t = parse_task_data(&json!({"taskId": "t-2", "taskStatus": "RUNNING", "taskType": 4}), "x").unwrap();
        assert_eq!(t.task_id, "t-2");
        assert_eq!(t.task_type, 4);
        assert_eq!(t.status, "Running");
    }

    #[test]
    fn batch_file_results_partial_failures_are_extracted() {
        let d = json!({
            "taskId": "t-3", "taskType": 4, "status": "Succeed",
            "batchFileResults": [
                {"fileId": "a", "success": true},
                {"fileId": "b", "success": false, "message": "文件不存在"},
                {"fileId": "c", "code": "0000"},
                {"fileId": "d", "code": "2001"},
                {"fileId": "e", "status": "SUCCEED"},
                {"fileId": "f", "status": "Failed", "desc": "无权限"},
                {"id": "g", "isSuccess": false},
                {"name": "h"},
                {"fileId": "i", "success": false}
            ]
        });
        let t = parse_task_data(&d, "x").unwrap();
        assert_eq!(t.batch_total, 9);
        assert_eq!(t.failures.len(), 5, "{:?}", t.failures);
        assert_eq!(t.failures[0].path, "b");
        assert_eq!(t.failures[0].error, "文件不存在");
        assert_eq!(t.failures[1].path, "d");
        assert!(t.failures[1].error.contains("code=2001"), "{:?}", t.failures[1]);
        assert_eq!(t.failures[2].path, "f");
        assert_eq!(t.failures[2].error, "无权限");
        assert_eq!(t.failures[3].path, "g");
        assert_eq!(t.failures[3].error, "服务端未说明失败原因");
        assert_eq!(t.failures[4].path, "i");
        // 成功的条目不出现在失败列表
        assert!(t.failures.iter().all(|f| f.path != "a" && f.path != "c" && f.path != "e" && f.path != "h"));
    }

    #[test]
    fn batch_failures_accept_resultcode_and_fallback_index() {
        let arr = json!([
            {"resultCode": "500"},
            {"fileId": "x", "resultCode": "0000"},
            {"fileId": "y", "errorMsg": "配额不足"}
        ]);
        let failures = parse_batch_failures(Some(&arr));
        assert_eq!(failures.len(), 2);
        assert_eq!(failures[0].path, "第 1 项");
        assert!(failures[0].error.contains("500"));
        assert_eq!(failures[1].path, "y");
        assert_eq!(failures[1].error, "配额不足");
        assert!(parse_batch_failures(None).is_empty());
        assert!(parse_batch_failures(Some(&json!("bad"))).is_empty());
    }

    #[test]
    fn normalize_ids_trims_dedups_and_rejects_empty() {
        let ids = vec![" a ".to_string(), "a".to_string(), "".to_string(), "  ".to_string(), "b".to_string()];
        assert_eq!(normalize_ids(&ids).unwrap(), vec!["a".to_string(), "b".to_string()]);
        let err = normalize_ids(&["  ".to_string()]).unwrap_err();
        assert!(err.starts_with("ERR_PARAM:"), "{err}");
        assert!(normalize_ids(&[]).unwrap_err().starts_with("ERR_PARAM:"));
    }

    #[test]
    fn task_outcome_only_ok_on_succeed_and_surfaces_failures() {
        let mut task = ParsedTask {
            task_id: "t-1".into(), task_type: 4, raw_status: "Succeed".into(),
            status: "Succeed".into(), failures: vec![], batch_total: 2,
        };
        let ok = task_outcome(task.clone(), "还原").unwrap();
        assert_eq!(ok.status, "Succeed");
        assert!(ok.failures.is_empty());

        // 整体成功但带部分失败 → 仍返回结果并携带失败明细
        task.failures = vec![TaskFailure { path: "b".into(), error: "文件不存在".into() }];
        let partial = task_outcome(task, "还原").unwrap();
        assert_eq!(partial.status, "Succeed");
        assert_eq!(partial.failures.len(), 1);

        // Failed → 错误，带明细
        let failed = ParsedTask {
            task_id: "t-2".into(), task_type: 3, raw_status: "Failed".into(), status: "Failed".into(),
            failures: vec![TaskFailure { path: "c".into(), error: "不允许".into() }], batch_total: 1,
        };
        let err = task_outcome(failed, "永久删除").unwrap_err();
        assert!(err.starts_with("ERR_API:"), "{err}");
        assert!(err.contains("永久删除失败"), "{err}");
        assert!(err.contains("t-2"), "{err}");
        assert!(err.contains("c：不允许"), "{err}");

        // Failed 无明细
        let bare = ParsedTask {
            task_id: "t-3".into(), task_type: 203, raw_status: "Failed".into(), status: "Failed".into(),
            failures: vec![], batch_total: 0,
        };
        let err = task_outcome(bare, "清空回收站").unwrap_err();
        assert!(err.contains("清空回收站失败"), "{err}");

        // Canceled 也不是成功
        let canceled = ParsedTask {
            task_id: "t-4".into(), task_type: 4, raw_status: "Canceled".into(), status: "Canceled".into(),
            failures: vec![], batch_total: 0,
        };
        assert!(task_outcome(canceled, "还原").is_err());
    }

    #[test]
    fn summarize_failures_folds_beyond_three() {
        let mk = |i: usize| TaskFailure { path: format!("p{i}"), error: "e".into() };
        let list: Vec<_> = (0..5).map(mk).collect();
        let s = summarize_failures(&list);
        assert!(s.contains("p0：e"), "{s}");
        assert!(s.contains("p2：e"), "{s}");
        assert!(!s.contains("p3"), "{s}");
        assert!(s.contains("…共 5 项失败"), "{s}");
        assert_eq!(summarize_failures(&list[..1]), "p0：e");
    }

    #[test]
    fn parse_batch_failures_caps_runaway_detail() {
        let arr: Vec<Value> = (0..(MAX_FAILURES + 10)).map(|i| json!({"fileId": format!("f{i}"), "success": false})).collect();
        let failures = parse_batch_failures(Some(&Value::Array(arr)));
        assert_eq!(failures.len(), MAX_FAILURES);
    }
}
