//! 我的分享管理（第一阶段实测闭环）：创建分享、列出我发出/我收到的分享、取消分享。
//!
//! 所有请求字段、枚举与响应解析均取自中国移动云盘官方网页静态 JS（分享管理页与创建分享
//! 对话框）以及主仓库功能评估报告 F06 的实测结论；未直接真机验证的细节在文档中标注。
//! 注意：本模块任何函数都不打印链接、提取码或响应体，错误消息只包含服务端业务描述。
//!
//! 他人分享的“转存到我的云盘”目前只有网页端 `createOuterLinkBatchOprTask` 线索，缺少
//! 请求体/目标目录/轮询/结果结构的充分证据，因此不在本模块实现（见 F06 报告）。

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::client::CmccClient;
use super::{ApiError, YUN_BASE_URL};

/// 创建分享：加密 POST，基址为 `SHARE_BASE_URL`（或测试时的 `share_session.mock_share_base_url`）。
pub const CREATE_PATH: &str = "/richlifeApp/devapp/IOutLink/getOutLink";
/// 我的分享列表（qryType=1 我发出的 / 2 我收到的）。
pub const LIST_PATHNAME: &str =
    "/orchestration/personalCloud-rebuild/outlink/v1.0/getOutLinkList";
/// 取消分享。
pub const DEL_PATHNAME: &str =
    "/orchestration/personalCloud-rebuild/outlink/v1.0/delOutLink";

pub const MAX_SHARE_ITEMS: usize = 50;
pub const MAX_REVOKE_LINKS: usize = 50;
pub const DEFAULT_PAGE_SIZE: u32 = 100;
pub const MAX_PAGE_SIZE: u32 = 100;

fn param_err(msg: &str) -> ApiError {
    ApiError::business(format!("ERR_PARAM:{msg}"))
}

fn require_login(client: &CmccClient, op: &str) -> Result<(), ApiError> {
    if client.is_logged_in() {
        Ok(())
    } else {
        Err(ApiError::new(
            super::ApiErrorKind::Auth,
            format!("{op}需要先登录"),
        ))
    }
}

// ---------------------------------------------------------------------------
// 创建分享
// ---------------------------------------------------------------------------

/// 创建分享的输入。`expires` 仅支持网页端实测枚举：`permanent` / `7d` / `1d`；
/// `password` 仅支持 `auto`（需要提取码，由服务端生成）与 `none`（无需提取码）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreateShareInput {
    pub item_ids: Vec<String>,
    pub expires: String,
    pub password: String,
    #[serde(default)]
    pub name: String,
}

/// `getOutLink` 成功结果（`data.getOutLinkResSet[0]`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CreatedShare {
    pub link_id: String,
    pub link_url: String,
    pub passwd: String,
    pub obj_id: String,
    #[serde(default)]
    pub auto_fill_passwd_link: String,
}

