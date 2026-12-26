//! 全盘关键词搜索协议封装（F05）。
//!
//! 搜索接口位于独立域名 `search-njs.yun.139.com`，与个人云路由主机不同；
//! 响应使用 `resultCode/count/total/rows` 而非通用信封的 `code/data`，
//! 因此不复用 `signed_post` + `parse_business_response`，但签名仍走同一套
//! `sign::full_signed_headers`，请求体序列化仍用 `sign::json_dumps`（二者必须一致，
//! 否则服务端验签失败）。
//!
//! 仅封装已实测能力：关键词 + `startNum/stopNum` 分页 + `conditions.type: 0`（不限）。
//! 类型筛选（folder/file）只在客户端对当前页结果过滤；服务端 `total/count` 为全类型
//! 计数，不伪造成全量筛选结果。时间/大小等排序筛选未实测，不发送任何服务端排序参数
//! （`sortInfos` 恒为空数组），也不宣称支持。
//!
//! `conditions.owner` 是账号手机号：只放进请求体，不写日志、不进错误信息/返回值；
//! 错误文本统一经过 [`scrub_sensitive`] 脱敏。

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::client::CmccClient;
use crate::protocol::sign::{full_signed_headers, json_dumps};
use crate::protocol::{ApiError, ApiErrorKind};

/// 已实测的搜索接口地址（独立搜索域名，非个人云路由主机）。
pub const SEARCH_URL: &str = "https://search-njs.yun.139.com/search/SearchFile";

/// 关键词最大字符数（按 Unicode 标量计数，中文每个字算 1）。
pub const KEYWORD_MAX_CHARS: usize = 100;
/// 每页最大数量（与实测 `startNum:1, stopNum:100` 对得上）。
pub const PAGE_SIZE_MAX: u32 = 100;
/// 每页默认数量。
pub const PAGE_SIZE_DEFAULT: u32 = 50;
/// 最大页码（避免 startNum/stopNum 溢出）。
pub const PAGE_MAX: u32 = 10_000;

/// 一条搜索结果（由服务端 `rows[]` 稳健映射而来）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchFileItem {
    /// 文件/目录 ID（`fileId`，缺省时回退 `id`/`coId`/`idPath` 末段）
    pub id: String,
    /// 文件名（`name`/`fileName`，缺省时取路径末段）
    pub name: String,
    /// 是否目录（`type == "2"` 或 category 为目录类）
    pub is_dir: bool,
    /// 服务端原始 `type`（字符串；目录为 `"2"`）
    #[serde(rename = "type")]
    pub file_type: String,
    /// 服务端 `category`
    pub category: String,
    /// 父目录 ID；可能是 `"root"` 而非 `"/"`
    pub parent_file_id: String,
    /// 展示/定位用名称路径
    pub name_path: String,
    /// ID 路径
    pub id_path: String,
    /// 大小（字节）；服务端缺省/非法时为 0
    pub size: u64,
    /// 更新时间原文（字段缺省时为空串）
    pub updated: String,
}

/// 一页搜索结果。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchFilesResult {
    pub keyword: String,
    pub page: u32,
    pub page_size: u32,
    pub start_num: u32,
    pub stop_num: u32,
    /// 结果总数：服务端 total（缺失回退 count），且不小于已返回条目数
    pub total: u64,
    /// 服务端原样 count（缺失时回落为当前页行数）
    pub count: u64,
    /// 是否还有下一页（依据服务端 total/count 与已返回行数；total 缺失时按整页判断）
    pub has_more: bool,
    /// 服务端是否返回了 total/count（false 时 total 仅按已见条目推算）
    pub total_exact: bool,
    /// 生效的类型筛选：all / folder / file
    pub type_filter: String,
    /// 当前页条目（按 type 筛选后）
    pub items: Vec<SearchFileItem>,
}

/// 客户端类型筛选（只作用于当前页返回结果）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchTypeFilter {
    All,
    Folder,
    File,
}

