//! F22-B：剪贴板截图上传（Rust 侧校验 / 命名 / 临时文件 / 入队）。
//!
//! 流程（`commands::clipboard_upload::f22_upload_clipboard_screenshot`）：
//! 1. 校验 PNG 魔数、结构（签名 + IHDR 尺寸合理 + IEND 结尾）与 32MB 上限；
//! 2. 校验目标远端目录（绝对路径、无 `..`/`.`/反斜杠/控制字符，缺省 `/`）；
//! 3. 先清理本应用专属临时目录里过期的自有截图（只删 `139PanNext_截图_*.png` 且超过 24h，
//!    并跳过仍被任何上传任务引用的文件——排队/暂停/失败重试中的文件绝不提前删除）；
//! 4. 生成安全唯一文件名（默认 `139PanNext_截图_YYYYMMDD_HHmmss_SSS.png`，冲突追加 `_2`…），
//!    `create_new` 原子创建并写入 `<AppData>/tmp/clipboard-screenshots/`；
//! 5. 调用现有 `UploadManager::enqueue` 进入统一上传队列（进度/暂停/重试/清空都沿用现有体系），
//!    入队失败或未返回任务时删除刚创建的临时文件；永不触碰用户自己的本地文件（D10）。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Local};
use serde::Serialize;

use crate::state::AppState;

/// 剪贴板截图 PNG 大小上限（32MB）。
pub const MAX_CLIPBOARD_PNG_BYTES: usize = 32 * 1024 * 1024;
/// 截图边长上限（像素）。
pub const MAX_CLIPBOARD_PNG_DIMENSION: u32 = 16_384;
/// 本应用自建截图的文件名前缀（清理逻辑只认这个前缀 + `.png`）。
pub const CLIPBOARD_FILE_PREFIX: &str = "139PanNext_截图_";
/// 自有临时截图保留时长；超期且未被任何任务引用的才会被清理。
pub const CLIPBOARD_RETENTION_SECS: u64 = 24 * 60 * 60;
/// 残留 `.part` 半成品超过该时长视为垃圾。
const STALE_PART_SECS: u64 = 60 * 60;
/// 周期清理间隔（秒）。
const MAINTENANCE_INTERVAL_SECS: u64 = 60 * 60;
const MAX_BASE_CHARS: usize = 60;
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const PNG_IEND_CHUNK: [u8; 12] = [0x00, 0x00, 0x00, 0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82];

/// 剪贴板截图入队结果（返回给 UI）。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardUploadResult {
    /// 第一个任务 id（通常只有一个）。
    pub task_id: String,
    pub task_ids: Vec<String>,
    /// 实际写入临时目录并上传的文件名（已清洗、已唯一化）。
    pub name: String,
    /// 远端完整目标路径（目录 + 文件名）。
    pub remote_path: String,
    pub size_bytes: u64,
}

/// 本应用专属的剪贴板截图临时目录：`<AppData>/tmp/clipboard-screenshots`。
pub fn clipboard_temp_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("tmp").join("clipboard-screenshots")
}

