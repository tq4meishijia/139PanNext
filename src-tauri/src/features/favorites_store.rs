//! F13 本机收藏 / 标签：与云盘协议完全解耦的纯本地模块。
//!
//! 设计边界（务必如实对外说明）：
//! - 仅持久化到应用数据目录下的 `favorites.json`，**不访问网络、不调用任何云盘写接口、不跨设备同步**；
//! - 官方网页公开静态资源（2026-12-26 匿名只读探测：`app.bb3a2ae2.js` + 63 个 chunk）中未发现
//!   `starred` / `userTags` / 星标 / 标签写端点，因此这里不伪装成云端收藏；
//! - 云盘列表响应里的 `starred` / `starredAt` / `userTags` 只在 `FileItem` 上作为只读“云端标记”透出，
//!   由前端单独展示，不写回本文件、也不与本机收藏/标签合并。
//!
//! 隔离键：`normalize_account(account) | domain | effective_cloud_id(domain, cloud_id)`。
//! - `account` 来自后端 `AppState::status().account`（完整账号，非脱敏值；为空时归入 `__anonymous__`）；
//! - `personal_new` / `personal` 域忽略 cloudId；`family` / `group` 域按 cloudId 再分桶；
//! - `share` 是分享浏览视图，不支持本机收藏/标签（报 `ERR_FAVORITES_DOMAIN`）。
//!
//! 孤儿策略：文件被删除、移动、重命名后，收藏与标签仍按 `fileId` 保留（移动/重命名不影响 fileId；
//! 删除后记录成为“孤儿”，不自动销毁，便于回收站恢复或重新收藏时保留历史标签）。用户可以取消收藏、
//! 逐文件移除标签、重命名/删除标签；删除标签会同步清理所有 `fileTags` 引用。
//!
//! 持久化容错：写入走同目录临时文件 + `sync_all` + 原子 rename；读取遇到非法 JSON / 未知 schema 版本
//! 时先备份为 `favorites.json.corrupt-<ms>` / `favorites.json.unsupported-<ms>`，再以空数据恢复，
//! 不会静默丢弃现场（备份文件保留供人工修复）。文件里不保存任何凭据、token 或 cookie。

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const FAVORITES_FILENAME: &str = "favorites.json";
pub const FAVORITES_SCHEMA_VERSION: u32 = 1;
/// 标签显示名最大字符数（按 Unicode 标量计数，不是字节）。
pub const MAX_TAG_NAME_CHARS: usize = 24;
/// 单个文件最多关联的标签数。
pub const MAX_TAGS_PER_FILE: usize = 20;
/// 单个桶（账号 × 域）最多标签数。
pub const MAX_TAGS_PER_BUCKET: usize = 200;
pub const MAX_FILE_ID_CHARS: usize = 256;
pub const MAX_FILE_NAME_CHARS: usize = 512;
pub const MAX_DIR_PATH_CHARS: usize = 2048;
pub const ANONYMOUS_ACCOUNT: &str = "__anonymous__";