impl SearchTypeFilter {
    /// 解析 `type` 参数：`all`（默认）/`folder`/`file`，兼容数字 `0`/`2`/`1` 与 `dir`。
    pub fn parse(raw: Option<&str>) -> Result<Self, String> {
        match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            None | Some("") | Some("all") | Some("0") => Ok(Self::All),
            Some("folder") | Some("dir") | Some("directory") | Some("2") => Ok(Self::Folder),
            Some("file") | Some("1") => Ok(Self::File),
            Some(other) => Err(format!("不支持的类型筛选：{other}（可选 all / folder / file）")),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Folder => "folder",
            Self::File => "file",
        }
    }
}

/// 校验并规范化关键词：去首尾空白，空串拒绝，限制长度，拒绝控制字符。
/// 其他特殊字符（引号、反斜杠、通配符、emoji、中文等）原样保留——请求体是 JSON，
/// 由 `json_dumps` 正确转义，不拼接进 URL/查询串。
pub fn normalize_keyword(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("关键词不能为空".into());
    }
    if trimmed.chars().count() > KEYWORD_MAX_CHARS {
        return Err(format!("关键词过长（最多 {KEYWORD_MAX_CHARS} 个字符）"));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("关键词包含非法控制字符".into());
    }
    Ok(trimmed.to_string())
}

/// 规范化分页参数：page 默认 1，pageSize 默认 50；越界返回错误。
pub fn resolve_paging(page: Option<u32>, page_size: Option<u32>) -> Result<(u32, u32), String> {
    let p = page.unwrap_or(1);
    if p == 0 || p > PAGE_MAX {
        return Err(format!("page 需在 1..={PAGE_MAX} 之间"));
    }
    let s = page_size.unwrap_or(PAGE_SIZE_DEFAULT);
    if s == 0 || s > PAGE_SIZE_MAX {
        return Err(format!("pageSize 需在 1..={PAGE_SIZE_MAX} 之间"));
    }
    Ok((p, s))
}

/// `startNum/stopNum` 换算（1 基闭区间）：page=1 → 1..=pageSize，page=2 → pageSize+1..=2*pageSize。
pub fn search_window(page: u32, page_size: u32) -> (u32, u32) {
    let start = page
        .saturating_sub(1)
        .saturating_mul(page_size)
        .saturating_add(1);
    let stop = page.saturating_mul(page_size);
    (start, stop)
}

/// 构造已实测的 SearchFile 请求体（字段名与实测抓包一致）。
/// `keyword` 应经 [`normalize_keyword`]，`page/page_size` 应经 [`resolve_paging`]。
pub fn build_search_body(owner: &str, keyword: &str, page: u32, page_size: u32) -> Value {
    let (start_num, stop_num) = search_window(page, page_size);
    json!({
        "conditions": {
            "keyword": keyword,
            "type": 0,
            "owner": owner,
        },
        "showInfo": {
            "returnTotalCountFlag": true,
            "sortInfos": [],
            "startNum": start_num,
            "stopNum": stop_num,
        }
    })
}

/// 脱敏：手机号（owner/账号）与 Basic 凭据；错误文本与日志必须经过它。
pub fn scrub_sensitive(s: &str) -> String {
    let phone = regex::Regex::new(r"1[3-9]\d{9}").unwrap();
    let out = phone.replace_all(s, "1**********").to_string();
    let basic = regex::Regex::new(r"(?i)Basic\s+[A-Za-z0-9+/=]{8,}").unwrap();
    basic.replace_all(&out, "Basic ***").to_string()
}

fn code_is_success(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => matches!(s.trim(), "0" | "0000" | "S_OK" | "success" | "ok"),
        _ => false,
    }
}

fn error_message(obj: &Value) -> String {
    let inner = obj.get("data").filter(|d| d.is_object());
    for key in ["message", "desc", "msg", "resultMsg", "errorMsg"] {
        for src in [inner, Some(obj)].into_iter().flatten() {
            if let Some(s) = src.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                return scrub_sensitive(s);
            }
        }
    }
    String::new()
}

