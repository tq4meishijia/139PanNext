use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::types::{FileItem, Quota, RecycleListResult, RecycleTaskResult};
use super::json_ext::{data_or_empty, obj_get, v_bool, v_f64, v_str, v_u64};
use super::recycle::{
    normalize_ids, parse_recycle_list_now, parse_task_data, task_outcome, ParsedTask,
    summarize_failures, RECYCLE_PAGE_SIZE, RECYCLE_PAGE_SIZE_MAX, TASK_POLL_INTERVAL_MS,
    TASK_TIMEOUT_SECS, TRASH_TASK_TIMEOUT_SECS,
};
use super::sign::{full_signed_headers, json_dumps};
use super::{
    ApiError, ApiErrorKind, QUOTA_URL, ROUTE_URL, SHARE_AES_KEY_HEX, SHARE_BASE_URL,
    YUN_BASE_URL,
};

#[derive(Clone)]
pub struct HttpClients {
    pub api: reqwest::Client,
    pub mail_no_redirect: reqwest::Client,
    pub obs: reqwest::Client,
    pub local: reqwest::Client,
}


/// F13：云端列表 `userTags` 的只读解析（兼容字符串数组与对象数组 {tagName|name}）。
/// 仅用于界面展示“云端标签”，不写入本机标签存储、不参与本机标签筛选。
fn parse_cloud_user_tags(v: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Some(Value::Array(items)) = v else { return out };
    for it in items {
        let raw = match it {
            Value::String(s) => s.clone(),
            Value::Object(_) => {
                let n = v_str(it.get("tagName"));
                if n.is_empty() { v_str(it.get("name")) } else { n }
            }
            _ => String::new(),
        };
        let t = raw.trim();
        if t.is_empty() { continue; }
        if !out.iter().any(|x| x == t) { out.push(t.to_string()); }
    }
    out
}

/// 分享会话凭据（linkId + 提取码），仅驻留进程内存，不进入文件列表或 IPC。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ShareSession {
    pub link_id: String,
    pub password: String,
    #[serde(skip)]
    pub mock_share_base_url: String,
}

