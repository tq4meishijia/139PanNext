//! 应用内文件预览的纯逻辑（不依赖 Tauri）：类型判定、直链安全校验、
//! 远端文本抓取（流式大小上限）与安全解码。
//!
//! 安全约定：
//! - 任何从云端拿到的预览地址在进入 WebView 或发请求前都必须经过 [`validate_preview_url`]：
//!   只允许 https + 受信任域名后缀，拒绝携带凭据的 URL；
//! - 预览直链可能携带临时签名，本模块的错误文案/日志绝不回显完整 URL；
//! - 文本抓取逐块读取，只保留前 `max_bytes` 字节（超出即截断），不把整个文件读进内存；
//! - 远端文本按 UTF-8 lossy 解码，检测到二进制控制字符或常见二进制魔数即拒绝。

use std::time::Duration;

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use url::Url;

/// 文本/代码预览最多读取的字节数（512 KB）。
pub const TEXT_PREVIEW_MAX_BYTES: usize = 512 * 1024;
/// 文本预览整体超时（包含重定向）。
pub const TEXT_PREVIEW_TIMEOUT_SECS: u64 = 20;
/// 文本预览最多跟随的重定向次数。
pub const TEXT_PREVIEW_MAX_REDIRECTS: usize = 3;

/// 预览地址允许的域名后缀（均为中国移动相关官方域）：
/// - `139.com`：139 云盘官方域（yun.139.com 等）
/// - `10086.cn`：中国移动官方域
/// - `cmecloud.cn`：移动云对象存储 CDN（仓库 evidence 中真实下载直链的宿主机，如 `*.cmecloud.cn`）
pub const ALLOWED_HOST_SUFFIXES: &[&str] = &["139.com", "10086.cn", "cmecloud.cn"];