/// 解析搜索 HTTP 响应并校验业务码。
///
/// 兼容三种信封：`{resultCode, rows...}`、`{code:"0000", data:{resultCode, rows...}}`、
/// `{resultCode, data:{rows...}}`。`resultCode` 缺失时回退检查 `code`/`success`。
/// HTTP 非 200、业务码非成功、`success:false` 均返回 `ERR_API:全局搜索失败：…`（已脱敏）。
pub fn parse_search_response(status: u16, raw: &[u8]) -> Result<Value, ApiError> {
    let text = String::from_utf8_lossy(raw);
    let obj: Value = serde_json::from_str(&text).map_err(|_| {
        let safe = scrub_sensitive(&text.chars().take(160).collect::<String>());
        ApiError::business(format!("ERR_API:全局搜索失败：响应非 JSON (HTTP {status}): {safe}"))
    })?;
    if !obj.is_object() {
        return Err(ApiError::business(format!(
            "ERR_API:全局搜索失败：响应 JSON 结构异常 (HTTP {status})"
        )));
    }
    let inner = obj.get("data").filter(|d| d.is_object());
    let result_code = inner
        .and_then(|d| d.get("resultCode"))
        .filter(|v| !v.is_null())
        .or_else(|| obj.get("resultCode").filter(|v| !v.is_null()));
    let ok_code = match result_code {
        Some(v) => code_is_success(v),
        None => match obj.get("code") {
            Some(v) => code_is_success(v),
            None => true,
        },
    };
    let success_off = obj.get("success") == Some(&Value::Bool(false))
        || inner.map(|d| d.get("success") == Some(&Value::Bool(false))).unwrap_or(false);
    if status != 200 || !ok_code || success_off {
        let msg = error_message(&obj);
        let msg = if msg.is_empty() {
            let code_text = result_code.map(|v| v.to_string()).unwrap_or_default();
            format!("HTTP {status} / resultCode={code_text}")
        } else {
            msg
        };
        return Err(ApiError::business(format!("ERR_API:全局搜索失败：{msg}")));
    }
    Ok(obj)
}

fn to_u64(v: Option<&Value>) -> Option<u64> {
    match v {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| f.is_finite() && *f >= 0.0).map(|f| f.floor() as u64)),
        Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    }
}

fn to_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn pick<'a>(root: &'a Value, key: &str) -> Option<&'a Value> {
    root.get(key)
        .filter(|v| !v.is_null())
        .or_else(|| root.get("data").and_then(|d| d.get(key)).filter(|v| !v.is_null()))
}

fn pick_rows(root: &Value) -> Vec<Value> {
    for key in ["rows", "list", "items", "dataList", "records", "files"] {
        if let Some(arr) = pick(root, key).and_then(|v| v.as_array()) {
            return arr.clone();
        }
    }
    if let Some(arr) = root.get("data").and_then(|d| d.as_array()) {
        return arr.clone();
    }
    Vec::new()
}

