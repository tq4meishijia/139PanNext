//! 应用内文件预览（F11）：后端换取预览信息 / 抓取文本。
//!
//! - 图片 / 音频 / 视频 / PDF：经现有 `download_url_for` 换取临时签名直链，校验后交给前端原生控件加载；
//! - 文本 / 代码：后端用 reqwest 流式抓取最多 512 KB，UTF-8 lossy 解码并拒绝二进制内容；
//! - Office / WPS / 其他类型：明确返回不支持原因，不伪造预览。
//!
//! 日志与错误文案不包含签名直链（见 `protocol::preview`）。

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tauri::State;

use crate::protocol::preview::{
    classify_preview_kind, direct_preview_limit, fetch_text_preview, human_size,
    unsupported_reason, validate_preview_url, PreviewInfo, PreviewKind, PreviewMode, UrlPolicy,
    TEXT_PREVIEW_MAX_BYTES, TEXT_PREVIEW_TIMEOUT_SECS,
};
use crate::protocol::to_ipc_err;
use crate::state::AppState;
use crate::types::FileItem;

const DOMAINS: [&str; 5] = ["personal_new", "personal", "family", "group", "share"];

fn preview_http_client() -> Result<reqwest::Client, String> {
    static CELL: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CELL.get_or_init(|| {
        reqwest::Client::builder()
            // 重定向由 protocol::preview 手动处理并逐跳校验，禁用 reqwest 自动跟随。
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .user_agent(crate::protocol::UA_BROWSER)
            .build()
            .map_err(|_| "ERR_NETWORK:无法初始化预览 HTTP 客户端".to_string())
    })
    .clone()
}

/// 为单个文件生成预览信息。Tauri 命令与 AI op 共用同一实现。
pub async fn preview_for_item(
    state: &Arc<AppState>,
    item: &FileItem,
    domain: Option<&str>,
) -> Result<PreviewInfo, String> {
    let client = state.client();
    let eff_domain = domain
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| client.domain_type());
    if !DOMAINS.contains(&eff_domain.as_str()) {
        return Err(format!("ERR_UNSUPPORTED:不支持的存储域类型：{eff_domain}"));
    }
    if item.is_dir {
        return Err("ERR_UNSUPPORTED:文件夹不支持预览".into());
    }
    let kind = classify_preview_kind(&item.name);
    let size = item.size;
    match kind {
        PreviewKind::Office | PreviewKind::Unsupported => Ok(PreviewInfo::unsupported(
            kind,
            &item.name,
            size,
            unsupported_reason(kind),
        )),
        PreviewKind::Image | PreviewKind::Audio | PreviewKind::Video | PreviewKind::Pdf => {
            let limit = direct_preview_limit(kind);
            if size > limit {
                return Ok(PreviewInfo::unsupported(
                    kind,
                    &item.name,
                    size,
                    format!(
                        "文件较大（{}），暂不建议应用内预览，请下载后查看。",
                        human_size(size)
                    ),
                ));
            }
            let raw = client
                .download_url_for(item, &eff_domain)
                .await
                .map_err(to_ipc_err)?;
            let url = validate_preview_url(&raw, &UrlPolicy::default()).map_err(|e| e.to_ipc_err())?;
            Ok(PreviewInfo {
                kind,
                mode: PreviewMode::Url,
                name: item.name.clone(),
                size,
                url: Some(url.to_string()),
                text: None,
                truncated: false,
                max_bytes: None,
                encoding: None,
                lossy: false,
                reason: None,
            })
        }
        PreviewKind::Text => {
            let raw = client
                .download_url_for(item, &eff_domain)
                .await
                .map_err(to_ipc_err)?;
            let policy = UrlPolicy::default();
            let url = validate_preview_url(&raw, &policy).map_err(|e| e.to_ipc_err())?;
            let http = preview_http_client()?;
            let fetched = fetch_text_preview(
                &http,
                &url,
                &policy,
                TEXT_PREVIEW_MAX_BYTES,
                Duration::from_secs(TEXT_PREVIEW_TIMEOUT_SECS),
            )
            .await
            .map_err(|e| e.to_ipc_err())?;
            Ok(PreviewInfo {
                kind,
                mode: PreviewMode::Text,
                name: item.name.clone(),
                size,
                url: None,
                text: Some(fetched.text),
                truncated: fetched.truncated,
                max_bytes: Some(TEXT_PREVIEW_MAX_BYTES),
                encoding: Some(if fetched.lossy {
                    "utf-8-lossy".to_string()
                } else {
                    "utf-8".to_string()
                }),
                lossy: fetched.lossy,
                reason: None,
            })
        }
    }
}

/// 解析 `item` 或 `remotePath`，再生成预览信息。AI op 与 Tauri 命令共用。
pub async fn resolve_preview_target(
    state: &Arc<AppState>,
    item: Option<FileItem>,
    remote_path: Option<&str>,
) -> Result<FileItem, String> {
    if let Some(it) = item {
        return Ok(it);
    }
    if let Some(rp) = remote_path.map(str::trim).filter(|s| !s.is_empty()) {
        return state.client().resolve(rp).await.map_err(to_ipc_err);
    }
    Err("ERR_API:请提供 item 或 remotePath 参数".into())
}

/// Tauri 命令 `get_preview`：返回预览描述（直链 / 文本 / 不支持原因）。
#[tauri::command(rename_all = "camelCase")]
pub async fn get_preview(
    remote_path: Option<String>,
    item: Option<FileItem>,
    domain: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<PreviewInfo, String> {
    let target = resolve_preview_target(&state, item, remote_path.as_deref()).await?;
    preview_for_item(&state, &target, domain.as_deref()).await
}