/// 图片预览大小上限（避免 WebView 解码超大图片占用过多内存）。
pub const IMAGE_PREVIEW_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// PDF 预览大小上限。
pub const PDF_PREVIEW_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// 音频/视频预览大小上限（由原生媒体控件按需分段加载，不经过本进程内存）。
pub const MEDIA_PREVIEW_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreviewKind {
    Image,
    Audio,
    Video,
    Pdf,
    Text,
    Office,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PreviewMode {
    /// 后端换取的临时签名直链，由前端原生 <img>/<audio>/<video>/<iframe> 直接加载。
    Url,
    /// 后端已抓取并安全解码的文本内容。
    Text,
    /// 不支持应用内预览（`reason` 给出说明）。
    None,
}

/// 返回给前端 / AI 的预览描述。签名直链仅出现在 `url` 字段，不写入日志。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewInfo {
    pub kind: PreviewKind,
    pub mode: PreviewMode,
    pub name: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    #[serde(default)]
    pub lossy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl PreviewInfo {
    /// 构造“不支持应用内预览”的结果（mode=None，带友好原因）。
    pub fn unsupported(kind: PreviewKind, name: &str, size: u64, reason: impl Into<String>) -> Self {
        Self {
            kind,
            mode: PreviewMode::None,
            name: name.to_string(),
            size,
            url: None,
            text: None,
            truncated: false,
            max_bytes: None,
            encoding: None,
            lossy: false,
            reason: Some(reason.into()),
        }
    }
}

/// 根据文件名判定预览类型。只看扩展名与少数无扩展名文本文件，不信任远端声明的 MIME。
pub fn classify_preview_kind(name: &str) -> PreviewKind {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let lower = base.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    // `.env`、`.env.local`、`.env.production` 等环境变量文件按纯文本处理
    if lower.starts_with(".env") {
        return PreviewKind::Text;
    }
    match ext {
        // 图片：经 <img> 加载（SVG 在 <img> 上下文不会执行脚本）
        "png" | "jpg" | "jpeg" | "jfif" | "gif" | "webp" | "bmp" | "ico" | "avif" | "svg" => {
            PreviewKind::Image
        }
        // 音频：仅列出 WebView2（Chromium）原生可解码的常见格式
        "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "oga" | "opus" => PreviewKind::Audio,
        // 视频：仅列出 WebView2 常见可解码容器（编解码仍取决于系统 WebView2）
        "mp4" | "m4v" | "webm" | "ogv" => PreviewKind::Video,
        "pdf" => PreviewKind::Pdf,
        // Office/WPS 等：无充分证据的官方预览接口，不伪造预览，仅提示与可选下载
        "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "wps" | "et" | "dps" | "ofd"
        | "rtf" | "pages" | "numbers" | "key" => PreviewKind::Office,
        "" => {
            if is_text_basename(&lower) {
                PreviewKind::Text
            } else {
                PreviewKind::Unsupported
            }
        }
        other if is_text_extension(other) => PreviewKind::Text,
        _ => PreviewKind::Unsupported,
    }
}

fn is_text_basename(lower: &str) -> bool {
    matches!(
        lower,
        "makefile"
            | "dockerfile"
            | "containerfile"
            | "jenkinsfile"
            | "vagrantfile"
            | "procfile"
            | "gemfile"
            | "rakefile"
            | "cmakelists"
            | "license"
            | "licence"
            | "copying"
            | "notice"
            | "readme"
            | "changelog"
            | "authors"
            | "contributors"
            | "todo"
    )
}

fn is_text_extension(ext: &str) -> bool {
    matches!(
        ext,
        "txt"
            | "text"
            | "md"
            | "markdown"
            | "mdx"
            | "rst"
            | "adoc"
            | "log"
            | "json"
            | "jsonc"
            | "json5"
            | "ndjson"
            | "jsonl"
            | "xml"
            | "xsd"
            | "xsl"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "conf"
            | "cfg"
            | "properties"
            | "env"
            | "csv"
            | "tsv"
            | "html"
            | "htm"
            | "xhtml"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "styl"
            | "js"
            | "mjs"
            | "cjs"
            | "jsx"
            | "ts"
            | "mts"
            | "cts"
            | "tsx"
            | "vue"
            | "svelte"
            | "astro"
            | "py"
            | "pyi"
            | "pyw"
            | "rs"
            | "go"
            | "mod"
            | "sum"
            | "java"
            | "kt"
            | "kts"
            | "scala"
            | "groovy"
            | "gradle"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "hxx"
            | "cs"
            | "vb"
            | "php"
            | "rb"
            | "pl"
            | "pm"
            | "lua"
            | "swift"
            | "dart"
            | "m"
            | "mm"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "bat"
            | "cmd"
            | "ps1"
            | "psm1"
            | "psd1"
            | "sql"
            | "graphql"
            | "gql"
            | "proto"
            | "thrift"
            | "cmake"
            | "mk"
            | "tex"
            | "latex"
            | "bib"
            | "srt"
            | "vtt"
            | "ass"
            | "ssa"
            | "lrc"
            | "diff"
            | "patch"
            | "tcl"
            | "vim"
            | "awk"
            | "gitignore"
            | "gitattributes"
            | "gitmodules"
            | "editorconfig"
            | "npmrc"
            | "yarnrc"
            | "nvmrc"
            | "lock"
    )
}

/// 直链预览的大小上限（字节）。非直链类型返回 `u64::MAX`（由调用方另行处理）。
pub fn direct_preview_limit(kind: PreviewKind) -> u64 {
    match kind {
        PreviewKind::Image => IMAGE_PREVIEW_MAX_BYTES,
        PreviewKind::Pdf => PDF_PREVIEW_MAX_BYTES,
        PreviewKind::Audio | PreviewKind::Video => MEDIA_PREVIEW_MAX_BYTES,
        _ => u64::MAX,
    }
}

/// 把字节数格式化为便于人阅读的大小文本（用于“文件较大”提示）。
pub fn human_size(size: u64) -> String {
    const KB: f64 = 1024.0;
    if size >= 1024 * 1024 * 1024 {
        format!("{:.1} GB", size as f64 / (KB * KB * KB))
    } else if size >= 1024 * 1024 {
        format!("{:.1} MB", size as f64 / (KB * KB))
    } else if size >= 1024 {
        format!("{:.1} KB", size as f64 / KB)
    } else {
        format!("{size} B")
    }
}

/// 不支持应用内预览时的友好说明。Office/WPS 等没有经过验证的官方预览接口，不伪造预览。
pub fn unsupported_reason(kind: PreviewKind) -> &'static str {
    match kind {
        PreviewKind::Office => {
            "Office/WPS 等文档暂不支持应用内预览（官方预览接口尚未验证），请下载后使用本地 Office/WPS 打开。"
        }
        _ => "该文件类型暂不支持应用内预览，请下载后使用本地应用打开。",
    }
}