fn path_basename(p: &str) -> String {
    p.replace('\\', "/")
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

fn first_text(row: &Value, keys: &[&str]) -> String {
    for k in keys {
        let t = to_text(row.get(*k));
        if !t.is_empty() {
            return t;
        }
    }
    String::new()
}

/// 把一行 `rows[]` 映射为 [`SearchFileItem`]；完全没有身份信息（无 id 且无名字/路径）的行返回 `None`。
///
/// 兼容点：`type` 可能是字符串 `"2"` 或数字 `2`；`parentFileId` 可能是 `"root"`、数字或 `"/"`；
/// 缺 `name` 时取 `namePath`/`idPath` 末段；缺 `size`/`updated` 时为 0 / 空串。
pub fn map_search_row(row: &Value) -> Option<SearchFileItem> {
    if !row.is_object() {
        return None;
    }
    let mut id = first_text(row, &["fileId", "file_id", "id", "coId", "contentId", "contentID"]);
    let mut name = first_text(row, &["name", "fileName", "filename", "file_name"]);
    let name_path = first_text(row, &["namePath", "filePath", "path"]);
    let id_path = first_text(row, &["idPath"]);
    if id.is_empty() {
        id = path_basename(&id_path);
    }
    if id.is_empty() {
        id = path_basename(&name_path);
    }
    if name.is_empty() {
        name = path_basename(&name_path);
    }
    if name.is_empty() {
        name = path_basename(&id_path);
    }
    if id.is_empty() && name.is_empty() {
        return None;
    }
    if name.is_empty() {
        name = id.clone();
    }
    if id.is_empty() {
        id = name.clone();
    }

    let raw_type = match row.get("type").or_else(|| row.get("fileType")) {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(s)) => s.trim().to_string(),
        _ => String::new(),
    };
    let category = first_text(row, &["category"]);
    let lower_type = raw_type.to_ascii_lowercase();
    let lower_cat = category.to_ascii_lowercase();
    let is_dir = lower_type == "2"
        || matches!(lower_type.as_str(), "folder" | "dir" | "directory" | "目录")
        || matches!(lower_cat.as_str(), "folder" | "dir" | "directory" | "目录")
        || row.get("isDir") == Some(&Value::Bool(true))
        || row.get("isDir") == Some(&Value::String("true".into()));

    let parent_file_id = first_text(row, &["parentFileId", "parentId", "parent_id", "pid", "pId"]);
    let size = to_u64(row.get("size").or_else(|| row.get("fileSize")).or_else(|| row.get("file_size"))).unwrap_or(0);
    let updated = first_text(row, &["updatedAt", "updateTime", "modifiedTime", "mtime", "updateDate"]);

    Some(SearchFileItem {
        id,
        name,
        is_dir,
        file_type: raw_type,
        category,
        parent_file_id,
        name_path,
        id_path,
        size,
        updated,
    })
}

/// 把响应 JSON 解析为 [`SearchFilesResult`]。
///
/// 稳健性约定：
/// - `total`/`count` 缺失、为 null、非数字或负数 → 该值视为不存在（不报错）；
/// - `total` 缺失时回退 `count`；两者都缺失时 `total = startNum - 1 + 本页行数`（`total_exact=false`）；
/// - `total` 小于已返回条目数（服务端计数异常）时，`total` 抬升到 `startNum - 1 + 本页行数`，
///   保证 UI 不会出现「共 1 项却展示 3 行」；
/// - 缺字段的行：可按 `idPath`/`namePath` 推导 id/名字；完全无身份信息的行丢弃；
/// - 类型筛选只过滤当前页 `items`，`total/count/has_more` 仍按服务端全类型结果计算。
pub fn parse_search_payload(
    root: &Value,
    keyword: &str,
    page: u32,
    page_size: u32,
    filter: SearchTypeFilter,
) -> SearchFilesResult {
    let rows = pick_rows(root);
    let reported_total = to_u64(pick(root, "total"));
    let reported_count = to_u64(pick(root, "count"));
    let (start_num, stop_num) = search_window(page, page_size);
    let mut items: Vec<SearchFileItem> = rows.iter().filter_map(map_search_row).collect();
    let rows_len = items.len() as u64;
    let seen_through = (start_num as u64 - 1).saturating_add(rows_len);
    let exact = reported_total.is_some() || reported_count.is_some();
    let reported = reported_total.or(reported_count);
    let total = reported.unwrap_or(seen_through).max(seen_through);
    let count = reported_count.unwrap_or(rows_len);
    let has_more = if rows_len == 0 {
        false
    } else if let Some(t) = reported {
        seen_through < t
    } else {
        rows_len >= page_size as u64
    };
    match filter {
        SearchTypeFilter::Folder => items.retain(|it| it.is_dir),
        SearchTypeFilter::File => items.retain(|it| !it.is_dir),
        SearchTypeFilter::All => {}
    }
    SearchFilesResult {
        keyword: keyword.to_string(),
        page,
        page_size,
        start_num,
        stop_num,
        total,
        count,
        has_more,
        total_exact: exact,
        type_filter: filter.as_str().to_string(),
        items,
    }
}