/// 去空白、去重、非空且不超过 50 项。返回规范化后的 ID 列表。
pub fn normalize_item_ids(raw: &[String]) -> Result<Vec<String>, ApiError> {
    let mut out: Vec<String> = Vec::new();
    for s in raw {
        let t = s.trim();
        if t.is_empty() {
            return Err(param_err("要分享的文件或文件夹 ID 不能为空"));
        }
        if !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    if out.is_empty() {
        return Err(param_err("请至少选择一个要分享的文件或文件夹"));
    }
    if out.len() > MAX_SHARE_ITEMS {
        return Err(param_err(&format!(
            "一次最多分享 {MAX_SHARE_ITEMS} 个文件或文件夹"
        )));
    }
    Ok(out)
}

/// 网页端有效期枚举 `e`：1 长期、2 七天、3 一天 → 请求 `period`（长期省略该字段）。
pub fn period_for(expires: &str) -> Result<Option<i64>, ApiError> {
    match expires.trim() {
        "permanent" => Ok(None),
        "7d" => Ok(Some(7)),
        "1d" => Ok(Some(1)),
        other => Err(param_err(&format!(
            "不支持的有效期选项：{other}（仅支持 permanent、7d、1d）"
        ))),
    }
}

/// `password=auto` → encrypt=1（服务端生成提取码并自动填充）；`none` → encrypt=0。
pub fn needs_code(password: &str) -> Result<bool, ApiError> {
    match password.trim() {
        "auto" => Ok(true),
        "none" => Ok(false),
        other => Err(param_err(&format!(
            "不支持的提取码选项：{other}（仅支持 auto、none）"
        ))),
    }
}

/// 构造 `getOutLink` 请求体。字段与网页创建分享对话框一致：
/// `linkType=0`、`subLinkType=0`、`pubType=1`（公开链接）、`periodUnit=1`、
/// 文件/文件夹 ID 全部放进 `coIDLst.item`，`caIDLst.item` 为空。
pub fn build_create_body(
    input: &CreateShareInput,
    account: &str,
    user_domain_id: &str,
) -> Result<Value, ApiError> {
    let ids = normalize_item_ids(&input.item_ids)?;
    let period = period_for(&input.expires)?;
    let encrypt = needs_code(&input.password)?;
    let name = {
        let t = input.name.trim();
        if t.is_empty() {
            "分享文件".to_string()
        } else {
            t.to_string()
        }
    };
    let mut req = json!({
        "linkType": 0,
        "subLinkType": 0,
        "encrypt": if encrypt { 1 } else { 0 },
        "coIDLst": { "item": ids },
        "caIDLst": { "item": [] },
        "pubType": 1,
        "dedicatedName": name,
        "periodUnit": 1,
        "viewerLst": {},
        "userDomainId": user_domain_id,
        "extInfo": { "isWatermark": 0, "shareChannel": "3001" },
        "passwdAutoFill": if encrypt { 1 } else { 0 },
        "commonAccountInfo": { "account": account, "accountType": 1 }
    });
    if let Some(p) = period {
        req["period"] = json!(p);
    }
    Ok(json!({ "getOutLinkReq": req }))
}

/// 解析创建分享响应。只接受 `data.getOutLinkResSet[0]` 同时包含 `linkID` 与 `linkUrl` 的结果。
pub fn parse_created_share(resp: &Value) -> Result<CreatedShare, ApiError> {
    let data = resp
        .get("data")
        .filter(|v| !v.is_null())
        .ok_or_else(|| ApiError::business("ERR_API:创建分享响应缺少 data"))?;
    let set = data
        .get("getOutLinkResSet")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::business("ERR_API:创建分享响应缺少 getOutLinkResSet"))?;
    let first = set
        .first()
        .filter(|v| v.is_object())
        .ok_or_else(|| ApiError::business("ERR_API:创建分享响应没有返回分享结果"))?;
    let link_id = v_str(first.get("linkID"));
    let link_url = v_str(first.get("linkUrl"));
    if link_id.is_empty() || link_url.is_empty() {
        return Err(ApiError::business(
            "ERR_API:创建分享响应缺少分享链接标识",
        ));
    }
    Ok(CreatedShare {
        link_id,
        link_url,
        passwd: v_str(first.get("passwd")),
        obj_id: v_str(first.get("objID")),
        auto_fill_passwd_link: v_str(first.get("autoFillPasswdLink")),
    })
}

pub async fn create_share(
    client: &CmccClient,
    input: &CreateShareInput,
) -> Result<CreatedShare, ApiError> {
    let body = build_create_body(input, &client.account(), &client.user_domain_id())?;
    require_login(client, "创建分享")?;
    client.need_personal_new("创建分享")?;
    let resp = client.share_post(CREATE_PATH, body).await?;
    parse_created_share(&resp)
}

// ---------------------------------------------------------------------------
// 我的分享列表
// ---------------------------------------------------------------------------