/// URL 安全策略。生产路径使用默认值（仅 https + 允许的域名后缀）；
/// 单元/集成测试用 `allow_loopback_http` 指向本地 Mock 服务器。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UrlPolicy {
    pub allow_loopback_http: bool,
}

fn is_allowed_host(host: &str) -> bool {
    ALLOWED_HOST_SUFFIXES
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

/// 校验预览地址：只允许 https（测试策略下允许 loopback http）+ 允许的域名后缀；
/// 拒绝带 userinfo 的地址、IP 字面量与其他协议（file/javascript/data 等）。
pub fn validate_preview_url(raw: &str, policy: &UrlPolicy) -> Result<Url, PreviewError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(PreviewError::InvalidUrl);
    }
    let u = Url::parse(trimmed).map_err(|_| PreviewError::InvalidUrl)?;
    if !u.username().is_empty() || u.password().is_some() {
        return Err(PreviewError::CredentialsInUrl);
    }
    let scheme = u.scheme();
    if scheme != "https" && scheme != "http" {
        return Err(PreviewError::InsecureScheme);
    }
    let host_raw = u.host_str().ok_or(PreviewError::InvalidUrl)?;
    let host = host_raw.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return Err(PreviewError::InvalidUrl);
    }
    let loopback = host == "localhost" || host == "127.0.0.1" || host == "::1" || host == "[::1]";
    match scheme {
        "https" => {
            if policy.allow_loopback_http && loopback {
                return Ok(u);
            }
            if host.starts_with('[') || host.parse::<std::net::IpAddr>().is_ok() {
                return Err(PreviewError::HostNotAllowed);
            }
            if is_allowed_host(&host) {
                Ok(u)
            } else {
                Err(PreviewError::HostNotAllowed)
            }
        }
        "http" if policy.allow_loopback_http && loopback => Ok(u),
        "http" => Err(PreviewError::InsecureScheme),
        _ => Err(PreviewError::InsecureScheme),
    }
}

/// 常见二进制文件魔数（文件头）。
const BINARY_MAGICS: &[&[u8]] = &[
    b"%PDF-",
    b"\x89PNG\r\n\x1a\n",
    b"\xFF\xD8\xFF",
    b"GIF87a",
    b"GIF89a",
    b"PK\x03\x04",
    b"PK\x05\x06",
    b"PK\x07\x08",
    b"Rar!\x1a\x07",
    b"7z\xBC\xAF\x27\x1C",
    b"\x1f\x8b\x08",
    b"\x7fELF",
    b"MZ\x90\x00",
    b"RIFF",
    b"OggS",
    b"ID3",
    b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1",
    b"\x00\x00\x01\xba",
    b"\x00\x00\x01\xb3",
    b"wOFF",
    b"wOF2",
    b"SQLite format 3\x00",
];

/// 判断字节内容是否应视为二进制：命中常见二进制魔数，或包含 NUL/除 `\t \n \r \x0c` 外的
/// C0 控制字符及 DEL(0x7F)（例如 ESC 序列、退格等）。UTF-16 文本因含 NUL 会被判为二进制。
pub fn is_probably_binary(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    if BINARY_MAGICS.iter().any(|m| bytes.starts_with(m)) {
        return true;
    }
    bytes
        .iter()
        .any(|&b| (b < 0x20 && !matches!(b, 0x09 | 0x0A | 0x0D | 0x0C)) || b == 0x7F)
}

/// 文本解码结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    pub text: String,
    /// 是否出现无效 UTF-8 序列（已被替换为 U+FFFD）。
    pub lossy: bool,
    /// 是否因超过 `max_bytes` 被截断。
    pub truncated: bool,
}