/// 校验 PNG：空 / 超 32MB / 魔数错误 / 结构不完整（截断） / 尺寸非法都会被拒绝。
pub fn validate_png(bytes: &[u8]) -> Result<(), String> {
    if bytes.is_empty() {
        return Err("ERR_CLIPBOARD_EMPTY:剪贴板图片为空".to_string());
    }
    if bytes.len() > MAX_CLIPBOARD_PNG_BYTES {
        return Err(format!(
            "ERR_CLIPBOARD_TOO_LARGE:剪贴板图片超过 {} MB 上限",
            MAX_CLIPBOARD_PNG_BYTES / (1024 * 1024)
        ));
    }
    if bytes.len() < 8 + 25 + 12 || bytes[..8] != PNG_SIGNATURE {
        return Err("ERR_CLIPBOARD_NOT_PNG:剪贴板内容不是有效的 PNG 图片".to_string());
    }
    // 首个 chunk 必须是长度 13 的 IHDR：4 字节长度 + 4 字节类型 + 13 字节数据 + 4 字节 CRC（CRC 不在此校验）
    let ihdr_len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if ihdr_len != 13 || &bytes[12..16] != b"IHDR" {
        return Err("ERR_CLIPBOARD_NOT_PNG:PNG 数据不完整或已损坏".to_string());
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 || width > MAX_CLIPBOARD_PNG_DIMENSION || height > MAX_CLIPBOARD_PNG_DIMENSION {
        return Err("ERR_CLIPBOARD_NOT_PNG:PNG 图片尺寸无效或过大".to_string());
    }
    // 末尾必须是 IEND 块（截断的 PNG 在此被拒绝）。
    if bytes[bytes.len() - 12..] != PNG_IEND_CHUNK {
        return Err("ERR_CLIPBOARD_NOT_PNG:PNG 数据不完整或已损坏".to_string());
    }
    Ok(())
}

fn default_base_name(now: DateTime<Local>) -> String {
    format!("{CLIPBOARD_FILE_PREFIX}{}", now.format("%Y%m%d_%H%M%S_%3f"))
}

fn is_reserved_windows_name(base: &str) -> bool {
    let upper = base.trim_end_matches(['.', ' ']).to_ascii_uppercase();
    let stem = upper.split('.').next().unwrap_or("");
    matches!(stem, "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

/// 生成安全的基础文件名（不含扩展名）：
/// - 缺省：`139PanNext_截图_YYYYMMDD_HHMMSS_mmm`；
/// - 传入 `name`：仅取最后一段（丢弃任何目录成分），去掉 `.png` 后缀，只保留 Unicode 字母数字、
///   `_`、`-`、空格，去首尾空白/结尾点，截断到 60 字符；空 / `.` / `..` / Windows 保留设备名回退默认。
pub fn sanitize_base_name(raw: Option<&str>, now: DateTime<Local>) -> String {
    let fallback = || default_base_name(now);
    let Some(raw) = raw else {
        return fallback();
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return fallback();
    }
    let segment = trimmed.rsplit(['/', '\\']).next().unwrap_or("");
    let is_png_suffix = segment.len() >= 4 && segment[segment.len() - 4..].eq_ignore_ascii_case(".png");
    let stem = if is_png_suffix { &segment[..segment.len() - 4] } else { segment };
    let cleaned: String = stem
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))
        .collect();
    let mut base = cleaned.trim().trim_end_matches(['.', ' ']).trim().to_string();
    if base.chars().count() > MAX_BASE_CHARS {
        base = base
            .chars()
            .take(MAX_BASE_CHARS)
            .collect::<String>()
            .trim_end_matches(['.', ' '])
            .to_string();
    }
    if base.is_empty() || base == "." || base == ".." || is_reserved_windows_name(&base) {
        return fallback();
    }
    base
}

/// 校验并规范化远端目标目录：
/// - `None` / 空 → `/`；
/// - 必须以 `/` 开头，不含反斜杠、控制字符与 `//`，任何一段都不能是 `.` 或 `..`；
/// - 去掉末尾多余的 `/`（根保留 `/`）。
pub fn validate_remote_dir(raw: Option<&str>) -> Result<String, String> {
    let trimmed = raw.unwrap_or("").trim();
    if trimmed.is_empty() {
        return Ok("/".to_string());
    }
    if !trimmed.starts_with('/') {
        return Err("ERR_CLIPBOARD_PATH_INVALID:上传目录必须是云盘绝对路径".to_string());
    }
    if trimmed.len() > 1024 {
        return Err("ERR_CLIPBOARD_PATH_INVALID:上传目录过长".to_string());
    }
    if trimmed.contains('\\')
        || trimmed.contains("//")
        || trimmed.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err("ERR_CLIPBOARD_PATH_INVALID:上传目录包含非法字符".to_string());
    }
    for segment in trimmed.split('/').skip(1) {
        if segment == "." || segment == ".." {
            return Err("ERR_CLIPBOARD_PATH_INVALID:上传目录包含非法路径片段".to_string());
        }
    }
    if trimmed == "/" {
        return Ok("/".to_string());
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

/// 原子创建唯一输出文件：`{base}.png`，冲突则 `{base}_2.png`、`_3.png`…（最多 999 次）。
/// 使用 `create_new` 避免并发覆盖，确保输出一定落在 `temp_dir` 内。
fn reserve_output(temp_dir: &Path, base: &str) -> Result<(PathBuf, String, File), String> {
    for attempt in 0..1000u32 {
        let file_name = if attempt == 0 {
            format!("{base}.png")
        } else {
            format!("{base}_{}.png", attempt + 1)
        };
        let path = temp_dir.join(&file_name);
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file_name, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("ERR_CLIPBOARD_TEMP:无法创建剪贴板截图的临时文件".to_string()),
        }
    }
    Err("ERR_CLIPBOARD_TEMP:无法生成唯一的剪贴板截图文件名".to_string())
}

fn normalize_path_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    if normalize_path_key(a) == normalize_path_key(b) {
        return true;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

/// 清理本应用自建的过期截图：只处理 `temp_dir` 下普通文件、文件名以 `139PanNext_截图_` 开头且 `.png`
/// 结尾、mtime 早于 `retention` 的条目；`protected_paths` 中仍被上传任务引用的文件一律跳过。
/// 另外清理超过 1 小时的 `139PanNext_截图_*.part` 半成品。返回删除数量。
pub fn cleanup_own_screenshots(
    temp_dir: &Path,
    now: SystemTime,
    retention: Duration,
    protected_paths: &[PathBuf],
) -> usize {
    let Ok(read_dir) = fs::read_dir(temp_dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in read_dir.flatten() {
        let name_os = entry.file_name();
        let name = name_os.to_string_lossy();
        if !name.starts_with(CLIPBOARD_FILE_PREFIX) {
            continue;
        }
        let is_png = name.ends_with(".png");
        let is_part = name.ends_with(".part");
        if !is_png && !is_part {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(now);
        let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
        let too_old = if is_png {
            age > retention
        } else {
            age.as_secs() > STALE_PART_SECS
        };
        if !too_old {
            continue;
        }
        let path = entry.path();
        if is_png && protected_paths.iter().any(|p| same_file_path(p, &path)) {
            continue;
        }
        if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 可测试核心：校验截图 → 清理过期自有截图 → 写临时文件 → 调用 `enqueue` 进入上传队列。
///
/// `enqueue` 即 `UploadManager::enqueue(local_paths, remote_dir)`（测试中注入 mock）。
/// 入队失败或没有返回任务 id 时，删除本次刚创建的临时文件；不会删除任何其他文件。
#[allow(clippy::too_many_arguments)]
pub fn enqueue_clipboard_screenshot<F>(
    image_bytes: &[u8],
    name: Option<&str>,
    target_remote_path: Option<&str>,
    temp_dir: &Path,
    now: DateTime<Local>,
    protected_paths: &[PathBuf],
    enqueue: F,
) -> Result<ClipboardUploadResult, String>
where
    F: FnOnce(Vec<String>, String) -> Result<Vec<String>, String>,
{
    validate_png(image_bytes)?;
    let remote_dir = validate_remote_dir(target_remote_path)?;
    fs::create_dir_all(temp_dir)
        .map_err(|_| "ERR_CLIPBOARD_TEMP:无法创建剪贴板截图的临时目录".to_string())?;
    cleanup_own_screenshots(
        temp_dir,
        SystemTime::now(),
        Duration::from_secs(CLIPBOARD_RETENTION_SECS),
        protected_paths,
    );
    let base = sanitize_base_name(name, now);
    let (path, file_name, mut file) = reserve_output(temp_dir, &base)?;
    let write_result = (|| -> std::io::Result<()> {
        file.write_all(image_bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if write_result.is_err() {
        let _ = fs::remove_file(&path);
        return Err("ERR_CLIPBOARD_TEMP:写入剪贴板截图的临时文件失败".to_string());
    }
    let local_path = path.to_string_lossy().to_string();
    match enqueue(vec![local_path], remote_dir.clone()) {
        Ok(task_ids) if !task_ids.is_empty() => {
            let remote_path = if remote_dir == "/" {
                format!("/{file_name}")
            } else {
                format!("{remote_dir}/{file_name}")
            };
            Ok(ClipboardUploadResult {
                task_id: task_ids[0].clone(),
                task_ids,
                name: file_name,
                remote_path,
                size_bytes: image_bytes.len() as u64,
            })
        }
        Ok(_) => {
            let _ = fs::remove_file(&path);
            Err("ERR_CLIPBOARD_ENQUEUE:上传队列未返回任务信息".to_string())
        }
        Err(err) => {
            let _ = fs::remove_file(&path);
            Err(err)
        }
    }
}

/// 启动清理 + 每小时周期清理（只持有 AppState 的 Weak 引用）。
pub fn spawn_maintenance(state: Weak<AppState>) {
    tauri::async_runtime::spawn(async move {
        loop {
            let Some(state) = state.upgrade() else {
                break;
            };
            let worker_state = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let dir = clipboard_temp_dir(&worker_state.app_data_dir);
                let protected: Vec<PathBuf> = worker_state
                    .uploads
                    .list()
                    .into_iter()
                    .map(|task| PathBuf::from(task.local_path))
                    .collect();
                cleanup_own_screenshots(
                    &dir,
                    SystemTime::now(),
                    Duration::from_secs(CLIPBOARD_RETENTION_SECS),
                    &protected,
                );
            })
            .await;
            drop(state);
            tokio::time::sleep(Duration::from_secs(MAINTENANCE_INTERVAL_SECS)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    use chrono::TimeZone;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let name = format!("139pan-f22-clip-{tag}-{}-{n}", std::process::id());
            let mut dir = std::env::temp_dir().join(&name);
            let _ = fs::remove_dir_all(&dir);
            if fs::create_dir_all(&dir).is_err() {
                // Some locked-down test hosts deny new binaries writes to the system %TEMP%.
                // Fall back to an isolated scratch dir under this crate's git-ignored target dir.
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

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fixed_now() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 26, 10, 22, 33)
            .unwrap()
            + chrono::Duration::milliseconds(123)
    }

    /// 构造结构合法的最小 PNG（IHDR + 假 IDAT + IEND；本模块只做结构校验，不校验 CRC）。
    fn valid_png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&PNG_SIGNATURE);
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(b"IHDR");
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&[8, 6, 0, 0, 0]);
        out.extend_from_slice(&[0, 0, 0, 0]); // 假 CRC
        out.extend_from_slice(&4u32.to_be_bytes());
        out.extend_from_slice(b"IDAT");
        out.extend_from_slice(&[1, 2, 3, 4]);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&PNG_IEND_CHUNK);
        out
    }

    fn set_mtime(path: &Path, at: SystemTime) {
        let file = OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(at).unwrap();
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    // ---------- PNG 校验 ----------

    #[test]
    fn validate_png_accepts_structurally_valid_png() {
        assert!(validate_png(&valid_png(1920, 1080)).is_ok());
        assert!(validate_png(&valid_png(1, 1)).is_ok());
        assert!(validate_png(&valid_png(16_384, 16_384)).is_ok());
    }

    #[test]
    fn validate_png_rejects_empty_magic_truncated_and_oversize() {
        let err = validate_png(&[]).unwrap_err();
        assert!(err.starts_with("ERR_CLIPBOARD_EMPTY"), "{err}");
        let err = validate_png(b"not a png at all, definitely not").unwrap_err();
        assert!(err.starts_with("ERR_CLIPBOARD_NOT_PNG"), "{err}");
        // JPEG 魔数 → 不是 PNG
        let jpeg = [0xFFu8, 0xD8, 0xFF, 0xE0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(validate_png(&jpeg).unwrap_err().starts_with("ERR_CLIPBOARD_NOT_PNG"));
        // 截断（缺 IEND / 中间截断）
        let png = valid_png(640, 480);
        let mut truncated = png.clone();
        truncated.truncate(truncated.len() - 1);
        assert!(validate_png(&truncated).unwrap_err().starts_with("ERR_CLIPBOARD_NOT_PNG"));
        let mut truncated2 = png.clone();
        truncated2.truncate(30);
        assert!(validate_png(&truncated2).unwrap_err().starts_with("ERR_CLIPBOARD_NOT_PNG"));
        // 仅 8 字节签名
        assert!(validate_png(&PNG_SIGNATURE).unwrap_err().starts_with("ERR_CLIPBOARD_NOT_PNG"));
        // IHDR 不符合规范（长度不是 13）
        let mut bad_ihdr = png.clone();
        bad_ihdr[8..12].copy_from_slice(&12u32.to_be_bytes());
        assert!(validate_png(&bad_ihdr).unwrap_err().starts_with("ERR_CLIPBOARD_NOT_PNG"));
        // 尺寸非法
        for (w, h) in [(0, 100), (100, 0), (16_385, 100), (100, 16_385)] {
            let err = validate_png(&valid_png(w, h)).unwrap_err();
            assert!(err.starts_with("ERR_CLIPBOARD_NOT_PNG"), "{w}x{h}: {err}");
        }
        // 超 32MB 上限（合法前缀 + IEND 结尾）
        let mut huge = Vec::with_capacity(MAX_CLIPBOARD_PNG_BYTES + 64);
        huge.extend_from_slice(&valid_png(10, 10));
        huge.resize(MAX_CLIPBOARD_PNG_BYTES + 1 - 12, 0);
        huge.extend_from_slice(&PNG_IEND_CHUNK);
        assert_eq!(huge.len(), MAX_CLIPBOARD_PNG_BYTES + 1);
        let err = validate_png(&huge).unwrap_err();
        assert!(err.starts_with("ERR_CLIPBOARD_TOO_LARGE"), "{err}");
        assert!(err.contains("32 MB"), "{err}");
    }

    // ---------- 命名 ----------

    #[test]
    fn default_name_contains_prefix_and_compact_timestamp() {
        let base = sanitize_base_name(None, fixed_now());
        assert_eq!(base, "139PanNext_截图_20261226_102233_123");
        assert!(base.starts_with(CLIPBOARD_FILE_PREFIX));
        assert_eq!(sanitize_base_name(Some(""), fixed_now()), base);
        assert_eq!(sanitize_base_name(Some("   "), fixed_now()), base);
    }

    #[test]
    fn sanitize_name_strips_directories_extension_and_unsafe_chars() {
        let now = fixed_now();
        assert_eq!(sanitize_base_name(Some("../../evil/name.png"), now), "name");
        assert_eq!(sanitize_base_name(Some("C:\\Windows\\System32\\shot.PNG"), now), "shot");
        assert_eq!(sanitize_base_name(Some("my shot"), now), "my shot");
        assert_eq!(sanitize_base_name(Some("截图 2026-12-26_10.22.png"), now), "截图 2026-12-26_1022");
        assert_eq!(sanitize_base_name(Some("a<b>c:d\"e|f?g*h.txt"), now), "abcdefghtxt");
        assert_eq!(sanitize_base_name(Some("..png"), now), default_plain_prefix_fallback(now));
        assert_eq!(sanitize_base_name(Some("....png"), now), default_plain_prefix_fallback(now));
        assert_eq!(sanitize_base_name(Some("name.png.png"), now), "namepng");
        assert_eq!(sanitize_base_name(Some("name.png "), now), "name");
        // Windows 保留设备名回退默认名
        for reserved in ["CON", "con.png", "PRN.png", "AUX", "NUL.png", "COM1.png", "lpt9.PNG"] {
            let got = sanitize_base_name(Some(reserved), now);
            assert!(got.starts_with(CLIPBOARD_FILE_PREFIX), "{reserved} → {got}");
        }
        // 超长截断到 60 字符
        let long = "截".repeat(80) + ".png";
        let got = sanitize_base_name(Some(&long), now);
        assert_eq!(got.chars().count(), 60);
        assert!(got.chars().all(|c| c == '截'));
        // 全是非法字符 → 默认名
        assert_eq!(sanitize_base_name(Some("///\\<>:"), now), default_plain_prefix_fallback(now));
    }

    fn default_plain_prefix_fallback(now: DateTime<Local>) -> String {
        default_base_name(now)
    }

    // ---------- 远端目录 ----------

    #[test]
    fn validate_remote_dir_accepts_only_absolute_clean_paths() {
        assert_eq!(validate_remote_dir(None).unwrap(), "/");
        assert_eq!(validate_remote_dir(Some("")).unwrap(), "/");
        assert_eq!(validate_remote_dir(Some("   ")).unwrap(), "/");
        assert_eq!(validate_remote_dir(Some("/")).unwrap(), "/");
        assert_eq!(validate_remote_dir(Some("/docs")).unwrap(), "/docs");
        assert_eq!(validate_remote_dir(Some("/docs/")).unwrap(), "/docs");
        assert_eq!(validate_remote_dir(Some("/a/b/c")).unwrap(), "/a/b/c");
        assert_eq!(validate_remote_dir(Some(" /我的截图/2026 ")).unwrap(), "/我的截图/2026");

        for bad in [
            "docs",
            "docs/sub",
            "./docs",
            "/a/../b",
            "/a/./b",
            "/..",
            "/.",
            "/a//b",
            "//server/share",
            "/a\\b",
            "/a\nb",
            "/a\rb",
            "/a\0b",
            "/a\tb",
        ] {
            let err = validate_remote_dir(Some(bad)).unwrap_err();
            assert!(err.starts_with("ERR_CLIPBOARD_PATH_INVALID"), "{bad:?} → {err}");
        }
        let too_long = format!("/{}", "a".repeat(1100));
        assert!(validate_remote_dir(Some(&too_long)).unwrap_err().starts_with("ERR_CLIPBOARD_PATH_INVALID"));
    }

    // ---------- 入队集成（mock 队列 + 隔离目录） ----------

    #[test]
    fn enqueue_writes_temp_file_and_hands_it_to_queue() {
        let root = TempDir::new("enqueue");
        let temp_dir = clipboard_temp_dir(&root.0);
        let png = valid_png(800, 600);
        let captured: Arc<std::sync::Mutex<Vec<(Vec<String>, String)>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured_for_cb = captured.clone();
        let result = enqueue_clipboard_screenshot(
            &png,
            None,
            Some("/我的截图"),
            &temp_dir,
            fixed_now(),
            &[],
            move |paths, remote| {
                captured_for_cb.lock().unwrap().push((paths, remote));
                Ok(vec!["up-test-1".to_string()])
            },
        )
        .unwrap();
        assert_eq!(result.task_id, "up-test-1");
        assert_eq!(result.task_ids, vec!["up-test-1".to_string()]);
        assert_eq!(result.name, "139PanNext_截图_20261226_102233_123.png");
        assert_eq!(result.remote_path, "/我的截图/139PanNext_截图_20261226_102233_123.png");
        assert_eq!(result.size_bytes, png.len() as u64);
        // 临时文件已写入且内容一致
        let written = temp_dir.join(&result.name);
        assert!(written.is_file());
        assert_eq!(fs::read(&written).unwrap(), png);
        // 入队参数：单个本地路径 + 规范化后的远端目录
        let calls = captured.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, vec![written.to_string_lossy().to_string()]);
        assert_eq!(calls[0].1, "/我的截图");
        assert!(calls[0].0[0].starts_with(&temp_dir.to_string_lossy().to_string()));
        // 临时目录下没有多余文件
        assert_eq!(names_in(&temp_dir), vec![result.name.clone()]);
    }

    #[test]
    fn enqueue_defaults_remote_dir_to_root() {
        let root = TempDir::new("root");
        let temp_dir = clipboard_temp_dir(&root.0);
        let png = valid_png(10, 10);
        let mut captured_remote = String::new();
        let result = enqueue_clipboard_screenshot(&png, None, None, &temp_dir, fixed_now(), &[], |paths, remote| {
            assert_eq!(paths.len(), 1);
            captured_remote = remote.clone();
            Ok(vec!["id-root".to_string()])
        })
        .unwrap();
        assert_eq!(captured_remote, "/");
        assert_eq!(result.remote_path, format!("/{}", result.name));
        assert!(!result.remote_path.contains("//"));
    }

    #[test]
    fn enqueue_removes_created_file_when_queue_rejects_or_returns_no_ids() {
        let root = TempDir::new("reject");
        let temp_dir = clipboard_temp_dir(&root.0);
        let png = valid_png(20, 20);

        let err = enqueue_clipboard_screenshot(
            &png,
            Some("shot.png"),
            Some("/docs"),
            &temp_dir,
            fixed_now(),
            &[],
            |_paths, _remote| Err("ERR_UPLOAD:quota exceeded".to_string()),
        )
        .unwrap_err();
        assert_eq!(err, "ERR_UPLOAD:quota exceeded");
        assert!(names_in(&temp_dir).is_empty(), "created temp file must be removed on enqueue failure");

        let err = enqueue_clipboard_screenshot(&png, Some("shot.png"), Some("/docs"), &temp_dir, fixed_now(), &[], |_p, _r| {
            Ok(Vec::new())
        })
        .unwrap_err();
        assert!(err.starts_with("ERR_CLIPBOARD_ENQUEUE"), "{err}");
        assert!(names_in(&temp_dir).is_empty());

        // 已有文件不会被入队失败误删
        let pre_existing = temp_dir.join("139PanNext_截图_existing.png");
        fs::write(&pre_existing, b"old").unwrap();
        assert!(enqueue_clipboard_screenshot(&png, Some("shot.png"), None, &temp_dir, fixed_now(), &[], |_p, _r| {
            Err("ERR_UPLOAD:boom".to_string())
        })
        .is_err());
        assert_eq!(names_in(&temp_dir), vec!["139PanNext_截图_existing.png".to_string()]);
    }

    #[test]
    fn enqueue_does_not_create_files_for_invalid_input() {
        let root = TempDir::new("invalid");
        let temp_dir = clipboard_temp_dir(&root.0);
        let mut called = false;
        // 非 PNG：不创建目录/文件，也不调用 enqueue
        let err = enqueue_clipboard_screenshot(b"jpeg-bytes", None, Some("/"), &temp_dir, fixed_now(), &[], |_p, _r| {
            called = true;
            Ok(vec!["x".to_string()])
        })
        .unwrap_err();
        assert!(err.starts_with("ERR_CLIPBOARD_NOT_PNG"));
        assert!(!called);
        assert!(!temp_dir.exists());
        // 非法远端目录：同样在校验阶段被拒绝
        let err = enqueue_clipboard_screenshot(&valid_png(5, 5), None, Some("/a/../b"), &temp_dir, fixed_now(), &[], |_p, _r| {
            called = true;
            Ok(vec!["x".to_string()])
        })
        .unwrap_err();
        assert!(err.starts_with("ERR_CLIPBOARD_PATH_INVALID"));
        assert!(!called);
        assert!(!temp_dir.exists());
        // 空字节
        let err = enqueue_clipboard_screenshot(&[], None, None, &temp_dir, fixed_now(), &[], |_p, _r| Ok(vec!["x".to_string()]))
            .unwrap_err();
        assert!(err.starts_with("ERR_CLIPBOARD_EMPTY"));
        assert!(!temp_dir.exists());
    }

    #[test]
    fn duplicate_names_get_unique_suffixes_and_cannot_escape_temp_dir() {
        let root = TempDir::new("unique");
        let temp_dir = clipboard_temp_dir(&root.0);
        let png = valid_png(30, 30);
        let mut results = Vec::new();
        for _ in 0..3 {
            results.push(
                enqueue_clipboard_screenshot(&png, Some("139PanNext_截图_shot.png"), Some("/docs"), &temp_dir, fixed_now(), &[], |_p, _r| {
                    Ok(vec!["id".to_string()])
                })
                .unwrap(),
            );
        }
        let names: Vec<String> = results.iter().map(|r| r.name.clone()).collect();
        assert_eq!(
            names,
            vec![
                "139PanNext_截图_shot.png".to_string(),
                "139PanNext_截图_shot_2.png".to_string(),
                "139PanNext_截图_shot_3.png".to_string()
            ]
        );
        assert_eq!(names_in(&temp_dir).len(), 3);
        assert!(results.iter().all(|r| r.remote_path.starts_with("/docs/")));

        // 带路径穿越意图的文件名只能落在 temp_dir 内，且只有安全文件名
        let evil = enqueue_clipboard_screenshot(
            &png,
            Some("..\\..\\..\\Windows\\System32\\evil.png"),
            Some("/docs"),
            &temp_dir,
            fixed_now(),
            &[],
            |_p, _r| Ok(vec!["id-evil".to_string()]),
        )
        .unwrap();
        assert_eq!(evil.name, "evil.png");
        assert_eq!(evil.remote_path, "/docs/evil.png");
        assert!(!evil.name.contains('/') && !evil.name.contains('\\') && !evil.name.contains(".."));
        let path = temp_dir.join(&evil.name);
        assert_eq!(path.parent(), Some(temp_dir.as_path()));
        assert_eq!(fs::canonicalize(&path).unwrap().parent(), Some(fs::canonicalize(&temp_dir).unwrap().as_path()));
        assert!(names_in(&temp_dir).contains(&"evil.png".to_string()));

        // 文件名非法（无可用字符）时回退默认命名
        let fallback = enqueue_clipboard_screenshot(&png, Some("???///"), Some("/docs"), &temp_dir, fixed_now(), &[], |_p, _r| {
            Ok(vec!["id".to_string()])
        })
        .unwrap();
        assert_eq!(fallback.name, "139PanNext_截图_20261226_102233_123.png");
    }

    // ---------- 临时文件清理 ----------

    #[test]
    fn cleanup_removes_only_old_unprotected_own_screenshots() {
        let root = TempDir::new("cleanup");
        let dir = clipboard_temp_dir(&root.0);
        fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        let old = now - Duration::from_secs(25 * 60 * 60);
        let make = |name: &str, mtime: Option<SystemTime>, content: &[u8]| -> PathBuf {
            let p = dir.join(name);
            fs::write(&p, content).unwrap();
            if let Some(t) = mtime {
                set_mtime(&p, t);
            }
            p
        };
        let old_orphan = make("139PanNext_截图_old.png", Some(old), b"old");
        let old_protected = make("139PanNext_截图_queued.png", Some(old), b"queued");
        let old_failed_task = make("139PanNext_截图_failed_task.png", Some(old), b"failed-task");
        let fresh = make("139PanNext_截图_fresh.png", None, b"fresh");
        let foreign = make("other-old.png", Some(old), b"foreign");
        let foreign_lookalike = make("139PanNext_截图_old.txt", Some(old), b"lookalike");
        let old_part = make("139PanNext_截图_partial.png.part", Some(old), b"part");
        let fresh_part = make("139PanNext_截图_partial2.png.part", None, b"part");
        // 目录名即使匹配前缀也不应被当作文件处理
        let dir_named_like = dir.join("139PanNext_截图_dir.png");
        fs::create_dir_all(&dir_named_like).unwrap();
        set_mtime(&old_protected, old);
        let _ = set_mtime(&old_failed_task, old);

        // protected 用 Windows 大小写不敏感形式，验证匹配鲁棒性
        let protected: Vec<PathBuf> = vec![
            PathBuf::from(old_protected.to_string_lossy().to_uppercase()),
            old_failed_task.clone(),
        ];
        let removed = cleanup_own_screenshots(&dir, now, Duration::from_secs(CLIPBOARD_RETENTION_SECS), &protected);
        assert_eq!(removed, 2, "old orphan png + stale part");
        assert!(!old_orphan.exists());
        assert!(!old_part.exists());
        assert!(old_protected.exists(), "file referenced by a queued task must be kept");
        assert!(old_failed_task.exists(), "file referenced by a failed task (retry) must be kept");
        assert!(fresh.exists());
        assert!(fresh_part.exists());
        assert!(foreign.exists());
        assert!(foreign_lookalike.exists());
        assert!(dir_named_like.is_dir());

        // 一旦任务不再引用，过期的自有截图才会被清理
        let removed_again = cleanup_own_screenshots(&dir, now, Duration::from_secs(CLIPBOARD_RETENTION_SECS), &[]);
        assert_eq!(removed_again, 2);
        assert!(!old_protected.exists());
        assert!(!old_failed_task.exists());
        // 不存在的目录：静默返回 0
        assert_eq!(cleanup_own_screenshots(&dir.join("missing"), now, Duration::from_secs(1), &[]), 0);
        // 保留时长内（retention 很大）不删任何新鲜文件
        let _ = fresh;
        assert_eq!(cleanup_own_screenshots(&dir, now, Duration::from_secs(365 * 24 * 60 * 60), &[]), 0);
    }

    #[test]
    fn enqueue_cleans_expired_own_screenshots_but_keeps_protected_and_foreign() {
        let root = TempDir::new("enqueue-clean");
        let dir = clipboard_temp_dir(&root.0);
        fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        let old = now - Duration::from_secs(48 * 60 * 60);
        let old_orphan = dir.join("139PanNext_截图_orphan.png");
        let old_protected = dir.join("139PanNext_截图_oldtask.png");
        let foreign = dir.join("user-own-file.png");
        for p in [&old_orphan, &old_protected, &foreign] {
            fs::write(p, b"x").unwrap();
            set_mtime(p, old);
        }
        let png = valid_png(12, 12);
        let protected = vec![old_protected.clone()];
        let result = enqueue_clipboard_screenshot(&png, None, None, &dir, fixed_now(), &protected, |_p, _r| {
            Ok(vec!["id".to_string()])
        })
        .unwrap();
        assert!(!old_orphan.exists(), "expired own orphan screenshot removed");
        assert!(old_protected.exists(), "protected screenshot kept");
        assert!(foreign.exists(), "foreign file never touched");
        assert!(dir.join(&result.name).exists());
    }
}