/// 构造带签名的搜索请求头：与通用 `signed_headers_for` 同一套签名头，但存储域固定用
/// `personal_new`（搜索索引属于个人云新版；即使用户当前浏览域是家庭/群组，也不改变验签域）。
pub fn signed_search_headers(client: &CmccClient, payload: &str) -> Vec<(String, String)> {
    let d = client.data.read();
    let mut h = full_signed_headers(&d.authorization, "personal_new", &d.client_type, payload);
    h.push(("Content-Type".into(), "application/json".into()));
    h.push(("Accept-Encoding".into(), "identity".into()));
    h
}

/// 对指定 URL 发起全盘搜索（生产传 [`SEARCH_URL`]；测试传本地 Mock 地址）。
///
/// 校验顺序：登录态 → 账号 → 关键词 → 类型 → 分页。校验失败不发起任何网络请求。
/// 5xx 与网络错误重试 2 次（共 3 次尝试）；业务码失败不重试。
pub async fn search_files_at(
    client: &CmccClient,
    url: &str,
    keyword: &str,
    type_filter: Option<&str>,
    page: Option<u32>,
    page_size: Option<u32>,
) -> Result<SearchFilesResult, ApiError> {
    let kw = normalize_keyword(keyword).map_err(|m| ApiError::business(format!("ERR_PARAM:{m}")))?;
    let filter =
        SearchTypeFilter::parse(type_filter).map_err(|m| ApiError::business(format!("ERR_PARAM:{m}")))?;
    let (page, page_size) =
        resolve_paging(page, page_size).map_err(|m| ApiError::business(format!("ERR_PARAM:{m}")))?;
    if !client.is_logged_in() {
        return Err(ApiError::new(ApiErrorKind::Auth, "当前未登录，请先登录后再搜索"));
    }
    let owner = client.account();
    if owner.trim().is_empty() {
        return Err(ApiError::new(ApiErrorKind::Auth, "当前账号信息缺失，无法搜索，请重新登录"));
    }

    let body = build_search_body(&owner, &kw, page, page_size);
    let payload = json_dumps(&body);
    let headers = signed_search_headers(client, &payload);
    let mut last_net_err = String::new();

    for attempt in 0..3u32 {
        let mut req = client
            .http
            .api
            .post(url)
            .timeout(Duration::from_secs(30))
            .body(payload.clone().into_bytes());
        for (k, v) in &headers {
            req = req.header(k, v);
        }
        match req.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let raw = resp.bytes().await.unwrap_or_default();
                if status >= 500 && attempt < 2 {
                    tokio::time::sleep(Duration::from_millis(300 * (attempt as u64 + 1))).await;
                    continue;
                }
                let value = parse_search_response(status, &raw)?;
                return Ok(parse_search_payload(&value, &kw, page, page_size, filter));
            }
            Err(e) => {
                last_net_err = if e.is_timeout() { "连接或响应超时".into() } else { "网络连接中断".into() };
                if attempt < 2 {
                    tokio::time::sleep(Duration::from_millis(300 * (attempt as u64 + 1))).await;
                    continue;
                }
            }
        }
    }
    Err(ApiError::new(
        ApiErrorKind::Network,
        format!("网络请求失败（已自动重试 2 次）：{last_net_err}"),
    ))
}

/// 生产入口：使用已实测的 [`SEARCH_URL`]。
pub async fn search_files(
    client: &CmccClient,
    keyword: &str,
    type_filter: Option<&str>,
    page: Option<u32>,
    page_size: Option<u32>,
) -> Result<SearchFilesResult, ApiError> {
    search_files_at(client, SEARCH_URL, keyword, type_filter, page, page_size).await
}
