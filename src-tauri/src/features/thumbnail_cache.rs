//! F22-A：云端缩略图磁盘缓存。
//!
//! 设计要点：
//! - 缓存目录固定为 `<AppData>/cache/thumbnails`，文件名只由内容哈希（64 位 hex）派生，
//!   键 = sha256("v1" + fileId + updated + url)，因此文件名/URL 中的 `../`、`:` 等字符
//!   无法影响落盘路径（防路径穿越/文件名注入）。
//! - 先写同目录唯一临时文件 → `sync_all` → `rename` 原子替换完整文件；读缓存时校验大小、
//!   魔数与结构完整性（PNG IEND / JPEG EOI 等），损坏或截断的条目会被删除并回退为未命中。
//! - 容量上限（默认 256MB）+ TTL（默认 30 天，读取命中会刷新 mtime 实现 LRU）+ 启动/每小时清理。
//! - 目录不可写或缓存损坏时安全降级：仍返回本次下载的图片，只是不再落盘，不 panic。
//! - 下载仅允许 HTTPS + 白名单云盘域名（`139.com` / `10086.cn` 及其子域），禁止 userinfo 与
//!   非默认端口，重定向逐跳复用同一校验；不跟随到任意主机（防 SSRF）。
//! - 响应必须 2xx、图片 Content-Type、魔数与声明一致、≤5MB（Content-Length 预检 + 流式累计上限），
//!   空响应/失败不缓存（无负缓存）。
//! - 同一 key 的并发请求通过 per-key 异步锁串行化：第一个下载，其余等待后二次查盘复用结果。
//! - 任何错误文本都不包含 URL / 查询串 / token，也不记录日志。
//! - 返回给前端的是 `data:{mime};base64,...`（CSP `img-src` 已允许 `data:`，无需放宽 CSP）。

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use parking_lot::Mutex;
use reqwest::redirect::Policy;
use reqwest::Url;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex as AsyncMutex;

/// 单张缩略图响应体上限（5MB）。
pub const MAX_THUMBNAIL_BYTES: usize = 5 * 1024 * 1024;
/// 默认缓存容量上限（256MB）。
pub const DEFAULT_CACHE_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// 默认条目过期时间（30 天，滑动：命中即刷新 mtime）。
pub const DEFAULT_CACHE_TTL_SECS: u64 = 30 * 24 * 60 * 60;
/// 允许从云盘域名下载缩略图的主机后缀（含子域）。
pub const ALLOWED_THUMBNAIL_HOST_SUFFIXES: &[&str] = &["139.com", "10086.cn"];
/// 最大重定向次数。
const MAX_REDIRECTS: usize = 5;
/// 残留临时文件超过该时长视为垃圾。
const STALE_TMP_SECS: u64 = 60 * 60;
/// 周期清理间隔（秒）。
const MAINTENANCE_INTERVAL_SECS: u64 = 60 * 60;
const ENTRY_EXT: &str = "thumb";
const KEY_HEX_LEN: usize = 64;
const CACHE_VERSION: &[u8] = b"v1";
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const PNG_IEND_CHUNK: [u8; 12] = [0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82];

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 创建缓存时的可调项（测试用 `with_options` 注入小容量/短 TTL/本地回环）。
#[derive(Debug, Clone)]
pub struct ThumbnailCacheOptions {
    pub max_bytes: u64,
    pub ttl: Duration,
    /// 仅测试开启：允许 `http://127.0.0.1|localhost|[::1]:任意端口`，并禁用代理。
    pub allow_loopback_http: bool,
    pub user_agent: String,
}

impl Default for ThumbnailCacheOptions {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_CACHE_MAX_BYTES,
            ttl: Duration::from_secs(DEFAULT_CACHE_TTL_SECS),
            allow_loopback_http: false,
            user_agent: format!("139PanNext/{}", env!("CARGO_PKG_VERSION")),
        }
    }
}

/// 单张缩略图结果（返回给 UI 的是可直接放进 `<img src>` 的 data URL）。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailResult {
    pub data_url: String,
    pub mime_type: String,
    pub bytes: usize,
    /// true = 本次由磁盘缓存命中；false = 本次网络下载。
    pub cache_hit: bool,
}

/// 缓存统计（命中/下载/失效/容量等，供设置页展示）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailCacheStats {
    pub entries: u64,
    pub total_bytes: u64,
    pub max_bytes: u64,
    pub ttl_seconds: u64,
    pub hits: u64,
    pub misses: u64,
    pub downloads: u64,
    pub failures: u64,
    pub evictions: u64,
    pub expired_removed: u64,
    pub corrupted_removed: u64,
    pub dir_available: bool,
    pub last_cleanup_at_ms: i64,
}

/// 清空缓存结果。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailClearResult {
    pub removed_entries: u64,
    pub freed_bytes: u64,
}

/// 计算缓存键：`sha256("v1\0" + fileId + "\0" + updated + "\0" + url)` 的 64 位小写 hex。
/// 只要 fileId / updated / 缩略图 URL（含签名参数）任一变化，键就变化，旧条目自然失效。
pub fn cache_key(file_id: &str, updated: &str, url: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(CACHE_VERSION);
    hasher.update([0u8]);
    hasher.update(file_id.as_bytes());
    hasher.update([0u8]);
    hasher.update(updated.as_bytes());
    hasher.update([0u8]);
    hasher.update(url.as_bytes());
    hex::encode(hasher.finalize())
}

/// 仅接受 64 位小写 hex（缓存键的规范形式），其他任何形式都拒绝（防路径穿越）。
pub fn is_valid_cache_key(key: &str) -> bool {
    key.len() == KEY_HEX_LEN && key.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 校验缩略图 URL：生产只允许 HTTPS + 云盘域名白名单；
/// `allow_loopback_http`（测试）额外允许本机回环 HTTP。
pub fn validate_thumbnail_url(raw: &str, allow_loopback_http: bool) -> Result<(), String> {
    const INVALID: &str = "ERR_THUMB_URL_INVALID:缩略图地址无效";
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 4096 {
        return Err(INVALID.to_string());
    }
    let url = Url::parse(raw).map_err(|_| INVALID.to_string())?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(INVALID.to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| INVALID.to_string())?
        .to_ascii_lowercase();
    match url.scheme() {
        "https" => {
            // 非默认端口一律拒绝（URL 规范化后默认 443 的 port() 为 None）。
            if url.port().is_some() {
                return Err(INVALID.to_string());
            }
        }
        "http" if allow_loopback_http && is_loopback_host(&host) => return Ok(()),
        _ => {
            return Err("ERR_THUMB_URL_INVALID:缩略图地址必须使用 HTTPS".to_string());
        }
    }
    let allowed = ALLOWED_THUMBNAIL_HOST_SUFFIXES.iter().any(|suffix| {
        host == *suffix
            || (host.len() > suffix.len()
                && host.ends_with(suffix)
                && host.as_bytes()[host.len() - suffix.len() - 1] == b'.')
    });
    if !allowed {
        return Err("ERR_THUMB_URL_HOST:缩略图地址不在允许的云盘域名范围内".to_string());
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

/// 归一化响应 Content-Type（仅支持常见位图格式）。
pub fn normalize_content_type(raw: &str) -> Option<&'static str> {
    let essence = raw.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match essence.as_str() {
        "image/jpeg" | "image/jpg" | "image/pjpeg" => Some("image/jpeg"),
        "image/png" => Some("image/png"),
        "image/webp" => Some("image/webp"),
        "image/gif" => Some("image/gif"),
        "image/bmp" | "image/x-ms-bmp" => Some("image/bmp"),
        "image/avif" => Some("image/avif"),
        _ => None,
    }
}

/// 按魔数识别图片类型。
pub fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes[..8] == PNG_SIGNATURE {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("image/jpeg");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some("image/bmp");
    }
    if bytes.len() >= 12
        && &bytes[4..8] == b"ftyp"
        && (&bytes[8..12] == b"avif" || &bytes[8..12] == b"avis")
    {
        return Some("image/avif");
    }
    None
}

fn contains_within_tail(haystack: &[u8], needle: &[u8], tail_window: usize) -> bool {
    let start = haystack.len().saturating_sub(tail_window);
    haystack[start..].windows(needle.len()).any(|w| w == needle)
}

/// 粗略判断图片数据是否完整（用于识别被截断的响应或缓存文件）。
fn image_looks_complete(mime: &str, bytes: &[u8]) -> bool {
    match mime {
        "image/png" => contains_within_tail(bytes, &PNG_IEND_CHUNK, 64),
        "image/jpeg" => contains_within_tail(bytes, &[0xFF, 0xD9], 64),
        "image/gif" => bytes.last().copied() == Some(0x3B),
        "image/webp" => {
            bytes.len() >= 12 && {
                let riff_len = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
                riff_len.saturating_add(8) <= bytes.len()
            }
        }
        "image/bmp" => {
            bytes.len() >= 14 && {
                let bf_size = u32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]) as usize;
                bf_size <= bytes.len()
            }
        }
        "image/avif" => {
            bytes.len() >= 12 && {
                let box_len = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
                box_len >= 8 && box_len <= bytes.len()
            }
        }
        _ => false,
    }
}