/// `getOutLinkList` 归一化后的条目。仅包含页面展示与复制所需的字段。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ShareLink {
    pub link_id: String,
    pub url: String,
    pub passwd: String,
    /// 1 = 需要提取码（网页端还要求 pubType != 2 才随分享文案展示提取码）。
    pub encrypt: i64,
    /// 1 = 公开链接；2 = 仅好友/私密。
    pub pub_type: i64,
    pub name: String,
    /// 2 = 文件夹；3 = 批量文件（其余按网页端默认值处理）。
    pub obj_type: i64,
    /// 已按网页端规则脱敏（`+8613800138000` → `138****8000`）。
    pub owner: String,
    /// 毫秒时间戳；0 表示无（永久有效/服务端未返回）。
    pub create_time: i64,
    pub expire_time: i64,
    pub is_invalid: bool,
    /// `active` | `expired`（服务端失效标记或 expireTime 已到均视为 expired）。
    pub status: String,
    pub dl_times: u64,
    pub sv_times: u64,
    pub brw_times: u64,
    #[serde(default)]
    pub thumb: String,
}

impl ShareLink {
    pub fn is_expired(&self) -> bool {
        self.status == "expired"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SharePage {
    pub qry_type: i64,
    pub page: u32,
    pub page_size: u32,
    pub total: u64,
    pub has_more: bool,
    pub items: Vec<ShareLink>,
}

pub fn build_list_body(qry_type: i64, page: u32, page_size: u32) -> Result<Value, ApiError> {
    if qry_type != 1 && qry_type != 2 {
        return Err(param_err("qryType 仅支持 1（我发出的）或 2（我收到的）"));
    }
    if page == 0 {
        return Err(param_err("page 从 1 开始"));
    }
    if page_size == 0 || page_size > MAX_PAGE_SIZE {
        return Err(param_err(&format!(
            "pageSize 需在 1..={MAX_PAGE_SIZE} 之间"
        )));
    }
    let start = (page as u64 - 1) * page_size as u64 + 1;
    let end = start + page_size as u64 - 1;
    Ok(json!({
        "getOutLinkLstReq": {
            "needSetAccount": true,
            "srt": 1,
            "srtDr": 0,
            "bNum": start,
            "eNum": end,
            "qryType": qry_type
        }
    }))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 秒级时间戳兼容为毫秒；0 原样保留。
fn normalize_ts(v: i64) -> i64 {
    if v > 0 && v < 10_000_000_000 {
        v * 1000
    } else {
        v
    }
}

/// 网页端对 `owner` 的脱敏规则：去掉 `+86` 前缀，11 位手机号中间 4 位替换为 `****`。
pub fn mask_owner(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    let s = s.strip_prefix("+86").unwrap_or(s);
    let digits = s.chars().all(|c| c.is_ascii_digit());
    if digits && s.len() == 11 {
        format!("{}****{}", &s[..3], &s[7..])
    } else {
        s.to_string()
    }
}

fn v_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn v_i64(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn v_u64(v: Option<&Value>) -> Option<u64> {
    v_i64(v).and_then(|n| if n >= 0 { Some(n as u64) } else { None })
}

fn flag(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().map(|x| x != 0).unwrap_or(false),
        Some(Value::String(s)) => matches!(s.trim(), "1" | "true" | "TRUE" | "True"),
        _ => false,
    }
}

fn first_str(obj: &Map<String, Value>, keys: &[&str]) -> String {
    for k in keys {
        let s = v_str(obj.get(*k));
        if !s.trim().is_empty() {
            return s;
        }
    }
    String::new()
}

fn first_i64(obj: &Map<String, Value>, keys: &[&str]) -> Option<i64> {
    for k in keys {
        if let Some(n) = v_i64(obj.get(*k)) {
            return Some(n);
        }
    }
    None
}

fn first_flag(obj: &Map<String, Value>, keys: &[&str]) -> bool {
    keys.iter().any(|k| flag(obj.get(*k)))
}

fn parse_share_link(v: &Value, now_ms: i64) -> Option<ShareLink> {
    let obj = v.as_object()?;
    let link_id = first_str(obj, &["linkID", "linkId", "link_id"]);
    if link_id.is_empty() {
        return None;
    }
    let url = first_str(obj, &["url", "linkUrl", "linkURL"]);
    let passwd = first_str(obj, &["passwd", "password"]);
    let encrypt = first_i64(obj, &["encrypt"]).unwrap_or(0);
    let pub_type = first_i64(obj, &["pubType"]).unwrap_or(1);
    let create_time = normalize_ts(first_i64(obj, &["ctTime", "createTime", "ctime"]).unwrap_or(0));
    let expire_time = normalize_ts(first_i64(obj, &["expireTime", "expire_time"]).unwrap_or(0));
    let invalid_flag = first_flag(obj, &["isOutLinkInvalid", "isInvalid"]);
    let expired_by_time = expire_time > 0 && now_ms >= expire_time;
    let is_invalid = invalid_flag || expired_by_time;
    Some(ShareLink {
        link_id,
        url,
        passwd,
        encrypt,
        pub_type,
        name: first_str(obj, &["lkName", "name", "dedicatedName", "coName"]),
        obj_type: first_i64(obj, &["objType"]).unwrap_or(0),
        owner: mask_owner(&first_str(obj, &["owner", "account"])),
        create_time,
        expire_time,
        is_invalid,
        status: if is_invalid { "expired".into() } else { "active".into() },
        dl_times: v_u64(obj.get("dlTimes")).unwrap_or(0),
        sv_times: v_u64(obj.get("svTimes")).unwrap_or(0),
        brw_times: v_u64(obj.get("brwTimes")).unwrap_or(0),
        thumb: first_str(obj, &["smallThumbnail", "thumb"]),
    })
}

/// 解析 `getOutLinkList` 完整响应。`data` 为空（null/缺失）按空列表处理；
/// `data` 存在但缺少 `getOutLinkLstRes` 视为响应结构异常（不假装空列表）。
pub fn parse_share_page(
    resp: &Value,
    qry_type: i64,
    page: u32,
    page_size: u32,
    now_ms: i64,
) -> Result<SharePage, ApiError> {
    let offset = (page as u64 - 1) * page_size as u64;
    let empty = |offset: u64| SharePage {
        qry_type,
        page,
        page_size,
        total: offset,
        has_more: false,
        items: Vec::new(),
    };
    let data = match resp.get("data").filter(|v| !v.is_null()) {
        Some(d) => d,
        None => return Ok(empty(offset)),
    };
    let res = data
        .get("getOutLinkLstRes")
        .ok_or_else(|| ApiError::business("ERR_API:分享列表响应缺少 getOutLinkLstRes"))?;
    let arr = res
        .get("outLinks")
        .or_else(|| res.get("outLinkLst"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let items: Vec<ShareLink> = arr
        .iter()
        .filter_map(|v| parse_share_link(v, now_ms))
        .collect();
    let minimum = offset + items.len() as u64;
    let count = v_u64(res.get("count"));
    let (total, has_more) = match count {
        Some(c) => {
            let t = c.max(minimum);
            (t, minimum < t)
        }
        None => (minimum, items.len() == page_size as usize),
    };
    Ok(SharePage {
        qry_type,
        page,
        page_size,
        total,
        has_more,
        items,
    })
}

pub async fn list_shares(
    client: &CmccClient,
    qry_type: i64,
    page: u32,
    page_size: u32,
) -> Result<SharePage, ApiError> {
    list_shares_at(client, YUN_BASE_URL, qry_type, page, page_size).await
}

/// 与 `list_shares` 相同，但可指定基址（仅供本地 Mock 测试）。
pub async fn list_shares_at(
    client: &CmccClient,
    base: &str,
    qry_type: i64,
    page: u32,
    page_size: u32,
) -> Result<SharePage, ApiError> {
    let body = build_list_body(qry_type, page, page_size)?;
    require_login(client, "查看分享列表")?;
    let url = format!("{}{}", base.trim_end_matches('/'), LIST_PATHNAME);
    let resp = client.signed_post(&url, Some(body), "获取分享列表", 30).await?;
    parse_share_page(&resp, qry_type, page, page_size, now_ms())
}

// ---------------------------------------------------------------------------
// 取消分享
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RevokeFailure {
    pub link_id: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RevokeSharesResult {
    pub total: usize,
    pub succeeded: usize,
    pub failed: Vec<RevokeFailure>,
    pub all_succeeded: bool,
}

/// 去空白、去重、非空且不超过 50 个 linkID。
pub fn normalize_link_ids(raw: &[String]) -> Result<Vec<String>, ApiError> {
    let mut out: Vec<String> = Vec::new();
    for s in raw {
        let t = s.trim();
        if t.is_empty() {
            return Err(param_err("要取消的分享 ID 不能为空"));
        }
        if !out.iter().any(|x| x == t) {
            out.push(t.to_string());
        }
    }
    if out.is_empty() {
        return Err(param_err("请至少选择一条要取消的分享"));
    }
    if out.len() > MAX_REVOKE_LINKS {
        return Err(param_err(&format!(
            "一次最多取消 {MAX_REVOKE_LINKS} 条分享"
        )));
    }
    Ok(out)
}

pub fn build_del_body(link_ids: &[String]) -> Result<Value, ApiError> {
    let ids = normalize_link_ids(link_ids)?;
    Ok(json!({ "delOutLinkReq": { "linkIDs": ids } }))
}

fn del_url(base: &str) -> String {
    format!("{}{}", base.trim_end_matches('/'), DEL_PATHNAME)
}

/// 取消单条分享（真实调用 `delOutLink`，body `{"delOutLinkReq":{"linkIDs":[id]}}`）。
pub async fn revoke_share_at(
    client: &CmccClient,
    base: &str,
    link_id: &str,
) -> Result<(), ApiError> {
    let link_id = link_id.trim();
    if link_id.is_empty() {
        return Err(param_err("要取消的分享 ID 不能为空"));
    }
    let resp = client
        .signed_post(
            &del_url(base),
            Some(json!({ "delOutLinkReq": { "linkIDs": [link_id] } })),
            "取消分享",
            30,
        )
        .await?;
    if resp.get("data") == Some(&Value::Bool(false)) {
        return Err(ApiError::business("ERR_API:取消分享失败：服务端返回未成功"));
    }
    Ok(())
}

pub async fn revoke_share(client: &CmccClient, link_id: &str) -> Result<(), ApiError> {
    require_login(client, "取消分享")?;
    revoke_share_at(client, YUN_BASE_URL, link_id).await
}

/// 批量取消分享：逐个调用 `delOutLink`（每次仅含一个 linkID），逐项收集成败，
/// 因此部分失败可如实反馈，不会把整批谎报为成功。空/超限等参数问题整体报错。
pub async fn revoke_shares(
    client: &CmccClient,
    link_ids: &[String],
) -> Result<RevokeSharesResult, ApiError> {
    revoke_shares_at(client, YUN_BASE_URL, link_ids).await
}

/// 与 `revoke_shares` 相同，但可指定基址（仅供本地 Mock 测试）。
pub async fn revoke_shares_at(
    client: &CmccClient,
    base: &str,
    link_ids: &[String],
) -> Result<RevokeSharesResult, ApiError> {
    let ids = normalize_link_ids(link_ids)?;
    require_login(client, "取消分享")?;
    let mut succeeded = 0usize;
    let mut failed: Vec<RevokeFailure> = Vec::new();
    for id in &ids {
        match revoke_share_at(client, base, id).await {
            Ok(()) => succeeded += 1,
            Err(e) => failed.push(RevokeFailure {
                link_id: id.clone(),
                error: super::to_ipc_err(e),
            }),
        }
    }
    Ok(RevokeSharesResult {
        total: ids.len(),
        succeeded,
        all_succeeded: failed.is_empty(),
        failed,
    })
}

// ---------------------------------------------------------------------------
// 请求/解析单元测试（不联网、不落真实链接或提取码）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn input(expires: &str, password: &str) -> CreateShareInput {
        CreateShareInput {
            item_ids: vec!["co-1".into(), " co-2 ".into(), "co-1".into()],
            expires: expires.into(),
            password: password.into(),
            name: "测试分享".into(),
        }
    }

    #[test]
    fn create_body_matches_verified_web_contract() {
        let body = build_create_body(&input("7d", "auto"), "acct", "dom").unwrap();
        let req = &body["getOutLinkReq"];
        assert_eq!(req["linkType"], 0);
        assert_eq!(req["subLinkType"], 0);
        assert_eq!(req["encrypt"], 1);
        assert_eq!(req["passwdAutoFill"], 1);
        assert_eq!(req["pubType"], 1);
        assert_eq!(req["period"], 7);
        assert_eq!(req["periodUnit"], 1);
        assert_eq!(req["dedicatedName"], "测试分享");
        assert_eq!(req["coIDLst"]["item"], json!(["co-1", "co-2"]));
        assert_eq!(req["caIDLst"]["item"], json!([]));
        assert_eq!(req["viewerLst"], json!({}));
        assert_eq!(req["userDomainId"], "dom");
        assert_eq!(req["extInfo"]["isWatermark"], 0);
        assert_eq!(req["extInfo"]["shareChannel"], "3001");
        assert_eq!(req["commonAccountInfo"]["account"], "acct");
        assert_eq!(req["commonAccountInfo"]["accountType"], 1);

        let one_day = build_create_body(&input("1d", "none"), "acct", "dom").unwrap();
        assert_eq!(one_day["getOutLinkReq"]["period"], 1);
        assert_eq!(one_day["getOutLinkReq"]["encrypt"], 0);
        assert_eq!(one_day["getOutLinkReq"]["passwdAutoFill"], 0);

        let forever = build_create_body(&input("permanent", "auto"), "acct", "dom").unwrap();
        assert!(forever["getOutLinkReq"].get("period").is_none(), "长期分享省略 period");
    }

    #[test]
    fn create_validation_rejects_bad_inputs() {
        let bad_exp = build_create_body(&input("30d", "auto"), "a", "d").unwrap_err();
        assert!(bad_exp.message.starts_with("ERR_PARAM:"), "{}", bad_exp.message);
        let bad_pw = build_create_body(&input("7d", "manual"), "a", "d").unwrap_err();
        assert!(bad_pw.message.starts_with("ERR_PARAM:"), "{}", bad_pw.message);

        let mut empty = input("7d", "auto");
        empty.item_ids = vec!["  ".into()];
        let e = build_create_body(&empty, "a", "d").unwrap_err();
        assert!(e.message.starts_with("ERR_PARAM:"));

        let mut too_many = input("7d", "auto");
        too_many.item_ids = (0..51).map(|i| format!("id-{i}")).collect();
        let e = build_create_body(&too_many, "a", "d").unwrap_err();
        assert!(e.message.contains("50"), "{}", e.message);

        let mut no_name = input("7d", "auto");
        no_name.name = "   ".into();
        let b = build_create_body(&no_name, "a", "d").unwrap();
        assert_eq!(b["getOutLinkReq"]["dedicatedName"], "分享文件");
    }

    #[test]
    fn parse_created_share_reads_result_set() {
        let resp = json!({
            "code": "0",
            "success": true,
            "data": {
                "getOutLinkResSet": [{
                    "linkID": "LID-TEST",
                    "linkUrl": "https://example.invalid/s/LID-TEST",
                    "passwd": "test",
                    "objID": "OBJ-1",
                    "autoFillPasswdLink": "https://example.invalid/auto/OBJ-1"
                }]
            }
        });
        let out = parse_created_share(&resp).unwrap();
        assert_eq!(out.link_id, "LID-TEST");
        assert_eq!(out.link_url, "https://example.invalid/s/LID-TEST");
        assert_eq!(out.passwd, "test");
        assert_eq!(out.obj_id, "OBJ-1");
        assert_eq!(out.auto_fill_passwd_link, "https://example.invalid/auto/OBJ-1");

        let no_data = json!({"code": "0", "success": true});
        assert!(parse_created_share(&no_data).unwrap_err().message.starts_with("ERR_API:"));
        let empty_set = json!({"code": "0", "data": {"getOutLinkResSet": []}});
        assert!(parse_created_share(&empty_set).unwrap_err().message.contains("没有返回"));
        let no_link = json!({"code": "0", "data": {"getOutLinkResSet": [{"linkID": "x"}]}});
        assert!(parse_created_share(&no_link).unwrap_err().message.contains("缺少分享链接标识"));
    }

    #[test]
    fn list_body_enumerates_queries_and_pages() {
        let p1 = build_list_body(1, 1, 100).unwrap();
        let req = &p1["getOutLinkLstReq"];
        assert_eq!(req["qryType"], 1);
        assert_eq!(req["needSetAccount"], true);
        assert_eq!(req["srt"], 1);
        assert_eq!(req["srtDr"], 0);
        assert_eq!(req["bNum"], 1);
        assert_eq!(req["eNum"], 100);

        let p2 = build_list_body(2, 2, 100).unwrap();
        assert_eq!(p2["getOutLinkLstReq"]["qryType"], 2);
        assert_eq!(p2["getOutLinkLstReq"]["bNum"], 101);
        assert_eq!(p2["getOutLinkLstReq"]["eNum"], 200);

        let small = build_list_body(1, 3, 20).unwrap();
        assert_eq!(small["getOutLinkLstReq"]["bNum"], 41);
        assert_eq!(small["getOutLinkLstReq"]["eNum"], 60);

        assert!(build_list_body(0, 1, 100).unwrap_err().message.starts_with("ERR_PARAM:"));
        assert!(build_list_body(3, 1, 100).unwrap_err().message.starts_with("ERR_PARAM:"));
        assert!(build_list_body(1, 0, 100).unwrap_err().message.starts_with("ERR_PARAM:"));
        assert!(build_list_body(1, 1, 0).unwrap_err().message.starts_with("ERR_PARAM:"));
        assert!(build_list_body(1, 1, 101).unwrap_err().message.starts_with("ERR_PARAM:"));
    }

    fn raw_item(id: &str, expire: i64, invalid: i64, owner: &str) -> Value {
        json!({
            "linkID": id,
            "url": format!("https://example.invalid/s/{id}"),
            "passwd": "test",
            "encrypt": 1,
            "pubType": 1,
            "lkName": format!("分享-{id}"),
            "objType": 2,
            "owner": owner,
            "ctTime": 1_700_000_000_000i64,
            "expireTime": expire,
            "isOutLinkInvalid": invalid,
            "dlTimes": "12",
            "svTimes": 0,
            "brwTimes": 3,
            "smallThumbnail": ""
        })
    }

    #[test]
    fn parse_page_reads_fields_and_masks_owner() {
        let resp = json!({
            "code": "0",
            "success": true,
            "data": {
                "getOutLinkLstRes": {
                    "count": 150,
                    "outLinks": [
                        raw_item("A", 0, 0, "+8613800138000"),
                        raw_item("B", 1_600_000_000_000i64, 0, ""),
                        raw_item("C", 4_000_000_000_000i64, 1, "13900001111")
                    ]
                }
            }
        });
        let now = 1_700_000_000_000i64;
        let page = parse_share_page(&resp, 2, 1, 100, now).unwrap();
        assert_eq!(page.total, 150);
        assert!(page.has_more);
        assert_eq!(page.items.len(), 3);
        let a = &page.items[0];
        assert_eq!(a.link_id, "A");
        assert_eq!(a.url, "https://example.invalid/s/A");
        assert_eq!(a.passwd, "test");
        assert_eq!(a.name, "分享-A");
        assert_eq!(a.obj_type, 2);
        assert_eq!(a.owner, "138****8000");
        assert_eq!(a.dl_times, 12);
        assert_eq!(a.brw_times, 3);
        assert_eq!(a.status, "active");
        assert!(!a.is_invalid);
        assert_eq!(a.expire_time, 0, "永久有效");
        assert_eq!(page.items[1].status, "expired", "过期时间已到");
        assert_eq!(page.items[1].owner, "");
        assert_eq!(page.items[2].status, "expired", "服务端失效标记");
        assert_eq!(page.items[2].owner, "139****1111");
    }

    #[test]
    fn parse_page_pagination_and_edges() {
        let now = 1_700_000_000_000i64;
        // 第二页返回 50 条，count=150 → 不再有下一页
        let items: Vec<Value> = (0..50)
            .map(|i| raw_item(&format!("L{i}"), 0, 0, ""))
            .collect();
        let resp = json!({"code":"0","data":{"getOutLinkLstRes":{"count":"150","outLinks":items}}});
        let page = parse_share_page(&resp, 1, 2, 100, now).unwrap();
        assert_eq!(page.total, 150);
        assert!(!page.has_more);
        assert_eq!(page.items.len(), 50);
        assert_eq!(page.page, 2);
        assert_eq!(page.page_size, 100);

        // count 缺失：满页认为可能还有更多，不足一页认为到底
        let full: Vec<Value> = (0..20).map(|i| raw_item(&format!("F{i}"), 0, 0, "")).collect();
        let resp = json!({"code":"0","data":{"getOutLinkLstRes":{"outLinks":full}}});
        assert!(parse_share_page(&resp, 1, 1, 20, now).unwrap().has_more);
        let short: Vec<Value> = (0..3).map(|i| raw_item(&format!("S{i}"), 0, 0, "")).collect();
        let resp = json!({"code":"0","data":{"getOutLinkLstRes":{"outLinks":short}}});
        let p = parse_share_page(&resp, 1, 1, 20, now).unwrap();
        assert!(!p.has_more);
        assert_eq!(p.total, 3);

        // 0 条
        let empty = json!({"code":"0","data":{"getOutLinkLstRes":{"count":0,"outLinks":[]}}});
        let p = parse_share_page(&empty, 1, 1, 100, now).unwrap();
        assert_eq!(p.total, 0);
        assert!(!p.has_more);
        assert!(p.items.is_empty());

        // data 为 null → 空列表；缺少 getOutLinkLstRes → 结构异常
        let p = parse_share_page(&json!({"code":"0","data":null}), 1, 1, 100, now).unwrap();
        assert!(p.items.is_empty());
        assert!(!p.has_more);
        let bad = json!({"code":"0","data":{"unexpected":{}}});
        assert!(parse_share_page(&bad, 1, 1, 100, now).unwrap_err().message.contains("缺少 getOutLinkLstRes"));
    }

    #[test]
    fn parse_link_seconds_are_normalized_and_bad_rows_skipped() {
        let now = 1_700_000_000_000i64;
        let resp = json!({"code":"0","data":{"getOutLinkLstRes":{"count":2,"outLinks":[
            {"linkID":"X","url":"u","ctTime":1_700_000_000i64,"expireTime":1_600_000_000i64},
            {"url":"no-id"}
        ]}}});
        let p = parse_share_page(&resp, 1, 1, 100, now).unwrap();
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.items[0].create_time, 1_700_000_000_000);
        assert_eq!(p.items[0].expire_time, 1_600_000_000_000);
        assert!(p.items[0].is_expired());
    }

    #[test]
    fn revoke_body_and_validation() {
        let body = build_del_body(&["L1".into(), " L2 ".into(), "L1".into()]).unwrap();
        assert_eq!(body, json!({"delOutLinkReq": {"linkIDs": ["L1", "L2"]}}));

        let e = build_del_body(&[]).unwrap_err();
        assert!(e.message.starts_with("ERR_PARAM:"));
        let e = build_del_body(&[" ".into()]).unwrap_err();
        assert!(e.message.starts_with("ERR_PARAM:"));
        let many: Vec<String> = (0..51).map(|i| format!("L{i}")).collect();
        let e = build_del_body(&many).unwrap_err();
        assert!(e.message.contains("50"));
    }

    #[test]
    fn mask_owner_rules() {
        assert_eq!(mask_owner("+8613800138000"), "138****8000");
        assert_eq!(mask_owner("13800138000"), "138****8000");
        assert_eq!(mask_owner(""), "");
        assert_eq!(mask_owner("匿名用户"), "匿名用户");
    }

    #[tokio::test]
    async fn logged_out_client_is_rejected_before_any_request() {
        let client = CmccClient::default();
        let e = create_share(&client, &input("7d", "auto")).await.unwrap_err();
        assert_eq!(e.kind, super::super::ApiErrorKind::Auth);
        let e = list_shares(&client, 1, 1, 100).await.unwrap_err();
        assert_eq!(e.kind, super::super::ApiErrorKind::Auth);
        let e = revoke_shares(&client, &["L1".into()]).await.unwrap_err();
        assert_eq!(e.kind, super::super::ApiErrorKind::Auth);
    }
}