impl HttpClients {
    pub fn new() -> Self {
        Self {
            api: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .build()
                .expect("build api client"),
            mail_no_redirect: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("build mail client"),
            obs: reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_secs(15))
                .build()
                .expect("build obs client"),
            local: reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_secs(2))
                .build()
                .expect("build local client"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionData {
    pub authorization: String,
    pub account: String,
    pub user_domain_id: String,
    pub mail_cookies: String,
    pub domain_type: String,
    pub cloud_id: String,
    pub client_type: String,
    pub link_id: String,
    pub provider_root: String,
    pub personal_host: String,
    pub family_host: String,
    pub group_host: String,
    pub dir_cache: HashMap<String, (i64, Vec<FileItem>)>,
    pub cache_epoch: u64,
    pub quota_cache: Option<Quota>,
    pub username: String,
    pub share_session: Option<ShareSession>,
}

impl Default for SessionData {
    fn default() -> Self {
        Self {
            authorization: String::new(),
            account: String::new(),
            user_domain_id: String::new(),
            mail_cookies: String::new(),
            domain_type: "personal_new".into(),
            cloud_id: String::new(),
            client_type: "web".into(),
            link_id: String::new(),
            provider_root: String::new(),
            personal_host: String::new(),
            family_host: String::new(),
            group_host: String::new(),
            dir_cache: HashMap::new(),
            cache_epoch: 0,
            quota_cache: None,
            username: String::new(),
            share_session: None,
        }
    }
}

impl SessionData {
    pub fn set_share_session(&mut self, link_id: String, password: String) {
        self.share_session = Some(ShareSession { link_id, password, ..Default::default() });
    }
    pub fn clear_share_session(&mut self) {
        self.share_session = None;
    }
    /// Invalidate cached directory listings and bump the epoch. In-flight list
    /// requests capture the epoch before their HTTP call and must NOT write a
    /// stale pre-invalidation snapshot back into the cache after it completes.
    pub fn invalidate_dir_cache(&mut self) {
        self.dir_cache.clear();
        self.cache_epoch = self.cache_epoch.wrapping_add(1);
    }
}

impl CmccClient {
    /// 记录当前分享会话，使纯 caId 的分享 FileItem.id 也能换取直链。
    fn remember_share_session(&self, link_id: &str, password: &str, mock_base: Option<&str>) {
        if link_id.trim().is_empty() { return; }
        let link_id = link_id.trim().to_string();
        let password = password.trim().to_string();
        let mut d = self.data.write();
        let should_set = d.share_session.as_ref()
            .map(|s| s.link_id != link_id || s.password != password)
            .unwrap_or(true);
        if should_set {
            let mut session = ShareSession { link_id, password, ..Default::default() };
            if let Some(prev) = d.share_session.as_ref() {
                session.mock_share_base_url = prev.mock_share_base_url.clone();
            }
            if let Some(base) = mock_base {
                session.mock_share_base_url = base.to_string();
            }
            d.share_session = Some(session);
        }
    }
}

/// Directory listing cache TTL. Bounds staleness for server-side changes made
/// outside this app (web client, other devices) and guarantees self-healing.
const DIR_CACHE_TTL_MS: i64 = 8_000;

#[derive(Clone)]
pub struct CmccClient {
    pub data: Arc<RwLock<SessionData>>,
    pub http: Arc<HttpClients>,
    pub route_url: Arc<RwLock<String>>,
    pub quota_url: Arc<RwLock<String>>,
}

impl Default for CmccClient {
    fn default() -> Self {
        Self::new(SessionData::default(), Arc::new(HttpClients::new()))
    }
}

impl CmccClient {
    pub fn new(data: SessionData, http: Arc<HttpClients>) -> Self {
        Self {
            data: Arc::new(RwLock::new(data)),
            http,
            route_url: Arc::new(RwLock::new(ROUTE_URL.to_string())),
            quota_url: Arc::new(RwLock::new(QUOTA_URL.to_string())),
        }
    }

    /// 独立会话（用于临时登录验证），复用底层 HTTP 连接池但不共享会话状态。
    pub fn fresh_with_http(&self, mut data: SessionData) -> Self {
        data.personal_host.clear();
        data.family_host.clear();
        data.group_host.clear();
        data.invalidate_dir_cache();
        data.quota_cache = None;
        let c = Self::new(data, self.http.clone());
        *c.route_url.write() = self.route_url.read().clone();
        *c.quota_url.write() = self.quota_url.read().clone();
        c
    }

    pub fn account(&self) -> String {
        self.data.read().account.clone()
    }
    pub fn domain_type(&self) -> String {
        self.data.read().domain_type.clone()
    }
    pub fn personal_host(&self) -> String {
        self.data.read().personal_host.clone()
    }
    pub fn user_domain_id(&self) -> String {
        self.data.read().user_domain_id.clone()
    }
    pub fn is_logged_in(&self) -> bool {
        !self.data.read().authorization.is_empty()
    }
    pub fn clear_dir_cache(&self) {
        self.data.write().invalidate_dir_cache();
    }

    pub fn root_id_for(&self, domain: &str) -> String {
        let d = self.data.read();
        match domain {
            "personal_new" => "/".into(),
            "personal" => "root".into(),
            "family" => d.provider_root.clone(),
            "group" => d.cloud_id.clone(),
            "share" => "root".into(),
            _ => "/".into(),
        }
    }

    pub fn common_account(&self) -> Value {
        let d = self.data.read();
        json!({"account": d.account, "accountType": 1})
    }

    pub fn new_json(&self, extra: Value) -> Value {
        let mut map = Map::new();
        map.insert("catalogType".into(), json!(3));
        map.insert("cloudID".into(), json!(self.data.read().cloud_id));
        map.insert("cloudType".into(), json!(1));
        map.insert("commonAccountInfo".into(), self.common_account());
        if let Value::Object(m) = extra {
            for (k, v) in m {
                map.insert(k, v);
            }
        }
        Value::Object(map)
    }

    pub fn signed_headers_for(&self, body: &str) -> Vec<(String, String)> {
        let d = self.data.read();
        let mut h = full_signed_headers(&d.authorization, &d.domain_type, &d.client_type, body);
        h.push(("Content-Type".into(), "application/json".into()));
        h.push(("Accept-Encoding".into(), "identity".into()));
        h
    }

    pub async fn signed_post(
        &self,
        url: &str,
        body: Option<Value>,
        scene: &str,
        timeout_secs: u64,
    ) -> Result<Value, ApiError> {
        let body = body.unwrap_or_else(|| json!({}));
        let payload_str = json_dumps(&body);
        let headers = self.signed_headers_for(&payload_str);
        let mut last_net_err = String::new();

        for attempt in 0..3u32 {
            let mut req = self.http.api.post(url)
                .timeout(Duration::from_secs(timeout_secs))
                .body(payload_str.clone().into_bytes());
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
                    return parse_business_response(status, &raw, scene);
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

    pub async fn init_hosts(&self) -> Result<(), ApiError> {
        if self.personal_host().is_empty() {
            self.route_policy().await?;
        }
        Ok(())
    }

    pub async fn route_policy(&self) -> Result<Value, ApiError> {
        let account = self.account();
        let body = json!({
            "userInfo": {"userType": 1, "accountType": 1, "accountName": account},
            "modAddrType": 1
        });
        let url = self.route_url.read().clone();
        let resp = self.signed_post(&url, Some(body), "查询路由策略", 30).await?;
        let mut personal = String::new();
        let mut family = String::new();
        let mut group = String::new();
        if let Some(list) = data_or_empty(&resp).get("routePolicyList").and_then(Value::as_array) {
            for it in list {
                let name = v_str(it.get("modName"));
                let url = v_str(it.get("httpsUrl"));
                match name.as_str() {
                    "personal" => personal = url,
                    "family" => family = url,
                    "group" => group = url,
                    _ => {}
                }
            }
        }
        if personal.is_empty() {
            return Err(ApiError::business("路由策略未返回 personal 主机地址"));
        }
        {
            let mut d = self.data.write();
            d.personal_host = personal;
            d.family_host = family;
            d.group_host = group;
            d.invalidate_dir_cache();
        }
        Ok(resp)
    }

    pub async fn quota(&self) -> Result<Quota, ApiError> {
        let udid = self.user_domain_id();
        if udid.is_empty() {
            return Err(ApiError::new(
                ApiErrorKind::QuotaUdid,
                "缺少 userDomainId（ud_id），可通过浏览器登录补全后查询容量（不影响文件浏览）",
            ));
        }
        let url = self.quota_url.read().clone();
        let resp = self.signed_post(&url, Some(json!({"userDomainId": udid})), "查询容量", 30).await?;
        let d = data_or_empty(&resp);
        let total_mb = v_f64(obj_get(d, "diskSize"));
        let free_mb = v_f64(obj_get(d, "freeDiskSize"));
        let q = quota_from_mb(total_mb, free_mb);
        self.data.write().quota_cache = Some(q.clone());
        Ok(q)
    }

    fn cache_key(&self, folder_id: &str) -> String {
        let d = self.data.read();
        format!("{}:{}:{}", d.domain_type, if d.domain_type == "share" { d.link_id.clone() } else { d.cloud_id.clone() }, folder_id)
    }

    pub async fn list_dir_by_id(&self, folder_id: &str) -> Result<Vec<FileItem>, ApiError> {
        let domain = self.domain_type();
        self.ensure_list_ready(&domain).await?;
        let key = self.cache_key(folder_id);
        let (epoch, hit) = {
            let d = self.data.read();
            let now = crate::protocol::now_ms();
            let hit = d.dir_cache.get(&key).and_then(|(ts, items)| {
                let age = now.saturating_sub(*ts);
                if age >= 0 && age < DIR_CACHE_TTL_MS {
                    Some(items.clone())
                } else {
                    None
                }
            });
            (d.cache_epoch, hit)
        };
        if let Some(hit) = hit {
            return Ok(hit);
        }
        let items = match domain.as_str() {
            "personal_new" => self.list_personal_new(if folder_id.is_empty() { "/" } else { folder_id }).await?,
            "personal" => self.list_personal_legacy(if folder_id.is_empty() { "root" } else { folder_id }).await?,
            "family" => {
                let root = self.data.read().provider_root.clone();
                self.list_family(if folder_id.is_empty() { &root } else { folder_id }, &root).await?
            }
            "group" => {
                let cid = self.data.read().cloud_id.clone();
                self.list_group(if folder_id.is_empty() { &cid } else { folder_id }).await?
            }
            "share" => self.list_share_domain(folder_id).await?,
            other => return Err(ApiError::business(format!("不支持的类型：{other}"))),
        };
        {
            let mut d = self.data.write();
            if d.cache_epoch == epoch {
                d.dir_cache.insert(key, (crate::protocol::now_ms(), items.clone()));
            }
        }
        Ok(items)
    }

    async fn ensure_list_ready(&self, domain: &str) -> Result<(), ApiError> {
        if domain == "share" {
            self.init_hosts().await
        } else {
            self.init_hosts().await
        }
    }

    async fn list_personal_new(&self, parent_id: &str) -> Result<Vec<FileItem>, ApiError> {
        self.init_hosts().await?;
        let host = self.personal_host();
        let mut out = Vec::new();
        let mut cursor = String::new();
        let mut seen = HashSet::new();
        for _page in 0..2000 {
            let body = json!({
                "imageThumbnailStyleList": ["Small", "Large"],
                "orderBy": "updated_at",
                "orderDirection": "DESC",
                "pageInfo": {"pageCursor": cursor, "pageSize": 100},
                "parentFileId": parent_id,
            });
            let resp = self.signed_post(&format!("{host}/file/list"), Some(body), "获取文件列表", 30).await?;
            let d = data_or_empty(&resp);
            if let Some(items) = d.get("items").and_then(Value::as_array) {
                for it in items {
                    let id = v_str(it.get("fileId"));
                    if id.is_empty() { continue; }
                    let thumbs = it.get("thumbnailUrls").and_then(Value::as_array);
                    let thumb = thumbs
                        .and_then(|arr| arr.last())
                        .map(|t| v_str(t.get("url")))
                        .unwrap_or_default();
                    out.push(FileItem {
                        id,
                        name: v_str(it.get("name")),
                        size: v_u64(it.get("size")),
                        is_dir: v_str(it.get("type")) == "folder",
                        created: v_str(it.get("createdAt")),
                        updated: v_str(it.get("updatedAt")),
                        thumb,
                        path: None,
                        md5: None,
                        starred: it.get("starred").and_then(Value::as_bool).unwrap_or(false),
                        starred_at: it
                            .get("starredAt")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string),
                        user_tags: parse_cloud_user_tags(it.get("userTags")),
                    });
                }
            }
            let next = v_str(d.get("nextPageCursor"));
            if next.is_empty() {
                return Ok(out);
            }
            if !seen.insert(next.clone()) {
                return Err(ApiError::business("目录分页游标重复，已终止翻页以防死循环"));
            }
            cursor = next;
        }
        Err(ApiError::business("目录分页超过上限（2000 页），已安全终止"))
    }

    async fn list_personal_legacy(&self, catalog_id: &str) -> Result<Vec<FileItem>, ApiError> {
        let mut out = Vec::new();
        let mut start: u64 = 0;
        for _ in 0..2000 {
            let body = json!({
                "catalogID": catalog_id, "sortDirection": 1,
                "startNumber": start + 1, "endNumber": start + 100,
                "filterType": 0, "catalogSortType": 0, "contentSortType": 0,
                "commonAccountInfo": self.common_account(),
            });
            let url = format!("{YUN_BASE_URL}/orchestration/personalCloud/catalog/v1.0/getDisk");
            let resp = self.signed_post(&url, Some(body), "获取个人云目录", 30).await?;
            let d = data_or_empty(&resp);
            let res = obj_get(d, "getDiskResult").cloned().unwrap_or_else(|| json!({}));
            if let Some(arr) = res.get("catalogList").and_then(Value::as_array) {
                for c in arr {
                    let id = v_str(c.get("catalogID"));
                    if id.is_empty() { continue; }
                    out.push(FileItem {
                        id, name: v_str(c.get("catalogName")), size: 0, is_dir: true,
                        updated: v_str(c.get("updateTime")), created: v_str(c.get("createTime")),
                        thumb: String::new(), path: Some(String::new()), md5: None,
                        starred: false,
                        starred_at: None,
                        user_tags: Vec::new(),
                    });
                }
            }
            if let Some(arr) = res.get("contentList").and_then(Value::as_array) {
                for c in arr {
                    let id = v_str(c.get("contentID"));
                    if id.is_empty() { continue; }
                    let md5 = match c.get("digest").and_then(Value::as_str) {
                        Some(s) if !s.is_empty() => Some(s.to_string()),
                        _ => None,
                    };
                    out.push(FileItem {
                        id, name: v_str(c.get("contentName")), size: v_u64(c.get("contentSize")), is_dir: false,
                        updated: v_str(c.get("updateTime")), created: v_str(c.get("createTime")),
                        thumb: v_str(c.get("thumbnailURL")), path: Some(String::new()), md5,
                        starred: false,
                        starred_at: None,
                        user_tags: Vec::new(),
                    });
                }
            }
            let node_count = v_u64(obj_get(&res, "nodeCount"));
            if start + 100 >= node_count {
                return Ok(out);
            }
            start += 100;
        }
        Err(ApiError::business("目录分页超过上限，已终止"))
    }

    async fn list_family(&self, catalog_id: &str, root_path: &str) -> Result<Vec<FileItem>, ApiError> {
        let mut out = Vec::new();
        let mut page: u64 = 1;
        for _ in 0..2000 {
            let body = self.new_json(json!({
                "catalogID": if catalog_id == root_path { "" } else { catalog_id },
                "contentSortType": 0, "pageInfo": {"pageNum": page, "pageSize": 100},
                "sortDirection": 1,
            }));
            let url = format!("{YUN_BASE_URL}/orchestration/familyCloud-rebuild/content/v1.2/queryContentList");
            let resp = self.signed_post(&url, Some(body), "获取家庭云目录", 30).await?;
            let d = data_or_empty(&resp);
            let p = v_str(d.get("path"));
            for (key, is_dir) in [("cloudCatalogList", true), ("cloudContentList", false)] {
                if let Some(arr) = d.get(key).and_then(Value::as_array) {
                    for c in arr {
                        let id = v_str(c.get(if is_dir { "catalogID" } else { "contentID" }));
                        if id.is_empty() { continue; }
                        let updated_key = if is_dir { "lastUpdateTime" } else { "lastUpdateTime" };
                        out.push(FileItem {
                            id,
                            name: v_str(c.get(if is_dir { "catalogName" } else { "contentName" })),
                            size: if is_dir { 0 } else { v_u64(c.get("contentSize")) },
                            is_dir,
                            updated: v_str(c.get(updated_key)),
                            created: v_str(c.get("createTime")),
                            thumb: if is_dir { String::new() } else { v_str(c.get("thumbnailURL")) },
                            path: Some(p.clone()),
                            md5: None,
                            starred: false,
                            starred_at: None,
                            user_tags: Vec::new(),
                        });
                    }
                }
            }
            if !truthy(d.get("totalCount")) {
                return Ok(out);
            }
            page += 1;
        }
        Err(ApiError::business("家庭云目录分页超过上限，已终止"))
    }

    async fn list_group(&self, catalog_id: &str) -> Result<Vec<FileItem>, ApiError> {
        let mut out = Vec::new();
        let mut page: u64 = 1;
        let (cloud_id, root_id) = {
            let d = self.data.read();
            (d.cloud_id.clone(), d.cloud_id.clone())
        };
        let cat = if catalog_id.is_empty() { cloud_id.as_str() } else { catalog_id };
        for _ in 0..2000 {
            let body = self.new_json(json!({
                "groupID": cloud_id,
                "catalogID": posix_basename(cat),
                "contentSortType": 0, "sortDirection": 1,
                "startNumber": page, "endNumber": page + 99,
                "path": posix_join(&root_id, cat),
            }));
            let url = format!("{YUN_BASE_URL}/orchestration/group-rebuild/content/v1.0/queryGroupContentList");
            let resp = self.signed_post(&url, Some(body), "获取群组目录", 30).await?;
            let d = data_or_empty(&resp);
            let res = obj_get(d, "getGroupContentResult").cloned().unwrap_or_else(|| json!({}));
            let p = v_str(res.get("parentCatalogID"));
            for (key, is_dir) in [("catalogList", true), ("contentList", false)] {
                if let Some(arr) = res.get(key).and_then(Value::as_array) {
                    for c in arr {
                        let id = v_str(c.get(if is_dir { "catalogID" } else { "contentID" }));
                        if id.is_empty() { continue; }
                        out.push(FileItem {
                            id,
                            name: v_str(c.get(if is_dir { "catalogName" } else { "contentName" })),
                            size: if is_dir { 0 } else { v_u64(c.get("contentSize")) },
                            is_dir,
                            updated: v_str(c.get("lastUpdateTime")),
                            created: v_str(c.get("createTime")),
                            thumb: if is_dir { String::new() } else { v_str(c.get("thumbnailURL")) },
                            path: Some(if is_dir { v_str(c.get("path")) } else { p.clone() }),
                            md5: None,
                            starred: false,
                            starred_at: None,
                            user_tags: Vec::new(),
                        });
                    }
                }
            }
            if page + 99 > v_u64(obj_get(&res, "nodeCount")) {
                return Ok(out);
            }
            page += 100;
        }
        Err(ApiError::business("群组目录分页超过上限，已终止"))
    }

    pub async fn share_list(&self, link_id: &str, password: &str, node_id: &str) -> Result<Vec<FileItem>, ApiError> {
        self.remember_share_session(link_id, password, None);
        let body = json!({"getOutLinkInfoReq": {
            "account": self.account(), "linkID": link_id, "passwd": password, "pCaID": node_id
        }});
        let resp = self.share_post("/richlifeApp/devapp/IOutLink/getOutLinkInfoV6", body).await?;
        let d = data_or_empty(&resp);
        let mut out = Vec::new();
        if let Some(arr) = d.get("caLst").and_then(Value::as_array) {
            for c in arr {
                let cid = v_str(c.get("caId"));
                if cid.is_empty() { continue; }
                out.push(FileItem {
                    id: cid.clone(),
                    name: v_str(c.get("caName")), size: 0, is_dir: true,
                    created: String::new(), updated: v_str(c.get("udTime")),
                    thumb: String::new(), path: Some(node_id.to_string()), md5: None,
                    starred: false,
                    starred_at: None,
                    user_tags: Vec::new(),
                });
            }
        }
        if let Some(arr) = d.get("coLst").and_then(Value::as_array) {
            for c in arr {
                let cid = v_str(c.get("coId"));
                if cid.is_empty() { continue; }
                out.push(FileItem {
                    id: cid.clone(),
                    name: v_str(c.get("coName")), size: v_u64(c.get("coSize")), is_dir: false,
                    created: String::new(), updated: v_str(c.get("udTime")),
                    thumb: String::new(), path: Some(node_id.to_string()), md5: None,
                    starred: false,
                    starred_at: None,
                    user_tags: Vec::new(),
                });
            }
        }
        Ok(out)
    }

    async fn list_share_domain(&self, folder_id: &str) -> Result<Vec<FileItem>, ApiError> {
        let raw = self.data.read().link_id.clone();
        let entries: Vec<&str> = regex::Regex::new(r"[,\s;]+").unwrap()
            .split(&raw).filter(|s| !s.trim().is_empty()).collect();
        let (p_ca_id, override_lid, override_pwd) = split_share_folder(folder_id);
        let mut merged: Vec<FileItem> = Vec::new();
        let mut names = HashSet::new();
        for entry in entries {
            let (lid, pwd) = entry.split_once('#').unwrap_or((entry, ""));
            let (lid, pwd) = (lid.trim(), pwd.trim());
            let (eff_lid, eff_pwd) = if let Some(ol) = &override_lid {
                (ol.as_str(), override_pwd.as_deref().unwrap_or(""))
            } else { (lid, pwd) };
            for it in self.share_list(eff_lid, eff_pwd, if p_ca_id.is_empty() { "root" } else { &p_ca_id }).await? {
                if it.is_dir && names.contains(&it.name) { continue; }
                names.insert(it.name.clone());
                merged.push(it);
            }
        }
        Ok(merged)
    }

    pub async fn share_post(&self, pathname: &str, body: Value) -> Result<Value, ApiError> {
        let auth = self.data.read().authorization.clone();
        let mut headers: Vec<(String, String)> = vec![
            ("User-Agent".into(), "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0".into()),
            ("Accept".into(), "application/json, text/plain, */*".into()),
            ("Content-Type".into(), "application/json;charset=UTF-8".into()),
            ("X-Deviceinfo".into(), "||9|12.27.0|firefox|140.0|||linux unknown|1920X526|zh-CN|||".into()),
            ("hcy-cool-flag".into(), "1".into()),
            ("CMS-DEVICE".into(), "default".into()),
            ("x-m4c-caller".into(), "PC".into()),
            ("X-Yun-Api-Version".into(), "v1".into()),
            ("Origin".into(), "https://yun.139.com".into()),
            ("Referer".into(), "https://yun.139.com/".into()),
            ("Accept-Encoding".into(), "identity".into()),
        ];
        if !auth.is_empty() {
            headers.push(("Authorization".into(), format!("Basic {}", super::sign::strip_basic(&auth))));
        }
        let base = self.data.read().share_session.as_ref()
            .map(|s| s.mock_share_base_url.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| SHARE_BASE_URL.to_string());
        let raw = self.encrypted_post_raw(&format!("{base}{pathname}"), &body, headers, SHARE_AES_KEY_HEX).await?;
        let obj: Value = serde_json::from_slice(&raw).map_err(|_| ApiError::business("分享接口响应非 JSON"))?;
        let code = normalize_code(obj.get("code"));
        if obj.get("success") == Some(&Value::Bool(false)) || !["0000", "0", "S_OK"].contains(&code.as_str()) {
            // 分享接口的失败原因常放在顶层 mcsCode（例如创建分享时 success=false 且 code=0）。
            // 已核对的官方网页错误码在此映射为可读提示，其余错误码原样附在消息中，便于如实呈现。
            let mcs_code = match obj.get("mcsCode") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(s)) => s.trim().to_string(),
                Some(Value::Number(n)) => n.to_string(),
                _ => String::new(),
            };
            let mapped = match mcs_code.as_str() {
                "9470" | "200000768" | "200000767" => Some("分享失败，名称含敏感词"),
                "200000400" => Some("分享失败：文件不存在，请重试"),
                "200000403" => Some("分享失败：账号异常，请稍后重试"),
                _ => None,
            };
            let base_msg = mapped
                .map(|s| s.to_string())
                .or_else(|| {
                    [v_str(obj.get("desc")), v_str(obj.get("message"))]
                        .into_iter()
                        .find(|s| !s.is_empty())
                })
                .unwrap_or_else(|| "分享接口失败".to_string());
            let msg = if mcs_code.is_empty() || mcs_code == "0000" {
                base_msg
            } else {
                format!("{base_msg}（错误码 {mcs_code}）")
            };
            return Err(ApiError::business(msg));
        }
        Ok(obj)
    }

    pub async fn share_download_url(&self, link_id: &str, password: &str, co_id: &str) -> Result<String, ApiError> {
        self.remember_share_session(link_id, password, None);
        let (link_id, password) = if link_id.is_empty() {
            self.data.read().share_session.as_ref()
                .map(|s| (s.link_id.clone(), s.password.clone()))
                .unwrap_or_default()
        } else {
            (link_id.to_string(), password.to_string())
        };
        let resp = self.share_post("/richlifeApp/devapp/IOutLink/getContentInfoFromOutLink", json!({
            "getContentInfoFromOutLinkReq": {
                "contentId": co_id, "linkID": link_id, "passwd": password, "account": self.account()
            }
        })).await?;
        let info = obj_get(data_or_empty(&resp), "contentInfo").cloned().unwrap_or_else(|| json!({}));
        if self.account().is_empty() {
            let present = v_str(info.get("presentURL"));
            return if !present.is_empty() { Ok(present) } else { Err(ApiError::business("分享下载需要登录账号")) };
        }
        let dl = self.share_post("/richlifeApp/devapp/IOutLink/dlFromOutLinkV3", json!({
            "dlFromOutLinkReqV3": {
                "account": self.account(), "linkID": link_id, "passwd": password,
                "coIDLst": {"item": [co_id]}
            }
        })).await?;
        let d = data_or_empty(&dl);
        let ext_cdn = d.get("extInfo").and_then(|e| obj_get(e, "cdnDownloadUrl")).map(|v| v_str(Some(v))).unwrap_or_default();
        for u in [ext_cdn, v_str(d.get("redrUrl")), v_str(d.get("downloadURL")), v_str(info.get("presentURL"))] {
            if !u.is_empty() { return Ok(u); }
        }
        Err(ApiError::business("未能获取分享下载直链"))
    }

    pub async fn resolve(&self, remote_path: &str) -> Result<FileItem, ApiError> {
        let parts: Vec<String> = remote_path.replace('\\', "/").split('/')
            .filter(|p| !p.is_empty()).map(str::to_string).collect();
        let mut cur_id = self.root_id_for(&self.domain_type());
        let mut cur_item: Option<FileItem> = None;
        for (idx, part) in parts.iter().enumerate() {
            let items = self.list_dir_by_id(&cur_id).await?;
            let found = items.into_iter().find(|it| &it.name == part);
            let Some(m) = found else {
                return Err(ApiError::new(ApiErrorKind::NotFound, format!("路径不存在：{remote_path}（未找到 {part}）")));
            };
            if idx < parts.len() - 1 {
                if !m.is_dir {
                    return Err(ApiError::new(ApiErrorKind::NotDir, format!("不是目录：{part}")));
                }
                cur_id = m.id.clone();
            }
            cur_item = Some(m);
        }
        Ok(cur_item.unwrap_or_else(|| FileItem::virtual_root(cur_id)))
    }

    pub async fn download_url_for(&self, item: &FileItem, domain: &str) -> Result<String, ApiError> {
        if item.is_dir {
            return Err(ApiError::business("不能对目录取下载链接"));
        }
        self.init_hosts().await?;
        let fid = &item.id;
        let url = match domain {
            "personal_new" => {
                let host = self.personal_host();
                let resp = self.signed_post(&format!("{host}/file/getDownloadUrl"), Some(json!({"fileId": fid})), "获取下载直链", 30).await?;
                let d = data_or_empty(&resp);
                if v_bool(d.get("cdnSwitch")) && !v_str(d.get("cdnUrl")).is_empty() { v_str(d.get("cdnUrl")) } else { v_str(d.get("url")) }
            }
            "personal" => {
                let resp = self.signed_post(&format!("{YUN_BASE_URL}/orchestration/personalCloud/uploadAndDownload/v1.0/downloadRequest"),
                    Some(json!({"appName": "", "contentID": fid, "commonAccountInfo": self.common_account()})), "获取下载直链", 30).await?;
                v_str(data_or_empty(&resp).get("downloadURL"))
            }
            "family" => {
                let body = self.new_json(json!({"contentID": fid, "path": item.path.clone().unwrap_or_default()}));
                let resp = self.signed_post(&format!("{YUN_BASE_URL}/orchestration/familyCloud-rebuild/content/v1.0/getFileDownLoadURL"), Some(body), "获取家庭云下载直链", 30).await?;
                v_str(data_or_empty(&resp).get("downloadURL"))
            }
            "group" => {
                let cloud_id = self.data.read().cloud_id.clone();
                let body = self.new_json(json!({"contentID": fid, "groupID": cloud_id, "path": item.path.clone().unwrap_or_default()}));
                let resp = self.signed_post(&format!("{YUN_BASE_URL}/orchestration/group-rebuild/groupManage/v1.0/getGroupFileDownLoadURL"), Some(body), "获取群组下载直链", 30).await?;
                v_str(data_or_empty(&resp).get("downloadURL"))
            }
            "share" => {
                // 分享 FileItem.id 只保存纯 caId/coId，linkId 与密码保存在客户端会话中，
                // 避免分享密码经 IPC/缓存明文泄露。
                let (lid, pwd, coid) = if let Some((l, p, c)) = fid.split_once('|').and_then(|(l, rest)| rest.split_once('|').map(|(p, c)| (l, p, c))) {
                    // 兼容旧版复合 FileItem.id（linkId|password|coId）。
                    (l.to_string(), p.to_string(), c.to_string())
                } else {
                    let (lid, pwd) = self.data.read().share_session.as_ref()
                        .map(|s| (s.link_id.clone(), s.password.clone()))
                        .unwrap_or_default();
                    if lid.is_empty() {
                        return Err(ApiError::business("请先打开分享链接后再获取直链"));
                    }
                    (lid, pwd, fid.to_string())
                };
                if coid.is_empty() {
                    return Err(ApiError::business("分享文件 ID 格式无效"));
                }
                self.share_download_url(&lid, &pwd, &coid).await?
            }
            _ => return Err(ApiError::business("不支持的存储域类型")),
        };
        if url.is_empty() {
            Err(ApiError::business("未获取到下载直链"))
        } else {
            Ok(url)
        }
    }

    pub fn need_personal_new(&self, op: &str) -> Result<(), ApiError> {
        let t = self.domain_type();
        if t != "personal_new" {
            Err(ApiError::new(ApiErrorKind::Unsupported, format!("{op} 目前仅支持 personal_new（当前 {t}）")))
        } else {
            Ok(())
        }
    }

    /// 回收站操作的前置登录校验：未登录时直接 ERR_AUTH，避免把空凭据发到远端再得到含糊错误。
    fn need_login(&self, op: &str) -> Result<(), ApiError> {
        if self.is_logged_in() {
            Ok(())
        } else {
            Err(ApiError::new(ApiErrorKind::Auth, format!("当前未登录，请先登录后再{op}")))
        }
    }

    pub async fn create_folder(&self, parent_path: &str, name: &str) -> Result<(), ApiError> {
        self.need_personal_new("mkdir")?;
        let name = name.trim();
        if name.is_empty() || name.contains('/') || name.contains('\\') || name == "." || name == ".." {
            return Err(ApiError::business("文件夹名称非法"));
        }
        self.init_hosts().await?;
        let parent = self.resolve(if parent_path.trim().is_empty() { "/" } else { parent_path }).await?;
        if !parent.is_dir {
            return Err(ApiError::new(ApiErrorKind::NotDir, "父路径不是目录"));
        }
        let host = self.personal_host();
        self.signed_post(&format!("{host}/file/create"), Some(json!({
            "parentFileId": parent.id, "name": name, "description": "",
            "type": "folder", "fileRenameMode": "force_rename",
        })), "新建文件夹", 30).await?;
        self.clear_dir_cache();
        Ok(())
    }

    pub async fn rename_item(&self, path: &str, new_name: &str) -> Result<(), ApiError> {
        self.need_personal_new("rename")?;
        let new_name = new_name.trim();
        if new_name.is_empty() || new_name.contains('/') || new_name.contains('\\') {
            return Err(ApiError::business("新名称非法"));
        }
        let item = self.resolve(path).await?;
        let host = self.personal_host();
        self.signed_post(&format!("{host}/file/update"), Some(json!({
            "fileId": item.id, "name": new_name, "description": "",
        })), "重命名", 30).await?;
        self.clear_dir_cache();
        Ok(())
    }

    pub async fn move_one(&self, src: &str, dst_dir: &str, copy: bool) -> Result<(), ApiError> {
        self.need_personal_new("move/copy")?;
        let item = self.resolve(src).await?;
        let target = self.resolve(dst_dir).await?;
        if !target.is_dir {
            return Err(ApiError::new(ApiErrorKind::NotDir, "目标不是目录"));
        }
        let host = self.personal_host();
        let ep = if copy { "/file/batchCopy" } else { "/file/batchMove" };
        self.signed_post(&format!("{host}{ep}"), Some(json!({
            "fileIds": [item.id], "toParentFileId": target.id,
        })), if copy { "复制文件" } else { "移动文件" }, 30).await?;
        Ok(())
    }

    pub async fn trash_one(&self, path: &str) -> Result<(), ApiError> {
        self.need_personal_new("remove")?;
        let item = self.resolve(path).await?;
        let host = self.personal_host();
        let resp = self.signed_post(&format!("{host}/recyclebin/batchTrash"), Some(json!({
            "fileIds": [item.id],
        })), "移入回收站", 30).await?;
        let task_id = task_id_from(&resp);
        if task_id.is_empty() {
            // 兼容：旧版/测试桩的 batchTrash 可能只返回业务成功而无 taskId（历史语义为“已提交”）。
            return Ok(());
        }
        // 实测 batchTrash 返回 data.taskId，随后轮询 {personal_host}/task/get（完整路径 /hcy/task/get）直到 Succeed。
        let task = self.recycle_wait_task(&task_id, TRASH_TASK_TIMEOUT_SECS).await?;
        if task.status != "Succeed" {
            let mut msg = format!("移入回收站失败（taskId={}，服务端状态={}）", task.task_id, task.raw_status);
            if !task.failures.is_empty() {
                msg.push_str(&format!("；{}", summarize_failures(&task.failures)));
            }
            return Err(ApiError::business(msg));
        }
        if !task.failures.is_empty() {
            return Err(ApiError::business(format!("移入回收站失败：{}", summarize_failures(&task.failures))));
        }
        self.clear_dir_cache();
        Ok(())
    }

    // ── F01 回收站（personal_new）────────────────────────────────────────

    /// 拉取一页回收站列表。`page_cursor` 为 None/空串表示首页；返回 `next_cursor` 为空即没有更多。
    /// 请求体按实测证据仅含 `pageInfo:{pageSize, pageCursor}`，不臆造其它参数。
    pub async fn recycle_list(&self, page_cursor: Option<&str>, page_size: u32) -> Result<RecycleListResult, ApiError> {
        self.need_personal_new("回收站列表")?;
        self.need_login("查看回收站")?;
        self.init_hosts().await?;
        let host = self.personal_host();
        let size = if page_size == 0 { RECYCLE_PAGE_SIZE } else { page_size.min(RECYCLE_PAGE_SIZE_MAX) };
        let cursor = page_cursor.map(str::trim).filter(|c| !c.is_empty());
        let body = json!({
            "pageInfo": {"pageSize": size, "pageCursor": cursor},
        });
        let resp = self.signed_post(&format!("{host}/recyclebin/list"), Some(body), "获取回收站列表", 30).await?;
        let data = resp.get("data").filter(|d| d.is_object());
        let Some(data) = data else {
            return Err(ApiError::business("回收站列表响应格式异常（缺少 data 对象）"));
        };
        if let Some(items) = data.get("items") {
            if !items.is_array() && !items.is_null() {
                return Err(ApiError::business("回收站列表响应格式异常（items 不是数组）"));
            }
        }
        Ok(parse_recycle_list_now(data))
    }

    /// 轮询任务查询接口直到终态或超时。超时返回 `ERR_TIMEOUT`（不谎报成功）。
    ///
    /// `personal_host` 已包含 `/hcy` 前缀（如 `https://personal-kd-njs.yun.139.com/hcy`），
    /// 因此这里必须用 `{personal_host}/task/get`，不能再拼 `/hcy`（否则会变成 `/hcy/hcy/task/get`）。
    pub async fn recycle_wait_task(&self, task_id: &str, timeout_secs: u64) -> Result<ParsedTask, ApiError> {
        let host = self.personal_host();
        let timeout = timeout_secs.max(1);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
        let mut last_status: String;
        loop {
            let resp = self
                .signed_post(
                    &format!("{host}/task/get"),
                    Some(json!({ "taskId": task_id })),
                    "查询回收站任务",
                    15,
                )
                .await?;
            let data = resp.get("data").filter(|d| d.is_object());
            let Some(data) = data else {
                return Err(ApiError::business("回收站任务状态响应格式异常（缺少 data 对象）"));
            };
            let task = parse_task_data(data, task_id).map_err(ApiError::business)?;
            last_status = task.raw_status.clone();
            if task.status != "Running" {
                return Ok(task);
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                break;
            }
            let remain = deadline - now;
            let step = Duration::from_millis(TASK_POLL_INTERVAL_MS).min(remain);
            tokio::time::sleep(step).await;
        }
        Err(ApiError::new(
            ApiErrorKind::Other,
            format!(
                "ERR_TIMEOUT:回收站任务轮询超时（{timeout} 秒，taskId={task_id}，最后状态={last_status}）；任务可能仍在服务端执行，请稍后刷新回收站确认"
            ),
        ))
    }

    /// 提交回收站批量动作 → 等待任务完成 → 归一化结果；失败/取消一律错误，成功但批内部分失败时
    /// 在结果 `failures` 中如实返回明细。
    async fn recycle_submit_and_wait(
        &self,
        endpoint: &str,
        body: Value,
        scene: &str,
        op_name: &str,
    ) -> Result<RecycleTaskResult, ApiError> {
        let host = self.personal_host();
        let resp = self.signed_post(&format!("{host}{endpoint}"), Some(body), scene, 30).await?;
        let task_id = task_id_from(&resp);
        if task_id.is_empty() {
            return Err(ApiError::business(format!(
                "服务端未返回任务 ID，无法确认{op_name}是否完成，请刷新回收站核对"
            )));
        }
        let task = self.recycle_wait_task(&task_id, TASK_TIMEOUT_SECS).await?;
        // 无论成功/失败都清目录缓存：任务可能已部分生效，下次列表必须回源。
        self.clear_dir_cache();
        task_outcome(task, op_name).map_err(ApiError::business)
    }

    /// 从回收站还原（`/recyclebin/batchRestore`）。证据等级：网页 JS 路由表确认端点，字段待真机实测。
    pub async fn recycle_restore(&self, ids: &[String]) -> Result<RecycleTaskResult, ApiError> {
        self.need_personal_new("回收站还原")?;
        self.need_login("使用回收站")?;
        let clean = normalize_ids(ids).map_err(|e| ApiError::new(ApiErrorKind::Other, e))?;
        self.init_hosts().await?;
        self.recycle_submit_and_wait(
            "/recyclebin/batchRestore",
            json!({ "fileIds": clean }),
            "还原回收站项目",
            "还原",
        )
        .await
    }

    /// 永久删除回收站项目。证据等级：网页先 `file/batchDelete` 或任务动作再轮询任务查询（完整路径 `/hcy/task/get`），
    /// 精确业务字段尚未单独留证；按同族 `{fileIds:[...]}` 提交，服务端报错时如实上抛。
    pub async fn recycle_delete_forever(&self, ids: &[String]) -> Result<RecycleTaskResult, ApiError> {
        self.need_personal_new("回收站永久删除")?;
        self.need_login("使用回收站")?;
        let clean = normalize_ids(ids).map_err(|e| ApiError::new(ApiErrorKind::Other, e))?;
        self.init_hosts().await?;
        self.recycle_submit_and_wait(
            "/file/batchDelete",
            json!({ "fileIds": clean }),
            "永久删除回收站项目",
            "永久删除",
        )
        .await
    }

    /// 清空回收站（`/recyclebin/clear`）。证据等级：网页 JS 路由表确认端点（动作 203），字段待真机实测。
    pub async fn recycle_clear(&self) -> Result<RecycleTaskResult, ApiError> {
        self.need_personal_new("清空回收站")?;
        self.need_login("使用回收站")?;
        self.init_hosts().await?;
        let resp = self
            .recycle_submit_and_wait("/recyclebin/clear", json!({}), "清空回收站", "清空回收站")
            .await?;
        eprintln!(
            "[audit] recycle.clear succeeded taskId={} taskType={} failures={}",
            resp.task_id,
            resp.task_type,
            resp.failures.len()
        );
        Ok(resp)
    }
}

/// 从提交类响应中提取任务 ID：优先 `data.taskId`，兜底顶层 `taskId`；都没有返回空串。
fn task_id_from(resp: &Value) -> String {
    let d = data_or_empty(resp);
    let id = v_str(d.get("taskId"));
    if !id.trim().is_empty() {
        return id;
    }
    v_str(resp.get("taskId"))
}

pub fn normalize_code(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "0000".into(),
        Some(Value::String(s)) if s.is_empty() => "0000".into(),
        Some(Value::Bool(false)) => "0000".into(),
        Some(Value::Number(n)) if n.as_f64() == Some(0.0) => "0000".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(true)) => "true".into(),
        _ => "0000".into(),
    }
}