/// 校验下载/缓存得到的图片载荷：非空、≤上限、Content-Type 受支持且与魔数一致、结构完整。
/// 返回实际图片 MIME。
pub fn validate_image_payload(content_type: &str, bytes: &[u8], max_bytes: usize) -> Result<&'static str, String> {
    if bytes.is_empty() {
        return Err("ERR_THUMB_EMPTY:缩略图内容为空".to_string());
    }
    if bytes.len() > max_bytes {
        return Err(format!(
            "ERR_THUMB_TOO_LARGE:缩略图超过 {} MB 大小上限",
            max_bytes / (1024 * 1024)
        ));
    }
    let declared = normalize_content_type(content_type)
        .ok_or_else(|| "ERR_THUMB_CONTENT_TYPE:缩略图响应不是受支持的图片类型".to_string())?;
    let detected = detect_image_mime(bytes)
        .ok_or_else(|| "ERR_THUMB_FORMAT:缩略图内容不是受支持的图片格式".to_string())?;
    if declared != detected {
        return Err("ERR_THUMB_FORMAT:缩略图内容与声明的图片类型不一致".to_string());
    }
    if !image_looks_complete(detected, bytes) {
        return Err("ERR_THUMB_FORMAT:缩略图数据不完整或已损坏".to_string());
    }
    Ok(detected)
}