/// 按 UTF-8 lossy 解码预览文本：超过 `max_bytes` 的尾部丢弃并标记 `truncated`；
/// 含二进制控制字符/魔数时返回 [`PreviewError::Binary`]；去掉开头的 UTF-8 BOM。
pub fn decode_text_preview(bytes: &[u8], max_bytes: usize) -> Result<DecodedText, PreviewError> {
    let truncated = bytes.len() > max_bytes;
    let slice = &bytes[..bytes.len().min(max_bytes)];
    if is_probably_binary(slice) {
        return Err(PreviewError::Binary);
    }
    let raw = String::from_utf8_lossy(slice).into_owned();
    let lossy = raw.contains('\u{FFFD}');
    let text = raw.strip_prefix('\u{feff}').unwrap_or(&raw).to_string();
    Ok(DecodedText { text, lossy, truncated })
}

/// 远端文本抓取结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedText {
    pub text: String,
    pub truncated: bool,
    pub lossy: bool,
}

/// 预览链路的稳定错误集合；[`PreviewError::to_ipc_err`] 产出 `ERR_*:说明` 供前端 parseIpcError 解析。
/// 注意：任何分支都不包含原始 URL / 查询串，避免签名泄漏。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewError {
    InvalidUrl,
    InsecureScheme,
    HostNotAllowed,
    CredentialsInUrl,
    RedirectNotAllowed,
    TooManyRedirects,
    MissingLocation,
    Http { status: u16 },
    Timeout,
    Network,
    NotText,
    Binary,
}

impl PreviewError {
    pub fn code(&self) -> &'static str {
        match self {
            PreviewError::InvalidUrl
            | PreviewError::InsecureScheme
            | PreviewError::HostNotAllowed
            | PreviewError::CredentialsInUrl
            | PreviewError::RedirectNotAllowed
            | PreviewError::NotText
            | PreviewError::Binary => "ERR_UNSUPPORTED",
            PreviewError::TooManyRedirects | PreviewError::MissingLocation => "ERR_API",
            PreviewError::Http { status } => match status {
                401 | 403 => "ERR_AUTH_EXPIRED",
                404 | 410 => "ERR_NOT_FOUND",
                408 | 504 => "ERR_TIMEOUT",
                429 => "ERR_API",
                500..=599 => "ERR_NETWORK",
                _ => "ERR_API",
            },
            PreviewError::Timeout => "ERR_TIMEOUT",
            PreviewError::Network => "ERR_NETWORK",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            PreviewError::InvalidUrl => "预览地址格式无效".to_string(),
            PreviewError::InsecureScheme => "预览地址必须使用 https".to_string(),
            PreviewError::HostNotAllowed => "预览地址域名不在允许范围内，已拒绝加载".to_string(),
            PreviewError::CredentialsInUrl => "预览地址包含凭据信息，已拒绝加载".to_string(),
            PreviewError::RedirectNotAllowed => "预览地址重定向到了不受允许的地址，已拒绝".to_string(),
            PreviewError::TooManyRedirects => "预览地址重定向次数过多".to_string(),
            PreviewError::MissingLocation => "预览地址重定向缺少目标地址".to_string(),
            PreviewError::Http { status } => match status {
                401 | 403 => format!("预览地址已失效或无权访问（HTTP {status}），请重试或重新登录"),
                404 | 410 => format!("预览内容不存在或已过期（HTTP {status}）"),
                429 => "请求过于频繁（HTTP 429），请稍后重试".to_string(),
                408 | 504 => format!("获取预览内容超时（HTTP {status}），请重试"),
                s if (500..=599).contains(s) => format!("云端服务暂时不可用（HTTP {s}），请稍后重试"),
                s => format!("获取预览内容失败（HTTP {s}）"),
            },
            PreviewError::Timeout => "获取预览内容超时，请重试".to_string(),
            PreviewError::Network => "网络异常，无法获取预览内容".to_string(),
            PreviewError::NotText => "服务器返回的内容不是文本，无法预览".to_string(),
            PreviewError::Binary => "文件内容不是文本（疑似二进制），无法预览".to_string(),
        }
    }

    pub fn to_ipc_err(&self) -> String {
        format!("{}:{}", self.code(), self.detail())
    }
}