pub fn parse_business_response(status: u16, raw: &[u8], scene: &str) -> Result<Value, ApiError> {
    let text = String::from_utf8_lossy(raw);
    let obj: Value = serde_json::from_str(&text).map_err(|_| {
        let safe = scrub_secrets(&text.chars().take(200).collect::<String>());
        ApiError::business(format!("响应非 JSON (HTTP {status}): {safe}"))
    })?;
    if !obj.is_object() {
        return Err(ApiError::business(format!("响应 JSON 结构异常 (HTTP {status})")));
    }
    let code = normalize_code(obj.get("code"));
    if status != 200 || obj.get("success") == Some(&Value::Bool(false)) || !["0000", "0", "S_OK"].contains(&code.as_str()) {
        let msg = [v_str(obj.get("message")), v_str(obj.get("desc")), format!("HTTP {status} / code={code}")]
            .into_iter().find(|s| !s.is_empty()).unwrap();
        let prefix = if scene.is_empty() { "ERR_API:".to_string() } else { format!("ERR_API:{scene}失败：") };
        return Err(ApiError::business(format!("{prefix}{msg}")));
    }
    Ok(obj)
}

fn scrub_secrets(s: &str) -> String {
    regex::Regex::new(r"Basic\s+[A-Za-z0-9+/=]{8,}").unwrap()
        .replace_all(s, "Basic ***").to_string()
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(s)) => !s.is_empty(),
        _ => true,
    }
}