fn to_data_url(mime: &str, bytes: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:{mime};base64,{b64}")
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn map_reqwest_err(err: reqwest::Error) -> String {
    // 注意：绝不使用 err 的 Display（其中包含完整 URL / 签名参数）。
    if err.is_timeout() {
        "ERR_THUMB_NETWORK:缩略图下载超时".to_string()
    } else if err.is_redirect() {
        "ERR_THUMB_NETWORK:缩略图地址重定向到不受信任的地址".to_string()
    } else if err.is_connect() {
        "ERR_THUMB_NETWORK:无法连接缩略图服务".to_string()
    } else {
        "ERR_THUMB_NETWORK:缩略图下载失败，请稍后重试".to_string()
    }
}

/// 下载并校验一张缩略图（不落盘）。返回 (bytes, 实际 MIME)。
async fn fetch_remote_image(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<(Vec<u8>, &'static str), String> {
    let mut resp = client
        .get(url)
        .header(
            reqwest::header::ACCEPT,
            "image/png,image/jpeg,image/webp,image/gif,image/bmp,image/avif",
        )
        .send()
        .await
        .map_err(map_reqwest_err)?;
    if !resp.status().is_success() {
        return Err(format!(
            "ERR_THUMB_HTTP:缩略图下载失败（HTTP {}）",
            resp.status().as_u16()
        ));
    }
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    if normalize_content_type(&content_type).is_none() {
        return Err("ERR_THUMB_CONTENT_TYPE:缩略图响应不是受支持的图片类型".to_string());
    }
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(format!(
                "ERR_THUMB_TOO_LARGE:缩略图超过 {} MB 大小上限",
                max_bytes / (1024 * 1024)
            ));
        }
    }
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(map_reqwest_err)? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!(
                "ERR_THUMB_TOO_LARGE:缩略图超过 {} MB 大小上限",
                max_bytes / (1024 * 1024)
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    let mime = validate_image_payload(&content_type, &buf, max_bytes)?;
    Ok((buf, mime))
}

/// 进程内缩略图缓存：磁盘 LRU + 同 key 并发去重 + 统计。
pub struct ThumbnailCache {
    dir: PathBuf,
    options: ThumbnailCacheOptions,
    client: reqwest::Client,
    inflight: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    hits: AtomicU64,
    misses: AtomicU64,
    downloads: AtomicU64,
    failures: AtomicU64,
    evictions: AtomicU64,
    expired_removed: AtomicU64,
    corrupted_removed: AtomicU64,
    last_cleanup_at_ms: AtomicU64,
    dir_available: AtomicBool,
}

impl ThumbnailCache {
    /// 生产入口：默认 256MB / 30 天 / 严格 HTTPS 白名单。
    pub fn new(cache_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self::with_options(cache_dir, ThumbnailCacheOptions::default()))
    }

    /// 可注入配置的构造（测试用）。
    pub fn with_options(dir: PathBuf, options: ThumbnailCacheOptions) -> Self {
        let allow_loopback = options.allow_loopback_http;
        let redirect_policy = Policy::custom(move |attempt| {
            if attempt.previous().len() >= MAX_REDIRECTS {
                return attempt.error("too many redirects");
            }
            match validate_thumbnail_url(attempt.url().as_str(), allow_loopback) {
                Ok(()) => attempt.follow(),
                Err(_) => attempt.error("thumbnail redirect target is not allowed"),
            }
        });
        let mut builder = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .redirect(redirect_policy)
            .user_agent(options.user_agent.clone());
        if allow_loopback {
            builder = builder.no_proxy();
        }
        let client = builder.build().unwrap_or_else(|_| reqwest::Client::new());
        let dir_available = fs::create_dir_all(&dir).is_ok();
        Self {
            dir,
            options,
            client,
            inflight: Mutex::new(HashMap::new()),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            downloads: AtomicU64::new(0),
            failures: AtomicU64::new(0),
            evictions: AtomicU64::new(0),
            expired_removed: AtomicU64::new(0),
            corrupted_removed: AtomicU64::new(0),
            last_cleanup_at_ms: AtomicU64::new(0),
            dir_available: AtomicBool::new(dir_available),
        }
    }

    fn entry_path(&self, key: &str) -> Option<PathBuf> {
        if !is_valid_cache_key(key) {
            return None;
        }
        Some(self.dir.join(format!("{key}.{ENTRY_EXT}")))
    }

    fn ensure_dir(&self) -> bool {
        if self.dir.is_dir() {
            return true;
        }
        let ok = fs::create_dir_all(&self.dir).is_ok();
        if !ok {
            self.dir_available.store(false, Ordering::Relaxed);
        }
        ok
    }

    fn remove_corrupted(&self, path: &Path) {
        if fs::remove_file(path).is_ok() {
            self.corrupted_removed.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// 尝试命中磁盘缓存；损坏/截断/超限的条目会被删除并按未命中处理。
    fn try_cache_hit(&self, key: &str) -> Option<ThumbnailResult> {
        let path = self.entry_path(key)?;
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            Err(_) => return None,
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_THUMBNAIL_BYTES as u64 {
            if meta.is_file() {
                self.remove_corrupted(&path);
            }
            return None;
        }
        let bytes = fs::read(&path).ok()?;
        let mime = match detect_image_mime(&bytes)
            .ok_or(())
            .and_then(|m| validate_image_payload(m, &bytes, MAX_THUMBNAIL_BYTES).map_err(|_| ()))
        {
            Ok(mime) => mime,
            Err(()) => {
                self.remove_corrupted(&path);
                return None;
            }
        };
        // LRU：命中即刷新 mtime（滑动 TTL / 最近使用）；失败不影响命中返回。
        let _ = OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_modified(SystemTime::now()));
        self.hits.fetch_add(1, Ordering::Relaxed);
        self.dir_available.store(true, Ordering::Relaxed);
        Some(ThumbnailResult {
            data_url: to_data_url(mime, &bytes),
            mime_type: mime.to_string(),
            bytes: bytes.len(),
            cache_hit: true,
        })
    }

    fn inflight_lock(&self, key: &str) -> Arc<AsyncMutex<()>> {
        let mut map = self.inflight.lock();
        map.entry(key.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(())))
            .clone()
    }

    fn release_inflight(&self, key: &str, lock: &Arc<AsyncMutex<()>>) {
        let mut map = self.inflight.lock();
        if let Some(existing) = map.get(key) {
            // map 持有一份 + 调用方本地持有一份（map 不计入 Arc::strong_count 的调用方副本）：
            // <= 2 表示没有其他任务在等待/持有该锁，可以移除，避免 map 无限增长。
            if Arc::ptr_eq(existing, lock) && Arc::strong_count(existing) <= 2 {
                map.remove(key);
            }
        }
    }

    /// 写入一个缓存条目：同目录临时文件 + sync_all + rename 原子替换。
    /// 返回 Err 时调用方仍可正常返回本次下载结果（安全降级）。
    fn write_entry(&self, key: &str, bytes: &[u8]) -> Result<(), String> {
        const STORE_ERR: &str = "ERR_THUMB_CACHE_DIR:缩略图缓存目录不可写";
        if !self.ensure_dir() {
            return Err(STORE_ERR.to_string());
        }
        let path = self.entry_path(key).ok_or_else(|| STORE_ERR.to_string())?;
        let tmp_name = format!(
            "{key}.{}.{}.{}.tmp",
            std::process::id(),
            now_unix_ms(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let tmp = self.dir.join(tmp_name);
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            file.write_all(bytes)?;
            file.sync_all().ok();
            drop(file);
            fs::rename(&tmp, &path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
            self.dir_available.store(false, Ordering::Relaxed);
            return Err(STORE_ERR.to_string());
        }
        self.dir_available.store(true, Ordering::Relaxed);
        self.cleanup();
        Ok(())
    }

    /// 清理：删除过期条目（TTL）、清理残留 `.tmp`、超容量时按 mtime 从旧到新淘汰。
    /// 目录不存在/不可读时静默返回，不 panic。
    pub fn cleanup(&self) {
        let now = SystemTime::now();
        let read_dir = match fs::read_dir(&self.dir) {
            Ok(rd) => rd,
            Err(_) => {
                if !self.dir.is_dir() {
                    self.dir_available.store(false, Ordering::Relaxed);
                }
                self.last_cleanup_at_ms.store(now_unix_ms(), Ordering::Relaxed);
                return;
            }
        };
        let mut candidates: Vec<(PathBuf, SystemTime, u64)> = Vec::new();
        let mut total: u64 = 0;
        for entry in read_dir.flatten() {
            let path = entry.path();
            let name_os = entry.file_name();
            let name = name_os.to_string_lossy();
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(_) => continue,
            };
            if !meta.is_file() {
                continue;
            }
            if name.ends_with(".tmp") {
                if is_cache_tmp_name(&name) {
                    let modified = meta.modified().unwrap_or(now);
                    let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
                    if age.as_secs() > STALE_TMP_SECS {
                        let _ = fs::remove_file(&path);
                    }
                }
                continue;
            }
            let Some(key) = name.strip_suffix(".thumb") else {
                continue;
            };
            if !is_valid_cache_key(key) {
                continue;
            }
            let modified = meta.modified().unwrap_or(now);
            let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
            if age > self.options.ttl {
                if fs::remove_file(&path).is_ok() {
                    self.expired_removed.fetch_add(1, Ordering::Relaxed);
                }
                continue;
            }
            total = total.saturating_add(meta.len());
            candidates.push((path, modified, meta.len()));
        }
        if total > self.options.max_bytes {
            candidates.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            for (path, _mtime, len) in candidates {
                if total <= self.options.max_bytes {
                    break;
                }
                if fs::remove_file(&path).is_ok() {
                    total = total.saturating_sub(len);
                    self.evictions.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        self.dir_available.store(true, Ordering::Relaxed);
        self.last_cleanup_at_ms.store(now_unix_ms(), Ordering::Relaxed);
    }

    /// 读取统计（轻量目录扫描；不做清理）。
    pub fn stats(&self) -> ThumbnailCacheStats {
        let mut entries = 0u64;
        let mut total_bytes = 0u64;
        if let Ok(read_dir) = fs::read_dir(&self.dir) {
            for entry in read_dir.flatten() {
                let name_os = entry.file_name();
                let name = name_os.to_string_lossy();
                let Some(key) = name.strip_suffix(".thumb") else {
                    continue;
                };
                if !is_valid_cache_key(key) {
                    continue;
                }
                if let Ok(meta) = entry.metadata() {
                    if meta.is_file() {
                        entries += 1;
                        total_bytes = total_bytes.saturating_add(meta.len());
                    }
                }
            }
        }
        ThumbnailCacheStats {
            entries,
            total_bytes,
            max_bytes: self.options.max_bytes,
            ttl_seconds: self.options.ttl.as_secs(),
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            downloads: self.downloads.load(Ordering::Relaxed),
            failures: self.failures.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            expired_removed: self.expired_removed.load(Ordering::Relaxed),
            corrupted_removed: self.corrupted_removed.load(Ordering::Relaxed),
            dir_available: self.dir_available.load(Ordering::Relaxed),
            last_cleanup_at_ms: self.last_cleanup_at_ms.load(Ordering::Relaxed) as i64,
        }
    }

    /// 清空缓存：只删除本模块命名的 `{64hex}.thumb` 与 `{64hex}.*.tmp`，不碰目录中的其他文件。
    pub fn clear(&self) -> Result<ThumbnailClearResult, String> {
        let read_dir = match fs::read_dir(&self.dir) {
            Ok(rd) => rd,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ThumbnailClearResult {
                    removed_entries: 0,
                    freed_bytes: 0,
                });
            }
            Err(_) => return Err("ERR_THUMB_CACHE_CLEAR:清空缩略图缓存失败".to_string()),
        };
        let mut removed_entries = 0u64;
        let mut freed_bytes = 0u64;
        for entry in read_dir.flatten() {
            let name_os = entry.file_name();
            let name = name_os.to_string_lossy();
            let is_ours = name
                .strip_suffix(".thumb")
                .map(is_valid_cache_key)
                .unwrap_or(false)
                || is_cache_tmp_name(&name);
            if !is_ours {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            if fs::remove_file(entry.path()).is_ok() {
                removed_entries += 1;
                freed_bytes = freed_bytes.saturating_add(meta.len());
            }
        }
        Ok(ThumbnailClearResult {
            removed_entries,
            freed_bytes,
        })
    }

    /// 获取缩略图：先查磁盘缓存，未命中则下载校验后写缓存；同 key 并发请求只下载一次。
    pub async fn get(&self, file_id: String, updated: String, url: String) -> Result<ThumbnailResult, String> {
        let file_id = file_id.trim();
        let updated = updated.trim();
        let url = url.trim();
        if file_id.is_empty() || file_id.len() > 512 || updated.len() > 256 {
            return Err("ERR_THUMB_ARG:缩略图参数无效".to_string());
        }
        validate_thumbnail_url(url, self.options.allow_loopback_http)?;
        let key = cache_key(file_id, updated, url);
        if let Some(hit) = self.try_cache_hit(&key) {
            return Ok(hit);
        }
        self.misses.fetch_add(1, Ordering::Relaxed);
        let lock = self.inflight_lock(&key);
        let guard = lock.lock().await;
        // 等待期间可能已有同 key 请求完成并写入缓存，二次查盘复用。
        if let Some(hit) = self.try_cache_hit(&key) {
            drop(guard);
            self.release_inflight(&key, &lock);
            return Ok(hit);
        }
        let outcome = match fetch_remote_image(&self.client, url, MAX_THUMBNAIL_BYTES).await {
            Ok((bytes, mime)) => {
                self.downloads.fetch_add(1, Ordering::Relaxed);
                // 写缓存失败只影响持久化，不影响本次返回。
                let _ = self.write_entry(&key, &bytes);
                Ok(ThumbnailResult {
                    data_url: to_data_url(mime, &bytes),
                    mime_type: mime.to_string(),
                    bytes: bytes.len(),
                    cache_hit: false,
                })
            }
            Err(err) => {
                self.failures.fetch_add(1, Ordering::Relaxed);
                Err(err)
            }
        };
        drop(guard);
        self.release_inflight(&key, &lock);
        outcome
    }

    /// 启动清理 + 每小时周期清理（只持有 Weak 引用，不阻止缓存释放）。
    pub fn spawn_maintenance(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            loop {
                let Some(cache) = weak.upgrade() else {
                    break;
                };
                let worker = cache.clone();
                let _ = tokio::task::spawn_blocking(move || worker.cleanup()).await;
                drop(cache);
                tokio::time::sleep(Duration::from_secs(MAINTENANCE_INTERVAL_SECS)).await;
            }
        });
    }
}

fn is_cache_tmp_name(name: &str) -> bool {
    name.strip_suffix(".tmp")
        .and_then(|stem| stem.split('.').next())
        .map(is_valid_cache_key)
        .unwrap_or(false)
}

/// 仅测试用的小型临时目录守卫。
#[cfg(test)]
struct TempDir(PathBuf);

#[cfg(test)]
impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("139pan-f22-thumb-{tag}-{}-{n}", std::process::id());
        let mut dir = std::env::temp_dir().join(&name);
        let _ = fs::remove_dir_all(&dir);
        if fs::create_dir_all(&dir).is_err() {
            // 部分受限测试宿主不允许新构建的测试二进制写入系统 %TEMP%；
            // 回退到本 crate 的 target 下隔离暂存目录（已被 .gitignore 忽略）。
            dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("target")
                .join("f22-test-tmp")
                .join(&name);
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap_or_else(|e| {
                panic!("create temp dir {:?} failed: {:?}", dir, e)
            });
        }
        TempDir(dir)
    }
}