/// 响应 Content-Type 是否可能是文本。缺省或 `application/octet-stream` 允许（部分 CDN 不区分）；
/// 明确的二进制类型（image/、audio/、video/、application/pdf、application/zip 等）直接拒绝。
pub fn content_type_is_text(ct: Option<&str>) -> bool {
    let Some(ct) = ct else { return true };
    let mime = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if mime.is_empty() || mime == "application/octet-stream" {
        return true;
    }
    if mime.starts_with("text/") {
        return true;
    }
    if mime.ends_with("+json") || mime.ends_with("+xml") {
        return true;
    }
    matches!(
        mime.as_str(),
        "application/json"
            | "application/jsonc"
            | "application/ndjson"
            | "application/x-ndjson"
            | "application/xml"
            | "application/yaml"
            | "application/x-yaml"
            | "application/toml"
            | "application/javascript"
            | "application/x-javascript"
            | "application/ecmascript"
            | "application/sql"
            | "application/x-sh"
            | "application/x-httpd-php"
            | "application/x-pem-file"
            | "application/x-www-form-urlencoded"
            | "application/csv"
            | "application/x-subrip"
            | "application/rtf"
    )
}

fn map_reqwest_error(e: reqwest::Error) -> PreviewError {
    if e.is_timeout() {
        PreviewError::Timeout
    } else {
        PreviewError::Network
    }
}

/// 从远端抓取文本用于只读预览：
/// - GET 流式读取，最多保留 `max_bytes` 字节，超出即截断（不把多余内容读入内存）；
/// - 手动跟随最多 [`TEXT_PREVIEW_MAX_REDIRECTS`] 次重定向，每一跳都重新过 [`validate_preview_url`]；
/// - 非 2xx 按状态码映射为稳定错误；整体受 `timeout` 限制；
/// - Content-Type 明显非文本或内容含二进制控制字符时拒绝。
/// 调用方应使用禁用自动重定向的 `reqwest::Client`（如 `redirect::Policy::none()`）。
pub async fn fetch_text_preview(
    client: &reqwest::Client,
    url: &Url,
    policy: &UrlPolicy,
    max_bytes: usize,
    timeout: Duration,
) -> Result<FetchedText, PreviewError> {
    match tokio::time::timeout(timeout, fetch_text_inner(client, url, policy, max_bytes)).await {
        Ok(r) => r,
        Err(_) => Err(PreviewError::Timeout),
    }
}