pub fn posix_basename(p: &str) -> String {
    p.rsplit('/').next().unwrap_or("").to_string()
}

pub fn posix_join(a: &str, b: &str) -> String {
    if b.starts_with('/') { return b.to_string(); }
    if a.is_empty() { return b.to_string(); }
    format!("{}/{}", a.trim_end_matches('/'), b)
}

fn split_share_folder(folder_id: &str) -> (String, Option<String>, Option<String>) {
    if folder_id.contains('|') {
        let parts: Vec<&str> = folder_id.split('|').collect();
        let ca = parts.last().copied().unwrap_or("").to_string();
        if parts.len() >= 3 {
            return (ca, Some(parts[0].to_string()), Some(parts[1..parts.len() - 1].join("|")));
        }
        return (ca, None, None);
    }
    (if folder_id.is_empty() { "root".into() } else { folder_id.to_string() }, None, None)
}

fn quota_from_mb(total_mb: f64, free_mb: f64) -> Quota {
    Quota {
        total: (total_mb * 1048576.0).max(0.0) as u64,
        free: (free_mb * 1048576.0).max(0.0) as u64,
        used: ((total_mb - free_mb).max(0.0) * 1048576.0) as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::quota_from_mb;

    #[test]
    fn quota_used_keeps_sub_mb_precision() {
        // 旧实现先把 total_mb - free_mb 截断成整数 MB 后才乘 1048576，丢失亚 MB 用量。
        let q = quota_from_mb(10.5, 9.25);
        assert_eq!(q.total - q.free, q.used);
        assert_eq!(q.used, (1.25 * 1048576.0) as u64);
        assert_eq!(quota_from_mb(1.0, 2.0).used, 0);
    }
}