#[cfg(test)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn test_options(max_bytes: u64, ttl: Duration) -> ThumbnailCacheOptions {
        ThumbnailCacheOptions {
            max_bytes,
            ttl,
            allow_loopback_http: true,
            user_agent: "139PanNext-test".to_string(),
        }
    }

    fn production_options() -> ThumbnailCacheOptions {
        ThumbnailCacheOptions {
            max_bytes: DEFAULT_CACHE_MAX_BYTES,
            ttl: Duration::from_secs(DEFAULT_CACHE_TTL_SECS),
            allow_loopback_http: false,
            user_agent: "139PanNext-test".to_string(),
        }
    }

    fn fake_png(payload: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&PNG_SIGNATURE);
        // IHDR chunk
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        let mut ihdr = [0u8; 13];
        ihdr[0..4].copy_from_slice(&1u32.to_be_bytes());
        ihdr[4..8].copy_from_slice(&1u32.to_be_bytes());
        ihdr[8..13].copy_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&ihdr);
        out.extend_from_slice(&[0, 0, 0, 0]); // 假 CRC（本模块不做 CRC 校验）
        // IDAT chunk（假压缩数据，仅用于结构/大小测试）
        out.extend_from_slice(&(payload as u32).to_be_bytes());
        out.extend_from_slice(b"IDAT");
        out.extend_from_slice(&vec![0u8; payload]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        // IEND chunk
        out.extend_from_slice(&PNG_IEND_CHUNK);
        out
    }

    fn fake_jpeg(payload: usize) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        out.extend_from_slice(b"JFIF\0");
        out.extend_from_slice(&vec![0x11u8; payload]);
        out.extend_from_slice(&[0xFF, 0xD9]);
        out
    }

    fn fake_gif() -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        out.extend_from_slice(&[0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00]);
        out.push(0x3B);
        out
    }

    fn fake_webp() -> Vec<u8> {
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&20u32.to_le_bytes()); // 文件长 28 = RIFF size 20 + 8
        out.extend_from_slice(b"WEBPVP8 ");
        out.extend_from_slice(&[0u8; 12]);
        out
    }

    fn fake_bmp() -> Vec<u8> {
        let mut out = b"BM".to_vec();
        out.extend_from_slice(&30u32.to_le_bytes()); // bfSize
        out.extend_from_slice(&[0u8; 24]);
        out
    }

    fn file_len(dir: &Path) -> usize {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().map(|x| x == "thumb").unwrap_or(false))
            .filter_map(|e| e.metadata().ok())
            .map(|m| m.len() as usize)
            .sum()
    }

    fn set_mtime(path: &Path, at: SystemTime) {
        let file = OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(at).unwrap();
    }

    // ---------- 纯函数 ----------

    #[test]
    fn cache_key_is_stable_hex_and_scoped() {
        let key = cache_key("file-1", "2026-12-26T10:00:00Z", "https://yun.139.com/thumb?token=abc");
        assert_eq!(key.len(), 64);
        assert!(is_valid_cache_key(&key));
        assert_eq!(
            key,
            cache_key("file-1", "2026-12-26T10:00:00Z", "https://yun.139.com/thumb?token=abc")
        );
        assert_ne!(key, cache_key("file-2", "2026-12-26T10:00:00Z", "https://yun.139.com/thumb?token=abc"));
        assert_ne!(key, cache_key("file-1", "2026-12-27T00:00:00Z", "https://yun.139.com/thumb?token=abc"));
        assert_ne!(key, cache_key("file-1", "2026-12-26T10:00:00Z", "https://yun.139.com/thumb?token=def"));
        assert!(!key.contains("file-1"));
        assert!(!key.contains("token"));
    }

    #[test]
    fn cache_entry_path_only_accepts_canonical_hex_keys() {
        let root = TempDir::new("paths");
        let cache_dir = root.0.join("cache");
        let cache = ThumbnailCache::with_options(cache_dir.clone(), production_options());
        let valid = "a".repeat(64);
        let path = cache.entry_path(&valid).unwrap();
        assert_eq!(path.parent(), Some(cache_dir.as_path()));
        assert_eq!(path.file_name().unwrap().to_string_lossy(), format!("{valid}.thumb"));
        assert!(cache.entry_path("../../evil").is_none());
        assert!(cache.entry_path("..\\..\\evil").is_none());
        assert!(cache.entry_path(&"a".repeat(63)).is_none());
        assert!(cache.entry_path(&"a".repeat(65)).is_none());
        assert!(cache.entry_path(&"G".repeat(64)).is_none());
        assert!(cache.entry_path("").is_none());
        assert!(cache.entry_path("/etc/passwd").is_none());
    }

    #[test]
    fn validate_url_enforces_https_and_host_allowlist() {
        for ok in [
            "https://yun.139.com/thumb.jpg?token=abc",
            "https://139.com/a",
            "https://a.b.10086.cn/x",
            "HTTPS://YUN.139.COM/X",
            "https://yun.139.com",
            "https://yun.139.com:443/x",
        ] {
            assert!(validate_thumbnail_url(ok, false).is_ok(), "should allow {ok}");
        }
        for denied in [
            "",
            "http://yun.139.com/x",
            "https://evil.example/x",
            "https://139.com.evil.example/x",
            "https://evil139.com/x",
            "https://yun.139.com:8443/x",
            "https://yun.139.com:80/x",
            "https://user:pass@yun.139.com/x",
            "https://user@yun.139.com/x",
            "javascript:alert(1)",
            "file:///c:/x",
            "data:image/png;base64,AAAA",
            "http://127.0.0.1:8080/x",
            "https://yun.139.com./x",
            "https:///no-host",
        ] {
            assert!(validate_thumbnail_url(denied, false).is_err(), "should reject {denied}");
        }
        // 仅测试开关打开时允许回环 HTTP（任意端口），其他私网地址仍拒绝。
        for ok in ["http://127.0.0.1:1234/x", "http://localhost:1/x", "http://[::1]:9/x"] {
            assert!(validate_thumbnail_url(ok, true).is_ok(), "loopback should allow {ok}");
        }
        assert!(validate_thumbnail_url("http://10.0.0.1/x", true).is_err());
        assert!(validate_thumbnail_url("http://192.168.1.1/x", true).is_err());
        assert!(validate_thumbnail_url("http://127.0.0.1.evil.example/x", true).is_err());
    }

    #[test]
    fn validate_image_payload_checks_type_magic_size_and_completeness() {
        let png = fake_png(32);
        assert_eq!(validate_image_payload("image/png", &png, MAX_THUMBNAIL_BYTES).unwrap(), "image/png");
        assert_eq!(
            validate_image_payload("IMAGE/PNG; charset=binary", &png, MAX_THUMBNAIL_BYTES).unwrap(),
            "image/png"
        );
        assert!(validate_image_payload("text/html", &png, MAX_THUMBNAIL_BYTES)
            .unwrap_err()
            .starts_with("ERR_THUMB_CONTENT_TYPE"));
        assert!(validate_image_payload("application/octet-stream", &png, MAX_THUMBNAIL_BYTES)
            .unwrap_err()
            .starts_with("ERR_THUMB_CONTENT_TYPE"));
        assert!(validate_image_payload("image/jpeg", &png, MAX_THUMBNAIL_BYTES)
            .unwrap_err()
            .starts_with("ERR_THUMB_FORMAT"));
        assert!(validate_image_payload("image/png", b"not an image at all", MAX_THUMBNAIL_BYTES)
            .unwrap_err()
            .starts_with("ERR_THUMB_FORMAT"));
        assert!(validate_image_payload("image/png", &[], MAX_THUMBNAIL_BYTES)
            .unwrap_err()
            .starts_with("ERR_THUMB_EMPTY"));
        // 上限检查（用较小的 max 参数模拟超限）
        assert!(validate_image_payload("image/png", &png, png.len() - 1)
            .unwrap_err()
            .starts_with("ERR_THUMB_TOO_LARGE"));
        // 截断的 PNG（缺 IEND）被拒绝
        let mut truncated = png.clone();
        truncated.truncate(truncated.len() - 12);
        assert!(validate_image_payload("image/png", &truncated, MAX_THUMBNAIL_BYTES)
            .unwrap_err()
            .starts_with("ERR_THUMB_FORMAT"));
        // 其他格式
        assert_eq!(validate_image_payload("image/jpeg", &fake_jpeg(16), MAX_THUMBNAIL_BYTES).unwrap(), "image/jpeg");
        let mut bad_jpeg = fake_jpeg(16);
        bad_jpeg.truncate(bad_jpeg.len() - 2);
        assert!(validate_image_payload("image/jpeg", &bad_jpeg, MAX_THUMBNAIL_BYTES).is_err());
        assert_eq!(validate_image_payload("image/gif", &fake_gif(), MAX_THUMBNAIL_BYTES).unwrap(), "image/gif");
        let mut bad_gif = fake_gif();
        bad_gif.pop();
        assert!(validate_image_payload("image/gif", &bad_gif, MAX_THUMBNAIL_BYTES).is_err());
        assert_eq!(validate_image_payload("image/webp", &fake_webp(), MAX_THUMBNAIL_BYTES).unwrap(), "image/webp");
        let mut bad_webp = fake_webp();
        bad_webp.truncate(16);
        assert!(validate_image_payload("image/webp", &bad_webp, MAX_THUMBNAIL_BYTES).is_err());
        assert_eq!(
            validate_image_payload("image/x-ms-bmp", &fake_bmp(), MAX_THUMBNAIL_BYTES).unwrap(),
            "image/bmp"
        );
        let mut bad_bmp = fake_bmp();
        bad_bmp.truncate(20);
        assert!(validate_image_payload("image/bmp", &bad_bmp, MAX_THUMBNAIL_BYTES).is_err());
        // 真实 5MB 上限字段
        assert_eq!(MAX_THUMBNAIL_BYTES, 5 * 1024 * 1024);
    }

    // ---------- 磁盘缓存（无网络） ----------

    #[test]
    fn write_entry_is_atomic_and_hit_returns_data_url() {
        let root = TempDir::new("hit");
        let cache_dir = root.0.join("cache");
        let cache = ThumbnailCache::with_options(cache_dir.clone(), test_options(DEFAULT_CACHE_MAX_BYTES, Duration::from_secs(3600)));
        let png = fake_png(48);
        let key = cache_key("f1", "u1", "https://yun.139.com/t.png");
        cache.write_entry(&key, &png).unwrap();
        // 原子写：目录里只剩最终 .thumb，没有 .tmp 残留
        let names: Vec<String> = fs::read_dir(&cache_dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, vec![format!("{key}.thumb")]);
        // 写失败不会产生半成品；临时文件名符合命名模式
        let hit = cache.try_cache_hit(&key).expect("cache hit");
        assert!(hit.cache_hit);
        assert_eq!(hit.mime_type, "image/png");
        assert_eq!(hit.bytes, png.len());
        assert_eq!(
            hit.data_url,
            format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&png))
        );
        let stats = cache.stats();
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.total_bytes, png.len() as u64);
        assert_eq!(stats.hits, 1);
        assert!(stats.dir_available);
        // 重新读取（模拟二次命中）同样成功
        assert!(cache.try_cache_hit(&key).is_some());
        assert_eq!(cache.stats().hits, 2);
    }

    #[test]
    fn corrupted_and_truncated_cache_entries_are_removed() {
        let root = TempDir::new("corrupt");
        let cache_dir = root.0.join("cache");
        let cache = ThumbnailCache::with_options(cache_dir, test_options(DEFAULT_CACHE_MAX_BYTES, Duration::from_secs(3600)));
        let garbage_key = cache_key("f-garbage", "1", "https://yun.139.com/g.png");
        let garbage_path = cache.entry_path(&garbage_key).unwrap();
        fs::write(&garbage_path, b"<html>not an image</html>").unwrap();
        assert!(cache.try_cache_hit(&garbage_key).is_none());
        assert!(!garbage_path.exists());
        assert_eq!(cache.stats().corrupted_removed, 1);

        // 合法 PNG 前缀但被截断（缺 IEND）
        let png = fake_png(64);
        let truncated_key = cache_key("f-trunc", "1", "https://yun.139.com/t.png");
        let truncated_path = cache.entry_path(&truncated_key).unwrap();
        let mut truncated = png.clone();
        truncated.truncate(truncated.len() - 12);
        fs::write(&truncated_path, &truncated).unwrap();
        assert!(cache.try_cache_hit(&truncated_key).is_none());
        assert!(!truncated_path.exists());
        assert_eq!(cache.stats().corrupted_removed, 2);

        // 空文件同样按损坏处理
        let empty_key = cache_key("f-empty", "1", "https://yun.139.com/e.png");
        fs::write(cache.entry_path(&empty_key).unwrap(), b"").unwrap();
        assert!(cache.try_cache_hit(&empty_key).is_none());
        assert_eq!(cache.stats().corrupted_removed, 3);
        let stats = cache.stats();
        assert_eq!(stats.entries, 0);
        assert_eq!(stats.hits, 0);
    }

    #[test]
    fn lru_eviction_removes_oldest_entries_when_over_capacity() {
        let root = TempDir::new("lru");
        let cache_dir = root.0.join("cache");
        let png = fake_png(100);
        let entry_len = png.len() as u64;
        let cache = ThumbnailCache::with_options(
            cache_dir.clone(),
            test_options(entry_len * 3, Duration::from_secs(3600)),
        );
        let keys: Vec<String> = ["a", "b", "c", "d"]
            .iter()
            .map(|id| cache_key(id, "1", "https://yun.139.com/x.png"))
            .collect();
        let now = SystemTime::now();
        for (i, key) in keys.iter().take(3).enumerate() {
            cache.write_entry(key, &png).unwrap();
            // A 最旧、C 最新
            set_mtime(&cache.entry_path(key).unwrap(), now - Duration::from_secs(300 - i as u64 * 100));
        }
        assert_eq!(cache.stats().entries, 3);

        // 写入 D 触发淘汰：最旧的 A 被淘汰，B/C/D 保留
        cache.write_entry(&keys[3], &png).unwrap();
        assert!(!cache.entry_path(&keys[0]).unwrap().exists());
        assert!(cache.entry_path(&keys[1]).unwrap().exists());
        assert!(cache.entry_path(&keys[2]).unwrap().exists());
        assert!(cache.entry_path(&keys[3]).unwrap().exists());
        let stats = cache.stats();
        assert_eq!(stats.evictions, 1);
        assert_eq!(stats.entries, 3);
        assert!(stats.total_bytes <= entry_len * 3);
        assert!(cache.try_cache_hit(&keys[0]).is_none());
        assert!(cache.try_cache_hit(&keys[3]).is_some());
    }

    #[test]
    fn ttl_expiry_and_stale_tmp_cleanup() {
        let root = TempDir::new("ttl");
        let cache_dir = root.0.join("cache");
        let cache = ThumbnailCache::with_options(
            cache_dir.clone(),
            test_options(DEFAULT_CACHE_MAX_BYTES, Duration::from_secs(100)),
        );
        let png = fake_png(16);
        let old_key = cache_key("old", "1", "https://yun.139.com/x.png");
        let fresh_key = cache_key("fresh", "1", "https://yun.139.com/x.png");
        cache.write_entry(&old_key, &png).unwrap();
        cache.write_entry(&fresh_key, &png).unwrap();
        let now = SystemTime::now();
        set_mtime(&cache.entry_path(&old_key).unwrap(), now - Duration::from_secs(500));

        let stale_tmp = cache_dir.join(format!("{}.1.1.1.tmp", "b".repeat(64)));
        let fresh_tmp = cache_dir.join(format!("{}.2.2.2.tmp", "c".repeat(64)));
        fs::write(&stale_tmp, b"partial").unwrap();
        fs::write(&fresh_tmp, b"partial").unwrap();
        set_mtime(&stale_tmp, now - Duration::from_secs(7200));
        // 非本模块命名的临时文件/未知文件不动
        let foreign = cache_dir.join("notes.txt");
        fs::write(&foreign, b"keep me").unwrap();

        cache.cleanup();
        assert!(!cache.entry_path(&old_key).unwrap().exists());
        assert!(cache.entry_path(&fresh_key).unwrap().exists());
        assert!(!stale_tmp.exists());
        assert!(fresh_tmp.exists());
        assert!(foreign.exists());
        let stats = cache.stats();
        assert_eq!(stats.expired_removed, 1);
        assert_eq!(stats.entries, 1);
        assert!(stats.last_cleanup_at_ms > 0);
        // 过期条目在被访问时也不会被当作命中
        assert!(cache.try_cache_hit(&old_key).is_none());
    }

    #[test]
    fn clear_removes_only_own_cache_files() {
        let root = TempDir::new("clear");
        let cache_dir = root.0.join("cache");
        let cache = ThumbnailCache::with_options(cache_dir.clone(), test_options(DEFAULT_CACHE_MAX_BYTES, Duration::from_secs(3600)));
        let png = fake_png(24);
        let key = cache_key("f1", "1", "https://yun.139.com/x.png");
        cache.write_entry(&key, &png).unwrap();
        let foreign_txt = cache_dir.join("notes.txt");
        fs::write(&foreign_txt, b"keep").unwrap();
        let foreign_thumb = cache_dir.join("abc.thumb");
        fs::write(&foreign_thumb, b"keep").unwrap();
        let foreign_dir = cache_dir.join("subdir");
        fs::create_dir_all(&foreign_dir).unwrap();

        let result = cache.clear().unwrap();
        assert_eq!(result.removed_entries, 1);
        assert_eq!(result.freed_bytes, png.len() as u64);
        assert!(!cache.entry_path(&key).unwrap().exists());
        assert!(foreign_txt.exists());
        assert!(foreign_thumb.exists());
        assert!(foreign_dir.is_dir());
        assert_eq!(cache.stats().entries, 0);
        let again = cache.clear().unwrap();
        assert_eq!(again, ThumbnailClearResult { removed_entries: 0, freed_bytes: 0 });
    }

    #[test]
    fn unwritable_cache_dir_degrades_safely() {
        let root = TempDir::new("ro");
        // 用一个普通文件占住缓存目录路径，模拟目录无法创建/不可写。
        let blocked = root.0.join("cache");
        fs::write(&blocked, b"i am a file").unwrap();
        let cache = ThumbnailCache::with_options(blocked.clone(), test_options(DEFAULT_CACHE_MAX_BYTES, Duration::from_secs(3600)));
        let stats = cache.stats();
        assert!(!stats.dir_available);
        assert_eq!(stats.entries, 0);
        assert_eq!(stats.total_bytes, 0);
        let key = cache_key("f1", "1", "https://yun.139.com/x.png");
        assert!(cache.write_entry(&key, &fake_png(8)).is_err());
        assert!(cache.try_cache_hit(&key).is_none());
        cache.cleanup(); // 不 panic
        assert!(cache.clear().is_err());
        assert!(blocked.is_file());
    }

    // ---------- 本地 mock HTTP 服务器 ----------

    #[derive(Clone)]
    struct MockResponse {
        status: &'static str,
        content_type: Option<&'static str>,
        location: Option<String>,
        body: Vec<u8>,
        declared_length: Option<usize>,
        delay_ms: u64,
    }

    impl MockResponse {
        fn ok(content_type: &'static str, body: Vec<u8>) -> Self {
            let len = body.len();
            Self {
                status: "200 OK",
                content_type: Some(content_type),
                location: None,
                body,
                declared_length: Some(len),
                delay_ms: 0,
            }
        }

        fn status(status: &'static str) -> Self {
            Self {
                status,
                content_type: None,
                location: None,
                body: Vec::new(),
                declared_length: Some(0),
                delay_ms: 0,
            }
        }

        fn redirect(location: &str) -> Self {
            Self {
                status: "302 Found",
                content_type: None,
                location: Some(location.to_string()),
                body: Vec::new(),
                declared_length: Some(0),
                delay_ms: 0,
            }
        }

        fn with_delay(mut self, delay_ms: u64) -> Self {
            self.delay_ms = delay_ms;
            self
        }

        fn with_declared_length(mut self, len: Option<usize>) -> Self {
            self.declared_length = len;
            self
        }
    }

    struct MockServer {
        addr: SocketAddr,
        hits: Arc<AtomicU64>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    impl MockServer {
        fn url(&self, path: &str) -> String {
            format!("http://{}{}", self.addr, path)
        }
    }

    async fn spawn_mock<F>(respond: F) -> MockServer
    where
        F: Fn(u64, &str) -> MockResponse + Send + Sync + 'static,
    {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicU64::new(0));
        let hits_for_task = hits.clone();
        let respond = Arc::new(respond);
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let hits = hits_for_task.clone();
                let respond = respond.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let mut head = Vec::new();
                    loop {
                        match stream.read(&mut buf).await {
                            Ok(0) | Err(_) => break,
                            Ok(n) => head.extend_from_slice(&buf[..n]),
                        }
                        if head.windows(4).any(|w| w == b"\r\n\r\n") || head.len() > 65536 {
                            break;
                        }
                    }
                    let head_str = String::from_utf8_lossy(&head).to_string();
                    let path = head_str
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .to_string();
                    let idx = hits.fetch_add(1, Ordering::SeqCst);
                    let resp = respond(idx, &path);
                    if resp.delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(resp.delay_ms)).await;
                    }
                    let mut out = Vec::new();
                    out.extend_from_slice(format!("HTTP/1.1 {}\r\n", resp.status).as_bytes());
                    if let Some(ct) = resp.content_type {
                        out.extend_from_slice(format!("Content-Type: {}\r\n", ct).as_bytes());
                    }
                    if let Some(loc) = &resp.location {
                        out.extend_from_slice(format!("Location: {}\r\n", loc).as_bytes());
                    }
                    match resp.declared_length {
                        Some(len) => {
                            out.extend_from_slice(format!("Content-Length: {}\r\n", len).as_bytes())
                        }
                        None => out.extend_from_slice(b"Connection: close\r\n"),
                    }
                    out.extend_from_slice(b"\r\n");
                    out.extend_from_slice(&resp.body);
                    let _ = stream.write_all(&out).await;
                    let _ = stream.flush().await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        MockServer { addr, hits, task }
    }

    fn cache_for_mock(root: &TempDir, max_bytes: u64) -> ThumbnailCache {
        ThumbnailCache::with_options(
            root.0.join("cache"),
            test_options(max_bytes, Duration::from_secs(3600)),
        )
    }

    #[tokio::test]
    async fn get_fetches_caches_and_serves_hit() {
        let server = spawn_mock(|_idx, _path| MockResponse::ok("image/png", fake_png(64))).await;
        let root = TempDir::new("get");
        let cache = cache_for_mock(&root, DEFAULT_CACHE_MAX_BYTES);
        let url = server.url("/thumb/signed?token=super-secret-value");
        let first = cache.get("file-1".into(), "2026-12-26T10:00:00Z".into(), url.clone()).await.unwrap();
        assert!(!first.cache_hit);
        assert_eq!(first.mime_type, "image/png");
        assert!(first.data_url.starts_with("data:image/png;base64,"));
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);
        let stats = cache.stats();
        assert_eq!((stats.entries, stats.downloads, stats.hits, stats.misses), (1, 1, 0, 1));

        let second = cache.get("file-1".into(), "2026-12-26T10:00:00Z".into(), url).await.unwrap();
        assert!(second.cache_hit);
        assert_eq!(second.data_url, first.data_url);
        assert_eq!(server.hits.load(Ordering::SeqCst), 1, "second call must not hit network");
        let stats = cache.stats();
        assert_eq!((stats.entries, stats.downloads, stats.hits, stats.misses), (1, 1, 1, 1));

        // updated 变化 → 新 key → 重新下载
        let third = cache
            .get("file-1".into(), "2026-12-27T00:00:00Z".into(), server.url("/thumb/signed?token=super-secret-value"))
            .await
            .unwrap();
        assert!(!third.cache_hit);
        assert_eq!(server.hits.load(Ordering::SeqCst), 2);
        assert_eq!(cache.stats().entries, 2);
    }

    #[tokio::test]
    async fn get_rejects_non_image_and_mismatched_payloads() {
        let server = spawn_mock(|_idx, path| match path {
            "/html" => MockResponse::ok("text/html", fake_png(16)),
            "/mismatch" => MockResponse::ok("image/png", fake_jpeg(16)),
            "/garbage" => MockResponse::ok("image/png", b"<html>oops</html>".to_vec()),
            "/empty" => MockResponse::ok("image/png", Vec::new()),
            _ => MockResponse::status("404 Not Found"),
        })
        .await;
        let root = TempDir::new("bad");
        let cache = cache_for_mock(&root, DEFAULT_CACHE_MAX_BYTES);

        let err = cache.get("f".into(), "u".into(), server.url("/html")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_CONTENT_TYPE"), "{err}");
        let err = cache.get("f".into(), "u".into(), server.url("/mismatch")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_FORMAT"), "{err}");
        let err = cache.get("f".into(), "u".into(), server.url("/garbage")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_FORMAT"), "{err}");
        let err = cache.get("f".into(), "u".into(), server.url("/empty")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_EMPTY"), "{err}");
        let err = cache.get("f".into(), "u".into(), server.url("/missing")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_HTTP"), "{err}");
        // 错误信息不得泄露 URL/token
        for err in [err.clone()] {
            assert!(!err.contains("127.0.0.1"));
            assert!(!err.contains("/missing"));
        }
        let stats = cache.stats();
        assert_eq!(stats.entries, 0);
        assert_eq!(stats.downloads, 0);
        assert_eq!(stats.failures, 5);
        assert_eq!(file_len(&root.0.join("cache")), 0);
    }

    #[tokio::test]
    async fn get_rejects_oversize_by_content_length_and_stream() {
        let server = spawn_mock(|_idx, path| match path {
            "/declared" => MockResponse::ok("image/png", fake_png(16))
                .with_declared_length(Some(MAX_THUMBNAIL_BYTES + 1)),
            "/stream" => {
                // 不带 Content-Length（close 分隔），实际体超过上限 → 流式累计拒绝
                let mut body = fake_png(0);
                // 去掉 IEND 后追加超限数据再补 IEND（保证如果没拦住会是“合法图片”）
                body.truncate(body.len() - 12);
                body.extend(std::iter::repeat(0u8).take(MAX_THUMBNAIL_BYTES + 16));
                body.extend_from_slice(&PNG_IEND_CHUNK);
                MockResponse::ok("image/png", body).with_declared_length(None)
            }
            _ => MockResponse::status("404 Not Found"),
        })
        .await;
        let root = TempDir::new("big");
        let cache = cache_for_mock(&root, DEFAULT_CACHE_MAX_BYTES);

        let err = cache.get("f".into(), "u".into(), server.url("/declared")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_TOO_LARGE"), "{err}");
        let err = cache.get("f".into(), "u".into(), server.url("/stream")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_TOO_LARGE"), "{err}");
        let stats = cache.stats();
        assert_eq!(stats.entries, 0);
        assert_eq!(stats.downloads, 0);
        assert_eq!(stats.failures, 2);
    }

    #[tokio::test]
    async fn get_rejects_untrusted_urls_before_network() {
        let server = spawn_mock(|_idx, _path| MockResponse::ok("image/png", fake_png(8))).await;
        let root = TempDir::new("ssrf");
        let cache = cache_for_mock(&root, DEFAULT_CACHE_MAX_BYTES);
        let err = cache.get("f".into(), "u".into(), "https://evil.example/x.png".into()).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_URL_HOST"), "{err}");
        let err = cache.get("f".into(), "u".into(), "http://10.1.2.3/x.png".into()).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_URL_INVALID"), "{err}");
        let err = cache.get("f".into(), "u".into(), "file:///etc/passwd".into()).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_URL_INVALID"), "{err}");
        // 测试缓存开启回环，但生产配置必须拒绝回环 HTTP
        let prod = ThumbnailCache::with_options(root.0.join("prod-cache"), production_options());
        let err = prod.get("f".into(), "u".into(), server.url("/x")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_URL_INVALID"), "{err}");
        assert_eq!(server.hits.load(Ordering::SeqCst), 0, "untrusted urls must never hit network");
        assert_eq!(prod.stats().downloads, 0);
        let err = cache.get("".into(), "u".into(), server.url("/x")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_ARG"), "{err}");
    }

    #[tokio::test]
    async fn get_dedupes_concurrent_requests_for_same_key() {
        let server = spawn_mock(|_idx, _path| MockResponse::ok("image/png", fake_png(256)).with_delay(150)).await;
        let root = TempDir::new("dedupe");
        let cache = Arc::new(cache_for_mock(&root, DEFAULT_CACHE_MAX_BYTES));
        let url = server.url("/thumb?token=abc");
        let mut tasks = Vec::new();
        for _ in 0..6 {
            let cache = cache.clone();
            let url = url.clone();
            tasks.push(tokio::spawn(async move {
                cache.get("same-file".into(), "same-updated".into(), url).await
            }));
        }
        let mut results = Vec::new();
        for task in tasks {
            results.push(task.await.unwrap().unwrap());
        }
        assert_eq!(server.hits.load(Ordering::SeqCst), 1, "same key must download once");
        for result in &results {
            assert_eq!(result.data_url, results[0].data_url);
            assert_eq!(result.mime_type, "image/png");
        }
        assert_eq!(results.iter().filter(|r| !r.cache_hit).count(), 1);
        let stats = cache.stats();
        assert_eq!(stats.downloads, 1);
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.misses, 6);
        assert_eq!(stats.hits, 5);
        // inflight 表已清空
        assert!(cache.inflight.lock().is_empty());
    }

    #[tokio::test]
    async fn failed_response_is_not_cached_and_retry_succeeds() {
        let server = spawn_mock(|idx, _path| match idx {
            0 => MockResponse::status("500 Internal Server Error"),
            1 => MockResponse::status("404 Not Found"),
            _ => MockResponse::ok("image/png", fake_png(32)),
        })
        .await;
        let root = TempDir::new("retry");
        let cache = cache_for_mock(&root, DEFAULT_CACHE_MAX_BYTES);
        let url = server.url("/thumb.png");
        let err = cache.get("f".into(), "u".into(), url.clone()).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_HTTP") && err.contains("500"), "{err}");
        let err = cache.get("f".into(), "u".into(), url.clone()).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_HTTP") && err.contains("404"), "{err}");
        assert_eq!(cache.stats().entries, 0, "failures must not populate cache");
        let ok = cache.get("f".into(), "u".into(), url.clone()).await.unwrap();
        assert!(!ok.cache_hit);
        let hit = cache.get("f".into(), "u".into(), url).await.unwrap();
        assert!(hit.cache_hit);
        let stats = cache.stats();
        assert_eq!(server.hits.load(Ordering::SeqCst), 3);
        assert_eq!((stats.failures, stats.downloads, stats.entries), (2, 1, 1));
    }

    #[tokio::test]
    async fn redirect_to_non_allowlisted_host_is_rejected() {
        let server = spawn_mock(|_idx, _path| MockResponse::redirect("http://example.com/x.png")).await;
        let root = TempDir::new("redirect");
        let cache = cache_for_mock(&root, DEFAULT_CACHE_MAX_BYTES);
        let err = cache.get("f".into(), "u".into(), server.url("/r")).await.unwrap_err();
        assert!(err.starts_with("ERR_THUMB_NETWORK"), "{err}");
        let stats = cache.stats();
        assert_eq!(stats.entries, 0);
        assert_eq!(stats.downloads, 0);
        assert_eq!(stats.failures, 1);
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn get_still_returns_image_when_cache_dir_unwritable() {
        let server = spawn_mock(|_idx, _path| MockResponse::ok("image/png", fake_png(24))).await;
        let root = TempDir::new("degrade");
        let blocked = root.0.join("cache");
        fs::write(&blocked, b"not a directory").unwrap();
        let cache = ThumbnailCache::with_options(
            blocked,
            test_options(DEFAULT_CACHE_MAX_BYTES, Duration::from_secs(3600)),
        );
        let result = cache.get("f".into(), "u".into(), server.url("/t.png")).await.unwrap();
        assert!(!result.cache_hit);
        assert!(result.data_url.starts_with("data:image/png;base64,"));
        let stats = cache.stats();
        assert!(!stats.dir_available);
        assert_eq!(stats.entries, 0);
        assert_eq!(stats.downloads, 1);
        assert_eq!(server.hits.load(Ordering::SeqCst), 1);
        // 再取一张仍然可用（每次走网络，但绝不崩溃）
        let again = cache.get("f2".into(), "u".into(), server.url("/t2.png")).await.unwrap();
        assert!(!again.cache_hit);
        assert_eq!(server.hits.load(Ordering::SeqCst), 2);
    }
}