async fn fetch_text_inner(
    client: &reqwest::Client,
    url: &Url,
    policy: &UrlPolicy,
    max_bytes: usize,
) -> Result<FetchedText, PreviewError> {
    let mut current = url.clone();
    let mut redirects = 0usize;
    loop {
        let resp = client
            .get(current.clone())
            .header(
                reqwest::header::ACCEPT,
                "text/plain, text/*;q=0.9, application/json;q=0.8, */*;q=0.1",
            )
            .send()
            .await
            .map_err(map_reqwest_error)?;
        let status = resp.status();
        if status.is_redirection() {
            if redirects >= TEXT_PREVIEW_MAX_REDIRECTS {
                return Err(PreviewError::TooManyRedirects);
            }
            let location = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or(PreviewError::MissingLocation)?;
            let joined = current.join(location).map_err(|_| PreviewError::InvalidUrl)?;
            current = validate_preview_url(joined.as_str(), policy)
                .map_err(|_| PreviewError::RedirectNotAllowed)?;
            redirects += 1;
            continue;
        }
        if !status.is_success() {
            return Err(PreviewError::Http { status: status.as_u16() });
        }
        let ct_ok = content_type_is_text(
            resp.headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
        );
        if !ct_ok {
            return Err(PreviewError::NotText);
        }
        let mut out: Vec<u8> = Vec::with_capacity(max_bytes.min(64 * 1024));
        let mut stream_truncated = false;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(map_reqwest_error)?;
            if chunk.is_empty() {
                continue;
            }
            let remaining = max_bytes.saturating_sub(out.len());
            if chunk.len() > remaining {
                out.extend_from_slice(&chunk[..remaining]);
                stream_truncated = true;
                break;
            }
            out.extend_from_slice(&chunk);
        }
        let decoded = decode_text_preview(&out, max_bytes)?;
        return Ok(FetchedText {
            text: decoded.text,
            truncated: stream_truncated || decoded.truncated,
            lossy: decoded.lossy,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strict() -> UrlPolicy {
        UrlPolicy::default()
    }

    // ── 类型判定 ──
    #[test]
    fn classify_media_and_docs() {
        use PreviewKind::*;
        assert_eq!(classify_preview_kind("photo.JPG"), Image);
        assert_eq!(classify_preview_kind("a/b/图标.png"), Image);
        assert_eq!(classify_preview_kind("logo.svg"), Image);
        assert_eq!(classify_preview_kind("song.mp3"), Audio);
        assert_eq!(classify_preview_kind("clip.MP4"), Video);
        assert_eq!(classify_preview_kind("manual.pdf"), Pdf);
        assert_eq!(classify_preview_kind("report.docx"), Office);
        assert_eq!(classify_preview_kind("table.xlsx"), Office);
        assert_eq!(classify_preview_kind("slides.ppt"), Office);
        assert_eq!(classify_preview_kind("a.ofd"), Office);
        assert_eq!(classify_preview_kind("archive.zip"), Unsupported);
        assert_eq!(classify_preview_kind("movie.mkv"), Unsupported);
        assert_eq!(classify_preview_kind("installer.exe"), Unsupported);
        assert_eq!(classify_preview_kind("noext"), Unsupported);
    }

    #[test]
    fn classify_text_code_and_special_names() {
        for name in [
            "readme.txt",
            "notes.md",
            "data.json",
            "page.html",
            "app.ts",
            "lib.rs",
            "Main.java",
            "run.ps1",
            "script.sh",
            "conf.yaml",
            "config.toml",
            "Makefile",
            "Dockerfile",
            ".gitignore",
            ".env",
            ".env.local",
            "LICENSE",
            "sub/dir/README",
        ] {
            assert_eq!(classify_preview_kind(name), PreviewKind::Text, "{name}");
        }
        assert_eq!(classify_preview_kind("README.md"), PreviewKind::Text);
        assert_eq!(classify_preview_kind("data.bin"), PreviewKind::Unsupported);
    }

    #[test]
    fn direct_preview_limits_and_human_size() {
        assert_eq!(direct_preview_limit(PreviewKind::Image), 64 * 1024 * 1024);
        assert_eq!(direct_preview_limit(PreviewKind::Pdf), 256 * 1024 * 1024);
        assert_eq!(direct_preview_limit(PreviewKind::Video), 2 * 1024 * 1024 * 1024);
        assert_eq!(direct_preview_limit(PreviewKind::Text), u64::MAX);
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn unsupported_reason_is_friendly_and_honest() {
        let office = unsupported_reason(PreviewKind::Office);
        assert!(office.contains("Office"));
        assert!(office.contains("下载"));
        let other = unsupported_reason(PreviewKind::Unsupported);
        assert!(other.contains("下载"));
        let info = PreviewInfo::unsupported(PreviewKind::Office, "a.docx", 10, office);
        assert_eq!(info.mode, PreviewMode::None);
        assert!(info.url.is_none() && info.text.is_none());
        assert_eq!(info.kind, PreviewKind::Office);
    }

    // ── URL 校验 ──
    #[test]
    fn url_accepts_https_on_allowed_suffixes() {
        for raw in [
            "https://yun.139.com/file/download?x=1",
            "https://c167-obsdaz-ykj-01.obs.dualstack.cidc-rp-2006.joint.cmecloud.cn/a2bda",
            "https://share-kd-njs.yun.139.com/yun-share/x",
            "https://a.b.10086.cn/x",
            "https://139.com/x",
            "https://YUN.139.COM./x",
        ] {
            let u = validate_preview_url(raw, &strict()).unwrap_or_else(|e| panic!("{raw}: {e:?}"));
            assert_eq!(u.scheme(), "https");
        }
    }

    #[test]
    fn url_rejects_insecure_schemes_and_lookalike_hosts() {
        let cases = [
            ("http://yun.139.com/x", PreviewError::InsecureScheme),
            ("file:///C:/Windows/win.ini", PreviewError::InsecureScheme),
            ("javascript:alert(1)", PreviewError::InsecureScheme),
            ("data:text/html,<script>alert(1)</script>", PreviewError::InsecureScheme),
            ("https://evil139.com/x", PreviewError::HostNotAllowed),
            ("https://139.com.evil.com/x", PreviewError::HostNotAllowed),
            ("https://yun.139.com@evil.com/x", PreviewError::CredentialsInUrl),
            ("https://user:pass@yun.139.com/x", PreviewError::CredentialsInUrl),
            ("https://127.0.0.1/x", PreviewError::HostNotAllowed),
            ("https://[::1]/x", PreviewError::HostNotAllowed),
            ("", PreviewError::InvalidUrl),
            ("not a url", PreviewError::InvalidUrl),
            ("//yun.139.com/x", PreviewError::InvalidUrl),
        ];
        for (raw, want) in cases.iter() {
            let got = validate_preview_url(raw, &strict());
            assert_eq!(got, Err(want.clone()), "{raw}");
        }
    }

    #[test]
    fn url_trailing_dot_host_is_still_allowed_domain() {
        let u = validate_preview_url("https://yun.139.com./x", &strict()).unwrap();
        assert_eq!(u.host_str(), Some("yun.139.com."));
    }

    #[test]
    fn loopback_http_only_in_relaxed_policy() {
        let relaxed = UrlPolicy { allow_loopback_http: true };
        assert!(validate_preview_url("http://127.0.0.1:8080/text", &relaxed).is_ok());
        assert!(validate_preview_url("http://localhost:9/x", &relaxed).is_ok());
        assert!(validate_preview_url("http://127.0.0.1:8080/text", &strict()).is_err());
        // 放宽策略也只允许 loopback，不允许任意外部 http
        assert!(validate_preview_url("http://evil.com/x", &relaxed).is_err());
        assert!(validate_preview_url("http://10.0.0.1/x", &relaxed).is_err());
        assert!(validate_preview_url("ftp://127.0.0.1/x", &relaxed).is_err());
    }

    // ── 文本解码 / 截断 / 二进制 ──
    #[test]
    fn decode_plain_utf8_and_bom() {
        let d = decode_text_preview("你好，world\nline2".as_bytes(), 1024).unwrap();
        assert_eq!(d.text, "你好，world\nline2");
        assert!(!d.lossy && !d.truncated);
        let d = decode_text_preview("\u{feff}hello".as_bytes(), 1024).unwrap();
        assert_eq!(d.text, "hello");
        let d = decode_text_preview(b"", 1024).unwrap();
        assert_eq!(d.text, "");
        assert!(!d.lossy && !d.truncated);
    }

    #[test]
    fn decode_lossy_replaces_invalid_utf8() {
        let bytes = [b'a', 0xFF, 0xFE, b'b', 0xC3];
        let d = decode_text_preview(&bytes, 1024).unwrap();
        assert!(d.lossy);
        assert!(d.text.starts_with('a'));
        assert!(d.text.contains('\u{FFFD}'));
        assert!(d.text.ends_with('\u{FFFD}'));
    }

    #[test]
    fn decode_truncates_at_max_bytes_without_panic_on_split_char() {
        // "你" = E4 BD A0；截断到 2 字节会切开多字节字符，lossy 解码不得 panic。
        let bytes = "你好世界".as_bytes();
        let d = decode_text_preview(bytes, 2).unwrap();
        assert!(d.truncated);
        assert_eq!(d.text, "\u{FFFD}");
        let d = decode_text_preview(bytes, 6).unwrap();
        assert!(d.truncated);
        assert_eq!(d.text, "你好");
        let d = decode_text_preview(bytes, bytes.len()).unwrap();
        assert!(!d.truncated);
    }

    #[test]
    fn decode_rejects_binary_control_chars_and_magics() {
        assert!(is_probably_binary(b"abc\x00def"));
        assert!(is_probably_binary(b"abc\x1b[31mdef"));
        assert!(is_probably_binary(b"\x08\x7f"));
        assert!(!is_probably_binary(b"tab\tnewline\ncr\rform\x0cfeed"));
        assert!(is_probably_binary(b"%PDF-1.7\n"));
        assert!(is_probably_binary(b"\x89PNG\r\n\x1a\n"));
        assert!(is_probably_binary(b"\xFF\xD8\xFF\xE0"));
        assert!(is_probably_binary(b"PK\x03\x04"));
        assert!(is_probably_binary(b"\x7fELF\x02"));
        assert!(!is_probably_binary(b"Hello, world"));
        assert!(!is_probably_binary(b"\xe4\xbd\xa0\xe5\xa5\xbd"));
        assert_eq!(decode_text_preview(b"\x00\x01\x02", 16), Err(PreviewError::Binary));
        assert_eq!(decode_text_preview(b"%PDF-1.4", 16), Err(PreviewError::Binary));
    }

    #[test]
    fn empty_input_is_not_binary() {
        assert!(!is_probably_binary(b""));
        assert_eq!(decode_text_preview(b"", 0).unwrap().text, "");
    }

    // ── Content-Type ──
    #[test]
    fn content_type_filter() {
        for ok in [
            None,
            Some("text/plain; charset=utf-8"),
            Some("TEXT/HTML"),
            Some("application/json"),
            Some("application/octet-stream"),
            Some("application/vnd.api+json"),
            Some("application/ld+json"),
            Some("application/xml"),
            Some("text/event-stream"),
        ] {
            assert!(content_type_is_text(ok), "{ok:?}");
        }
        for bad in [
            Some("image/png"),
            Some("audio/mpeg"),
            Some("video/mp4"),
            Some("application/pdf"),
            Some("application/zip"),
            Some("application/x-msdownload"),
            Some("font/woff2"),
        ] {
            assert!(!content_type_is_text(bad), "{bad:?}");
        }
    }

    // ── 错误映射 ──
    #[test]
    fn error_codes_and_no_url_leak() {
        assert_eq!(PreviewError::Timeout.code(), "ERR_TIMEOUT");
        assert_eq!(PreviewError::Network.code(), "ERR_NETWORK");
        assert_eq!(PreviewError::Binary.code(), "ERR_UNSUPPORTED");
        assert_eq!(PreviewError::HostNotAllowed.code(), "ERR_UNSUPPORTED");
        assert_eq!(PreviewError::Http { status: 401 }.code(), "ERR_AUTH_EXPIRED");
        assert_eq!(PreviewError::Http { status: 403 }.code(), "ERR_AUTH_EXPIRED");
        assert_eq!(PreviewError::Http { status: 404 }.code(), "ERR_NOT_FOUND");
        assert_eq!(PreviewError::Http { status: 410 }.code(), "ERR_NOT_FOUND");
        assert_eq!(PreviewError::Http { status: 504 }.code(), "ERR_TIMEOUT");
        assert_eq!(PreviewError::Http { status: 429 }.code(), "ERR_API");
        assert_eq!(PreviewError::Http { status: 503 }.code(), "ERR_NETWORK");
        assert_eq!(PreviewError::Http { status: 418 }.code(), "ERR_API");
        let msg = PreviewError::Http { status: 403 }.to_ipc_err();
        assert!(msg.starts_with("ERR_AUTH_EXPIRED:"));
        assert!(msg.contains("403"));
        assert!(!msg.contains("http://") && !msg.contains("https://"));
        assert!(!PreviewError::HostNotAllowed.to_ipc_err().contains("http"));
        assert_eq!(PreviewError::Http { status: 404 }.to_ipc_err(), "ERR_NOT_FOUND:预览内容不存在或已过期（HTTP 404）");
    }
}