pub const ERR_FAVORITES_DOMAIN: &str = "ERR_FAVORITES_DOMAIN";
pub const ERR_FAVORITES_IO: &str = "ERR_FAVORITES_IO";
pub const ERR_FAVORITES_TAG_DUPLICATE: &str = "ERR_FAVORITES_TAG_DUPLICATE";
pub const ERR_PARAM: &str = "ERR_PARAM";
pub const ERR_NOT_FOUND: &str = "ERR_NOT_FOUND";

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn next_tag_id(now_ms: i64) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("t{:x}_{:x}", now_ms.max(0), n)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TagDef {
    pub id: String,
    pub name: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteEntry {
    pub file_id: String,
    pub name: String,
    pub is_dir: bool,
    /// 收藏时所在目录的路径（仅用于展示/跳转提示，不参与同步）。
    pub dir_path: String,
    pub favorited_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Bucket {
    /// fileId -> 收藏条目
    pub favorites: BTreeMap<String, FavoriteEntry>,
    /// 标签定义（id 稳定，重命名不换 id）
    pub tags: Vec<TagDef>,
    /// fileId -> 有序标签 id 列表
    pub file_tags: BTreeMap<String, Vec<String>>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FavoritesFile {
    pub version: u32,
    #[serde(default)]
    pub buckets: BTreeMap<String, Bucket>,
}

impl Default for FavoritesFile {
    fn default() -> Self {
        Self { version: FAVORITES_SCHEMA_VERSION, buckets: BTreeMap::new() }
    }
}

impl FavoritesFile {
    pub fn bucket(&self, key: &str) -> Bucket {
        self.buckets.get(key).cloned().unwrap_or_default()
    }
    pub fn bucket_mut(&mut self, key: &str) -> &mut Bucket {
        self.buckets.entry(key.to_string()).or_default()
    }
}

impl Bucket {
    pub fn touch(&mut self, now_ms: i64) {
        self.updated_at = now_ms;
    }
    pub fn is_empty(&self) -> bool {
        self.favorites.is_empty() && self.tags.is_empty() && self.file_tags.is_empty()
    }
    /// 按规范化后的名字（trim + 小写）查找标签。
    pub fn find_tag_by_name(&self, name: &str) -> Option<&TagDef> {
        let key = tag_key(name);
        self.tags.iter().find(|t| tag_key(&t.name) == key)
    }
    pub fn find_tag(&self, tag_id: &str) -> Option<&TagDef> {
        self.tags.iter().find(|t| t.id == tag_id)
    }
    pub fn is_favorite(&self, file_id: &str) -> bool {
        self.favorites.contains_key(file_id)
    }
    pub fn file_tag_ids(&self, file_id: &str) -> Vec<String> {
        self.file_tags.get(file_id).cloned().unwrap_or_default()
    }
}

// ───────────────────────── 账号 / 域 / 桶 key ─────────────────────────

/// 账号 key：trim + 小写；空账号统一归入 `__anonymous__`。
/// 多账号（F07）接入时，调用方把“当前账号的完整账号”传给本函数即可获得稳定隔离键。
pub fn normalize_account(account: &str) -> String {
    let a = account.trim().to_lowercase();
    if a.is_empty() {
        ANONYMOUS_ACCOUNT.to_string()
    } else {
        a
    }
}

/// 校验并返回规范域名。分享浏览域 `share` 明确拒绝。
pub fn normalize_domain(domain: &str) -> Result<&'static str, String> {
    match domain.trim() {
        "" | "personal_new" => Ok("personal_new"),
        "personal" => Ok("personal"),
        "family" => Ok("family"),
        "group" => Ok("group"),
        "share" => Err(format!("{ERR_FAVORITES_DOMAIN}:分享浏览视图不支持本机收藏与标签")),
        other => Err(format!("{ERR_FAVORITES_DOMAIN}:不支持的存储域：{other}")),
    }
}

pub fn effective_cloud_id(domain: &str, cloud_id: &str) -> String {
    match domain {
        "family" | "group" => cloud_id.trim().to_string(),
        _ => String::new(),
    }
}

/// 桶 key：`account | domain | cloudId`。account 做规范化，域做白名单校验。
pub fn bucket_key(account: &str, domain: &str, cloud_id: &str) -> Result<String, String> {
    let d = normalize_domain(domain)?;
    let cid = effective_cloud_id(d, cloud_id);
    Ok(format!("{}|{}|{}", normalize_account(account), d, cid))
}

// ───────────────────────── 标签名规范化 ─────────────────────────

/// 标签 key：trim + 小写（用于同名去重与查找，不用于展示）。
pub fn tag_key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// 规范化标签名：
/// - 首尾空白去掉，连续空白（含制表符/换行/全角空格）折叠为单个 ASCII 空格；
/// - 其余控制字符（NUL、BEL、ESC、DEL 等 `char::is_control` 且非空白）拒绝；
/// - 其余特殊字符（`#`、`/`、`🎉`、emoji、引号、`<script>` 文本等）按普通文本保留，
///   UI 一律以文本插值渲染，不解析为 HTML；
/// - 非空且按字符数不超过 [`MAX_TAG_NAME_CHARS`]。
pub fn normalize_tag_name(raw: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
        } else if ch.is_control() {
            return Err(format!("{ERR_PARAM}:标签名不能包含控制字符"));
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    if out.is_empty() {
        return Err(format!("{ERR_PARAM}:标签名不能为空"));
    }
    let count = out.chars().count();
    if count > MAX_TAG_NAME_CHARS {
        return Err(format!(
            "{ERR_PARAM}:标签名最多 {MAX_TAG_NAME_CHARS} 个字符（当前 {count} 个）"
        ));
    }
    Ok(out)
}

// ───────────────────────── 收藏切换 ─────────────────────────

fn validate_file_id(raw: &str) -> Result<&str, String> {
    let id = raw.trim();
    if id.is_empty() {
        return Err(format!("{ERR_PARAM}:文件 ID 不能为空"));
    }
    if id.chars().any(|c| c.is_control()) {
        return Err(format!("{ERR_PARAM}:文件 ID 不能包含控制字符"));
    }
    if id.chars().count() > MAX_FILE_ID_CHARS {
        return Err(format!("{ERR_PARAM}:文件 ID 过长（最多 {MAX_FILE_ID_CHARS} 个字符）"));
    }
    Ok(id)
}

fn clip_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn normalize_entry_name(name: &str, file_id: &str) -> String {
    let n = name.trim();
    if n.is_empty() {
        file_id.to_string()
    } else if n.chars().any(|c| c.is_control()) {
        // 名称只用于展示/回填，控制字符替换为空格，不单独报错。
        clip_chars(&n.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>(), MAX_FILE_NAME_CHARS)
    } else {
        clip_chars(n, MAX_FILE_NAME_CHARS)
    }
}

fn normalize_dir_path(path: &str) -> String {
    let p = path.trim();
    if p.is_empty() {
        "/".to_string()
    } else if p.chars().any(|c| c.is_control()) {
        clip_chars(&p.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>(), MAX_DIR_PATH_CHARS)
    } else {
        clip_chars(p, MAX_DIR_PATH_CHARS)
    }
}

/// 设/取消收藏（幂等）：
/// - `starred=true` 且已收藏：不改 `favoritedAt`，返回 `Ok(false)`（无变更）；
/// - `starred=true` 且未收藏：写入条目，返回 `Ok(true)`；
/// - `starred=false` 且未收藏：返回 `Ok(false)`；
/// - `starred=false` 且已收藏：删除收藏条目（**不清除该文件的标签**），返回 `Ok(true)`。
pub fn set_favorite(
    bucket: &mut Bucket,
    file_id: &str,
    name: &str,
    is_dir: bool,
    dir_path: &str,
    starred: bool,
    now_ms: i64,
) -> Result<bool, String> {
    let fid = validate_file_id(file_id)?;
    if starred {
        if bucket.favorites.contains_key(fid) {
            return Ok(false);
        }
        bucket.favorites.insert(
            fid.to_string(),
            FavoriteEntry {
                file_id: fid.to_string(),
                name: normalize_entry_name(name, fid),
                is_dir,
                dir_path: normalize_dir_path(dir_path),
                favorited_at: now_ms,
            },
        );
        bucket.touch(now_ms);
        Ok(true)
    } else {
        let removed = bucket.favorites.remove(fid).is_some();
        if removed {
            bucket.touch(now_ms);
        }
        Ok(removed)
    }
}

// ───────────────────────── 标签增删改 ─────────────────────────

/// 创建标签（同名去重：规范化后同名直接返回已有标签，不产生重复）。
pub fn create_tag(bucket: &mut Bucket, name: &str, now_ms: i64) -> Result<TagDef, String> {
    let name = normalize_tag_name(name)?;
    if let Some(existing) = bucket.find_tag_by_name(&name) {
        return Ok(existing.clone());
    }
    if bucket.tags.len() >= MAX_TAGS_PER_BUCKET {
        return Err(format!("{ERR_PARAM}:标签数量已达上限（最多 {MAX_TAGS_PER_BUCKET} 个）"));
    }
    let tag = TagDef { id: next_tag_id(now_ms), name, created_at: now_ms };
    bucket.tags.push(tag.clone());
    bucket.touch(now_ms);
    Ok(tag)
}

/// 重命名标签：
/// - 目标标签不存在 → `ERR_NOT_FOUND`；
/// - 与其它标签同名（规范化后，忽略大小写与首尾/连续空白）→ `ERR_FAVORITES_TAG_DUPLICATE`；
/// - 改成自身原名（仅大小写/空白变化）→ 成功并更新展示名；
/// - 标签 id 不变，`fileTags` 关联自动跟随。
pub fn rename_tag(bucket: &mut Bucket, tag_id: &str, new_name: &str, now_ms: i64) -> Result<TagDef, String> {
    let name = normalize_tag_name(new_name)?;
    let key = tag_key(&name);
    let idx = bucket
        .tags
        .iter()
        .position(|t| t.id == tag_id)
        .ok_or_else(|| format!("{ERR_NOT_FOUND}:标签不存在或已删除"))?;
    if let Some(other) = bucket.tags.iter().find(|t| t.id != tag_id && tag_key(&t.name) == key) {
        return Err(format!("{ERR_FAVORITES_TAG_DUPLICATE}:已存在同名标签「{}」", other.name));
    }
    let old = bucket.tags[idx].name.clone();
    bucket.tags[idx].name = name;
    if old != bucket.tags[idx].name {
        bucket.touch(now_ms);
    }
    Ok(bucket.tags[idx].clone())
}

/// 删除标签（幂等）：移除标签定义，并从所有文件上摘掉该标签 id；空 `fileTags` 条目一并清掉。
/// 返回是否发生变更；标签不存在返回 `Ok(false)`。
pub fn delete_tag(bucket: &mut Bucket, tag_id: &str, now_ms: i64) -> Result<bool, String> {
    let before = bucket.tags.len();
    bucket.tags.retain(|t| t.id != tag_id);
    let mut changed = bucket.tags.len() != before;
    let file_ids: Vec<String> = bucket.file_tags.keys().cloned().collect();
    for fid in file_ids {
        let Some(ids) = bucket.file_tags.get(&fid) else { continue };
        let kept: Vec<String> = ids.iter().filter(|id| id.as_str() != tag_id).cloned().collect();
        if kept.len() != ids.len() {
            changed = true;
            if kept.is_empty() {
                bucket.file_tags.remove(&fid);
            } else {
                bucket.file_tags.insert(fid, kept);
            }
        }
    }
    if changed {
        bucket.touch(now_ms);
    }
    Ok(changed)
}

/// 覆盖设置某文件的标签集合（幂等）：
/// - 忽略空白/重复 id，保留首次出现顺序；
/// - 任一 id 不存在 → `ERR_NOT_FOUND`，此时不产生任何修改（先校验后落盘）；
/// - 超过 [`MAX_TAGS_PER_FILE`] → `ERR_PARAM`；
/// - 空集合等价于移除该文件的全部标签（清除 `fileTags` 条目）。
/// 返回是否发生变更。
pub fn set_file_tags(bucket: &mut Bucket, file_id: &str, tag_ids: &[String], now_ms: i64) -> Result<bool, String> {
    let fid = validate_file_id(file_id)?;
    let mut out: Vec<String> = Vec::new();
    for raw in tag_ids {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        if !bucket.tags.iter().any(|t| t.id == id) {
            return Err(format!("{ERR_NOT_FOUND}:标签不存在或已删除"));
        }
        if !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
    }
    if out.len() > MAX_TAGS_PER_FILE {
        return Err(format!("{ERR_PARAM}:每个文件最多添加 {MAX_TAGS_PER_FILE} 个标签"));
    }
    let prev = bucket.file_tags.get(fid).cloned().unwrap_or_default();
    if prev == out {
        return Ok(false);
    }
    if out.is_empty() {
        bucket.file_tags.remove(fid);
    } else {
        bucket.file_tags.insert(fid.to_string(), out);
    }
    bucket.touch(now_ms);
    Ok(true)
}

/// 给文件追加一个标签（已存在则幂等不变更）。
pub fn add_file_tag(bucket: &mut Bucket, file_id: &str, tag_id: &str, now_ms: i64) -> Result<bool, String> {
    let mut ids = bucket.file_tag_ids(file_id.trim());
    if ids.iter().any(|x| x == tag_id) {
        return Ok(false);
    }
    ids.push(tag_id.to_string());
    set_file_tags(bucket, file_id, &ids, now_ms)
}

/// 从文件移除一个标签（不存在则幂等不变更）。
pub fn remove_file_tag(bucket: &mut Bucket, file_id: &str, tag_id: &str, now_ms: i64) -> Result<bool, String> {
    let ids = bucket.file_tag_ids(file_id.trim());
    if !ids.iter().any(|x| x == tag_id) {
        return Ok(false);
    }
    let kept: Vec<String> = ids.into_iter().filter(|x| x != tag_id).collect();
    set_file_tags(bucket, file_id, &kept, now_ms)
}

// ───────────────────────── 读时清洗 / 持久化 ─────────────────────────

/// 读时清洗不变量；返回是否有变更。用于修复手改/中断导致的悬空引用：
/// - 标签名重新规范化，丢弃非法或与前面重复的标签定义；
/// - 文件→标签引用只保留仍存在的标签 id，去重、截断到上限，空列表删除；
/// - 收藏条目 fileId 以 key 为准。
pub fn sanitize(data: &mut FavoritesFile) -> bool {
    let mut changed = false;
    if data.version != FAVORITES_SCHEMA_VERSION {
        data.version = FAVORITES_SCHEMA_VERSION;
        changed = true;
    }
    for bucket in data.buckets.values_mut() {
        // 标签定义
        let mut tags: Vec<TagDef> = Vec::new();
        let mut seen_names: Vec<String> = Vec::new();
        let mut seen_ids: Vec<String> = Vec::new();
        for t in bucket.tags.drain(..) {
            let id = t.id.trim().to_string();
            if id.is_empty() || seen_ids.iter().any(|x| x == &id) {
                changed = true;
                continue;
            }
            let Ok(name) = normalize_tag_name(&t.name) else {
                changed = true;
                continue;
            };
            let key = tag_key(&name);
            if seen_names.iter().any(|x| x == &key) {
                changed = true;
                continue;
            }
            seen_ids.push(id.clone());
            seen_names.push(key);
            if name != t.name {
                changed = true;
            }
            tags.push(TagDef { id, name, created_at: t.created_at });
            if tags.len() > MAX_TAGS_PER_BUCKET {
                // 超出上限的标签定义被丢弃（对应用处由下面的引用清洗兜底）。
                changed = true;
            }
        }
        tags.truncate(MAX_TAGS_PER_BUCKET);
        // 重新计算“存活的标签 id”（截断后）
        let valid_ids: Vec<String> = tags.iter().map(|t| t.id.clone()).collect();
        // 先清洗引用，避免丢弃已截断定义后仍被引用
        let file_ids: Vec<String> = bucket.file_tags.keys().cloned().collect();
        for fid in file_ids {
            let Some(ids) = bucket.file_tags.get(&fid) else { continue };
            let mut cleaned: Vec<String> = Vec::new();
            for id in ids {
                let id = id.trim();
                if valid_ids.iter().any(|x| x == id) && !cleaned.iter().any(|x| x == id) {
                    cleaned.push(id.to_string());
                    if cleaned.len() >= MAX_TAGS_PER_FILE {
                        break;
                    }
                }
            }
            if &cleaned != ids {
                changed = true;
            }
            if cleaned.is_empty() || fid.trim().is_empty() {
                bucket.file_tags.remove(&fid);
                changed = true;
            } else {
                bucket.file_tags.insert(fid, cleaned);
            }
        }
        bucket.tags = tags;
        // 收藏条目：去掉空 key；fileId 字段对齐 key。
        let fav_keys: Vec<String> = bucket.favorites.keys().cloned().collect();
        for key in fav_keys {
            let Some(mut entry) = bucket.favorites.remove(&key) else { continue };
            if key.trim().is_empty() {
                changed = true;
                continue;
            }
            if entry.file_id != key {
                entry.file_id = key.clone();
                changed = true;
            }
            bucket.favorites.insert(key, entry);
        }
    }
    let before = data.buckets.len();
    data.buckets.retain(|k, b| !k.trim().is_empty() && !b.is_empty());
    if data.buckets.len() != before { changed = true; }
    changed
}

/// 读取结果：是否从损坏/不兼容文件恢复、备份路径（用于日志/诊断，不含敏感信息）。
#[derive(Debug, Clone)]
pub struct LoadedFavorites {
    pub data: FavoritesFile,
    pub recovered_from_corruption: bool,
    /// 读取时 sanitize 是否做了修复（调用方可据此落盘）。
    pub sanitized: bool,
    pub backup_path: Option<PathBuf>,
}

fn backup_corrupt(path: &Path, tag: &str) -> Option<PathBuf> {
    let stamp = now_ms();
    let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or(FAVORITES_FILENAME);
    let bak = path.with_file_name(format!("{fname}.{tag}-{stamp}"));
    fs::rename(path, &bak).or_else(|_| fs::copy(path, &bak).map(|_| ())).ok().map(|_| bak)
}

/// 读取本机收藏文件：
/// - 文件不存在 → 默认空数据；
/// - 非法 JSON / 未知 `version` / 读失败 → 先备份原文件，再返回默认空数据并标记 `recovered_from_corruption`；
/// - 正常读取后做 [`sanitize`] 清洗（调用方若需落盘可比较前后或按需保存）。
pub fn load(path: &Path) -> LoadedFavorites {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return LoadedFavorites { data: FavoritesFile::default(), recovered_from_corruption: false, sanitized: false, backup_path: None };
        }
        Err(_) => {
            return LoadedFavorites { data: FavoritesFile::default(), recovered_from_corruption: false, sanitized: false, backup_path: None };
        }
    };
    match serde_json::from_str::<FavoritesFile>(&raw) {
        Ok(mut data) if data.version == FAVORITES_SCHEMA_VERSION => {
            let sanitized = sanitize(&mut data);
            LoadedFavorites { data, recovered_from_corruption: false, sanitized, backup_path: None }
        }
        Ok(_) => {
            let backup_path = backup_corrupt(path, "unsupported");
            LoadedFavorites { data: FavoritesFile::default(), recovered_from_corruption: true, sanitized: false, backup_path }
        }
        Err(_) => {
            let backup_path = backup_corrupt(path, "corrupt");
            LoadedFavorites { data: FavoritesFile::default(), recovered_from_corruption: true, sanitized: false, backup_path }
        }
    }
}

/// 原子写入：同目录临时文件 → `sync_all` → rename 覆盖目标；失败清理临时文件。
/// （Windows 上 `std::fs::rename` 映射到 MoveFileEx(MOVEFILE_REPLACE_EXISTING)，可覆盖已有文件。）
pub fn save(path: &Path, data: &FavoritesFile) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir).map_err(|e| format!("{ERR_FAVORITES_IO}:创建收藏目录失败：{e}"))?;
        }
    }
    let bytes = serde_json::to_vec_pretty(data).map_err(|e| format!("{ERR_FAVORITES_IO}:序列化本机收藏失败：{e}"))?;
    atomic_write(path, &bytes).map_err(|e| format!("{ERR_FAVORITES_IO}:写入本机收藏失败：{e}"))
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or(FAVORITES_FILENAME);
    let tmp = parent.join(format!(
        ".{fname}.tmp-{}-{}-{}",
        std::process::id(),
        now_ms(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn tag_name_rules() {
        assert_eq!(normalize_tag_name("  工作  ").unwrap(), "工作");
        assert_eq!(normalize_tag_name("a\t\n   b").unwrap(), "a b");
        assert_eq!(normalize_tag_name("a\u{3000}b").unwrap(), "a b");
        assert!(normalize_tag_name("   ").is_err());
        assert!(normalize_tag_name("").is_err());
        assert!(normalize_tag_name("a\u{0007}b").is_err());
        assert!(normalize_tag_name(&"字".repeat(MAX_TAG_NAME_CHARS)).is_ok());
        assert!(normalize_tag_name(&"字".repeat(MAX_TAG_NAME_CHARS + 1)).is_err());
        // emoji 按 1 个标量计数：24 个 emoji 合法
        assert_eq!(normalize_tag_name(&"🎉".repeat(24)).unwrap().chars().count(), 24);
        assert!(normalize_tag_name(&"🎉".repeat(25)).is_err());
    }

    #[test]
    fn special_chars_are_plain_text() {
        let mut b = Bucket::default();
        let t = create_tag(&mut b, "  <script> #1/2 \"q\" & * ", 1).unwrap();
        assert!(t.name.starts_with("<script>"));
        assert!(set_file_tags(&mut b, "f1", &[t.id.clone()], 2).unwrap());
        assert_eq!(b.file_tags["f1"], vec![t.id]);
    }

    #[test]
    fn bucket_key_isolation() {
        assert_eq!(bucket_key(" 13800138000 ", "personal_new", "ignored").unwrap(), "13800138000|personal_new|");
        assert_eq!(bucket_key("A@B.com", "family", " cid ").unwrap(), "a@b.com|family|cid");
        assert_eq!(bucket_key("", "personal", "").unwrap(), format!("{ANONYMOUS_ACCOUNT}|personal|"));
        assert!(bucket_key("a", "share", "").unwrap_err().starts_with(ERR_FAVORITES_DOMAIN));
        assert!(bucket_key("a", "weird", "").unwrap_err().starts_with(ERR_FAVORITES_DOMAIN));
        // 同名不同域、同域不同 cloudId、不同账号、大小写账号
        let a = bucket_key("u", "family", "c1").unwrap();
        let b = bucket_key("u", "family", "c2").unwrap();
        let c = bucket_key("u", "group", "c1").unwrap();
        let d = bucket_key("U", "family", "c1").unwrap();
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(a, d);
        assert_ne!(bucket_key("u1", "personal_new", "").unwrap(), bucket_key("u2", "personal_new", "").unwrap());
    }

    #[test]
    fn tag_id_unique_same_ms() {
        let mut b = Bucket::default();
        let a = create_tag(&mut b, "x", 1000).unwrap();
        let c = create_tag(&mut b, "y", 1000).unwrap();
        assert_ne!(a.id, c.id);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target").join("f13-favorites-test-tmp").join(format!(
            "pannext-f13-{tag}-{}-{}-{}",
            std::process::id(),
            now_ms(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn favorite_toggle_is_idempotent_and_keeps_tags() {
        let mut b = Bucket::default();
        // 首次收藏 → changed=true，记录收藏时间与展示快照
        assert!(set_favorite(&mut b, "f1", "报告.docx", false, "/文档", true, 111).unwrap());
        let entry = b.favorites.get("f1").unwrap().clone();
        assert_eq!(entry.favorited_at, 111);
        assert_eq!(entry.name, "报告.docx");
        assert_eq!(entry.dir_path.as_str(), "/文档");
        // 重复收藏 → 幂等 false，不改 favorited_at / 名称
        assert!(!set_favorite(&mut b, "f1", "改名后.docx", false, "/", true, 222).unwrap());
        assert_eq!(b.favorites["f1"].favorited_at, 111);
        assert_eq!(b.favorites["f1"].name, "报告.docx");
        // 打标签后取消收藏：取消幂等且不清标签
        let t = create_tag(&mut b, "工作", 120).unwrap();
        set_file_tags(&mut b, "f1", &[t.id.clone()], 130).unwrap();
        assert!(set_favorite(&mut b, "f1", "报告.docx", false, "/文档", false, 140).unwrap());
        assert!(!b.is_favorite("f1"));
        assert!(!set_favorite(&mut b, "f1", "报告.docx", false, "/文档", false, 141).unwrap());
        assert_eq!(b.file_tag_ids("f1"), vec![t.id.clone()]);
        // 未收藏过的条目取消 → 幂等 false
        assert!(!set_favorite(&mut b, "nope", "x", false, "", false, 142).unwrap());
        // 文件夹也可收藏
        assert!(set_favorite(&mut b, "d1", "相册", true, "/", true, 150).unwrap());
        assert!(b.favorites["d1"].is_dir);
    }

    #[test]
    fn tag_lifecycle_rename_delete_boundaries() {
        let mut b = Bucket::default();
        let work = create_tag(&mut b, "工作", 10).unwrap();
        // 同名（trim + 大小写不敏感）去重：返回已有标签，不新增
        let again = create_tag(&mut b, " 工作 ", 11).unwrap();
        assert_eq!(again.id, work.id);
        let home = create_tag(&mut b, "Home", 12).unwrap();
        assert_eq!(b.tags.len(), 2);
        assert_eq!(create_tag(&mut b, "home", 13).unwrap().id, home.id);
        // 改名 trim + 保留 id；撞名报错且不修改
        let renamed = rename_tag(&mut b, &home.id, "  家  ", 20).unwrap();
        assert_eq!(renamed.id, home.id);
        assert_eq!(renamed.name, "家");
        assert_eq!(b.find_tag_by_name(" 家 ").unwrap().id, home.id);
        let err = rename_tag(&mut b, &home.id, " 工作 ", 21).unwrap_err();
        assert!(err.starts_with(ERR_FAVORITES_TAG_DUPLICATE));
        assert_eq!(b.find_tag(&home.id).unwrap().name, "家");
        // 改回自身大小写不算撞名
        assert_eq!(rename_tag(&mut b, &home.id, "家", 22).unwrap().name, "家");
        // 校验失败（空/控制字符/超长）不改名
        assert!(rename_tag(&mut b, &home.id, "  ", 23).unwrap_err().starts_with(ERR_PARAM));
        assert!(rename_tag(&mut b, &home.id, &"x".repeat(MAX_TAG_NAME_CHARS + 1), 24).unwrap_err().starts_with(ERR_PARAM));
        // 未知 id
        assert!(rename_tag(&mut b, "missing", "x", 25).unwrap_err().starts_with(ERR_NOT_FOUND));
        assert!(!delete_tag(&mut b, "missing", 26).unwrap());
        // 删除标签同时清理 fileTags 引用；重复删除幂等
        set_file_tags(&mut b, "f1", &[work.id.clone(), home.id.clone()], 30).unwrap();
        set_file_tags(&mut b, "f2", &[home.id.clone()], 31).unwrap();
        assert!(delete_tag(&mut b, &home.id, 32).unwrap());
        assert_eq!(b.file_tag_ids("f1"), vec![work.id.clone()]);
        assert!(!b.file_tags.contains_key("f2"));
        assert!(!delete_tag(&mut b, &home.id, 33).unwrap());
        assert_eq!(b.tags.len(), 1);
        // 删除后可重新创建同名标签（新 id）
        let home2 = create_tag(&mut b, "家", 34).unwrap();
        assert_ne!(home2.id, home.id);
    }

    #[test]
    fn set_file_tags_validation_dedupe_and_limits() {
        let mut b = Bucket::default();
        let a = create_tag(&mut b, "a", 1).unwrap();
        let c = create_tag(&mut b, "b", 2).unwrap();
        // 空串/空白忽略，重复 id 去重，保留首次出现顺序
        assert!(set_file_tags(&mut b, "f1", &[a.id.clone(), "  ".into(), c.id.clone(), a.id.clone(), c.id.clone()], 3).unwrap());
        assert_eq!(b.file_tag_ids("f1"), vec![a.id.clone(), c.id.clone()]);
        // 同一集合重复设置 → 无变化（幂等，不写脏）
        assert!(!set_file_tags(&mut b, "f1", &[a.id.clone(), c.id.clone()], 4).unwrap());
        // 未知标签 id 报错且原值保持不变
        assert!(set_file_tags(&mut b, "f1", &[a.id.clone(), "missing".into()], 5).unwrap_err().starts_with(ERR_NOT_FOUND));
        assert_eq!(b.file_tag_ids("f1"), vec![a.id.clone(), c.id.clone()]);
        // 超过单文件上限
        let mut many: Vec<String> = Vec::new();
        for i in 0..(MAX_TAGS_PER_FILE + 1) {
            let n = format!("t{i}");
            let t = create_tag(&mut b, &n, 6 + i as i64).unwrap();
            many.push(t.id);
        }
        let err = set_file_tags(&mut b, "f1", &many, 100).unwrap_err();
        assert!(err.starts_with(ERR_PARAM), "unexpected: {err}");
        assert_eq!(b.file_tag_ids("f1"), vec![a.id.clone(), c.id.clone()]);
        // 恰好上限合法
        assert!(set_file_tags(&mut b, "f1", &many[..MAX_TAGS_PER_FILE], 101).unwrap());
        assert_eq!(b.file_tag_ids("f1").len(), MAX_TAGS_PER_FILE);
        // 清空 → 移除条目；再清空幂等 false
        assert!(set_file_tags(&mut b, "f1", &[], 102).unwrap());
        assert!(!b.file_tags.contains_key("f1"));
        assert!(!set_file_tags(&mut b, "f1", &[], 103).unwrap());
        // 文件夹/不同 fileId 互不影响
        set_file_tags(&mut b, "d1", &[a.id.clone()], 104).unwrap();
        assert!(b.file_tags.contains_key("d1"));
        assert!(!b.file_tags.contains_key("f1"));
    }

    #[test]
    fn round_trip_persists_and_isolates_buckets() {
        let dir = temp_dir("roundtrip");
        let path = dir.join(FAVORITES_FILENAME);
        let k1 = bucket_key("13800138000", "personal_new", "").unwrap();
        let k2 = bucket_key("13800138000", "family", "c1").unwrap();
        let mut doc = FavoritesFile::default();
        // 同一 fileId 在不同账号/域桶里各自独立
        let mut b1 = Bucket::default();
        let t1 = create_tag(&mut b1, "工作", 10).unwrap();
        set_favorite(&mut b1, "same-file", "同一文件ID.txt", false, "/A", true, 11).unwrap();
        set_file_tags(&mut b1, "same-file", &[t1.id.clone()], 12).unwrap();
        let mut b2 = Bucket::default();
        let t2 = create_tag(&mut b2, "家庭", 20).unwrap();
        set_favorite(&mut b2, "same-file", "另一账号的同名ID.txt", false, "/B", true, 21).unwrap();
        set_file_tags(&mut b2, "same-file", &[t2.id.clone()], 22).unwrap();
        doc.buckets.insert(k1.clone(), b1);
        doc.buckets.insert(k2.clone(), b2);
        save(&path, &doc).unwrap();
        // 重启恢复：重新从磁盘读取
        let loaded = load(&path);
        assert!(!loaded.recovered_from_corruption);
        assert!(!loaded.sanitized);
        assert!(loaded.backup_path.is_none());
        assert_eq!(loaded.data, doc);
        let bucket1 = loaded.data.buckets.get(&k1).unwrap();
        let bucket2 = loaded.data.buckets.get(&k2).unwrap();
        assert_eq!(bucket1.find_tag_by_name("工作").unwrap().id, t1.id);
        assert_eq!(bucket2.find_tag_by_name("家庭").unwrap().id, t2.id);
        assert!(bucket1.find_tag_by_name("家庭").is_none());
        assert_eq!(bucket1.file_tag_ids("same-file"), vec![t1.id.clone()]);
        assert_eq!(bucket1.favorites["same-file"].dir_path.as_str(), "/A");
        assert_eq!(bucket2.favorites["same-file"].name, "另一账号的同名ID.txt");
        // 追加写入新数据后再次恢复：旧桶不受影响
        let mut doc2 = loaded.data;
        let b1 = doc2.buckets.get_mut(&k1).unwrap();
        // 文件重命名/移动后：按 fileId 取消收藏再收藏，旧标签仍挂在 fileId 上
        let before = b1.clone();
        set_favorite(b1, "same-file", "改名后的报告.txt", false, "/新目录", false, 30).unwrap();
        assert!(b1.file_tag_ids("same-file") == before.file_tag_ids("same-file"));
        set_favorite(b1, "same-file", "改名后的报告.txt", false, "/新目录", true, 31).unwrap();
        assert_eq!(b1.favorites["same-file"].name, "改名后的报告.txt");
        save(&path, &doc2).unwrap();
        let reloaded = load(&path).data;
        assert_eq!(reloaded.buckets[&k1].favorites["same-file"].dir_path.as_str(), "/新目录");
        assert_eq!(reloaded.buckets[&k2].favorites["same-file"].dir_path.as_str(), "/B");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_and_unsupported_files_are_backed_up_then_empty() {
        let dir = temp_dir("corrupt");
        let path = dir.join(FAVORITES_FILENAME);
        // 非法 JSON
        fs::write(&path, b"{ this is not json").unwrap();
        let loaded = load(&path);
        assert!(loaded.recovered_from_corruption);
        assert!(loaded.data.buckets.is_empty());
        assert_eq!(loaded.data.version, FAVORITES_SCHEMA_VERSION);
        let bak = loaded.backup_path.expect("corrupt backup path");
        assert!(bak.exists());
        assert!(bak.to_string_lossy().contains(".corrupt-"));
        assert_eq!(fs::read(&bak).unwrap(), b"{ this is not json");
        assert!(!path.exists(), "原文件应已移走，避免下次再触发恢复");
        // 不兼容的 schema version
        fs::write(&path, br#"{"version":99,"buckets":{}}"#).unwrap();
        let loaded2 = load(&path);
        assert!(loaded2.recovered_from_corruption);
        assert!(loaded2.data.buckets.is_empty());
        let bak2 = loaded2.backup_path.unwrap();
        assert!(bak2.to_string_lossy().contains(".unsupported-"));
        assert!(bak2.exists());
        // 恢复后可以正常写入新数据
        let mut b = Bucket::default();
        set_favorite(&mut b, "f", "n", false, "", true, 1).unwrap();
        let mut doc = loaded2.data;
        doc.buckets.insert("x|personal_new|".into(), b);
        save(&path, &doc).unwrap();
        let ok = load(&path);
        assert!(!ok.recovered_from_corruption);
        assert_eq!(ok.data.buckets["x|personal_new|"].favorites["f"].name, "n");
        // 不存在的文件 → 空数据且不报损坏
        let missing = load(&dir.join("not-there.json"));
        assert!(!missing.recovered_from_corruption);
        assert!(!missing.sanitized);
        assert!(missing.data.buckets.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitize_repairs_dangling_refs_and_duplicate_tags() {
        let mut doc = FavoritesFile::default();
        let mut b = Bucket::default();
        b.tags.push(TagDef { id: "t1".into(), name: " 工作 ".into(), created_at: 1 });
        // 重复标签（同 id 二次出现 + 同名不同 id）
        b.tags.push(TagDef { id: "t1".into(), name: "工作".into(), created_at: 2 });
        b.tags.push(TagDef { id: "t2".into(), name: "工作".into(), created_at: 3 });
        // 空名 / 超长标签被丢弃
        b.tags.push(TagDef { id: "t3".into(), name: "   ".into(), created_at: 4 });
        b.tags.push(TagDef { id: "t4".into(), name: "x".repeat(MAX_TAG_NAME_CHARS + 1), created_at: 5 });
        // 合法标签保留
        b.tags.push(TagDef { id: "t5".into(), name: " 家 ".into(), created_at: 6 });
        // fileTags：悬空引用、重复引用、以及全部悬空→删除条目；key 与 entry.file_id 不一致
        b.file_tags.insert("f1".into(), vec!["t1".into(), "missing".into(), "t2".into(), "t1".into(), "t5".into()]);
        b.file_tags.insert("f2".into(), vec!["t2".into()]);
        b.favorites.insert("f1".into(), FavoriteEntry { file_id: "other".into(), name: "a".into(), is_dir: false, dir_path: String::new(), favorited_at: 1 });
        b.favorites.insert("f3".into(), FavoriteEntry { file_id: "f3".into(), name: "空收藏".into(), is_dir: false, dir_path: String::new(), favorited_at: 2 });
        doc.buckets.insert("u|personal_new|".into(), b);
        doc.buckets.insert("empty|personal_new|".into(), Bucket::default());
        // 空白 key 的桶被丢弃
        doc.buckets.insert("  ".into(), Bucket::default());
        assert!(sanitize(&mut doc));
        assert!(!sanitize(&mut doc), "第二次 sanitize 应为幂等无变化");
        assert!(!doc.buckets.contains_key("  "));
        assert!(!doc.buckets.contains_key("empty|personal_new|"));
        let b = &doc.buckets["u|personal_new|"];
        let ids: Vec<&str> = b.tags.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["t1", "t5"], "保留首个同 id 标签，丢弃同名 t2 与非法名");
        assert_eq!(b.tags[0].name, "工作");
        assert_eq!(b.tags[1].name, "家");
        assert_eq!(b.file_tag_ids("f1"), vec!["t1".to_string(), "t5".to_string()]);
        assert!(!b.file_tags.contains_key("f2"));
        assert_eq!(b.favorites["f1"].file_id, "f1");
        assert!(b.favorites.contains_key("f3"), "无标签的收藏不应被清理");

        // 收藏条目 key 为空时丢弃；file_id 为空时同步为 key
        let mut doc2 = FavoritesFile::default();
        let mut b2 = Bucket::default();
        b2.favorites.insert("  ".into(), FavoriteEntry { file_id: " ".into(), name: "x".into(), is_dir: false, dir_path: String::new(), favorited_at: 1 });
        b2.favorites.insert("f9".into(), FavoriteEntry { file_id: String::new(), name: "y".into(), is_dir: false, dir_path: String::new(), favorited_at: 1 });
        doc2.buckets.insert("k".into(), b2);
        assert!(sanitize(&mut doc2));
        let b2 = &doc2.buckets["k"];
        assert!(!b2.favorites.contains_key("  "));
        assert_eq!(b2.favorites["f9"].file_id, "f9");
    }

    #[test]
    fn atomic_write_replaces_target_and_leaves_no_temp_files() {
        let dir = temp_dir("atomic");
        let path = dir.join(FAVORITES_FILENAME);
        // 首次创建目录 + 文件
        let nested = dir.join("a").join("b").join(FAVORITES_FILENAME);
        save(&nested, &FavoritesFile::default()).unwrap();
        assert!(nested.exists());
        atomic_write(&path, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        // 覆盖写入（比旧内容短也要完整替换，不残留旧字节）
        atomic_write(&path, b"second-longer-content").unwrap();
        atomic_write(&path, b"v3").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"v3");
        // 目录里只剩目标文件，无 .tmp 残留
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().any(|n| n == FAVORITES_FILENAME));
        assert!(names.iter().all(|n| !n.contains(".tmp-")), "unexpected temp files: {names:?}");
        // 目标路径是目录时原子写失败且不遗留临时文件
        let blocked = dir.join("blocked");
        fs::create_dir_all(&blocked).unwrap();
        assert!(atomic_write(&blocked, b"x").is_err());
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".tmp-"))
            .collect();
        assert!(leftovers.is_empty(), "unexpected temp files: {leftovers:?}");
        let _ = fs::remove_dir_all(&dir);
    }
}
