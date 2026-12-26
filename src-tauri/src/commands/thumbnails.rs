//! F22-A IPC 命令：缩略图获取（带磁盘缓存）与缓存统计/清空。

use std::sync::Arc;

use tauri::State;

use crate::features::thumbnail_cache::{
    ThumbnailCache, ThumbnailCacheStats, ThumbnailClearResult, ThumbnailResult,
};

/// 获取缩略图：命中磁盘缓存直接返回；否则由后端下载、校验、写入缓存后返回 data URL。
/// 参数 `url` 只接受 HTTPS 云盘白名单地址（后端会再次校验，不信任前端）。
#[tauri::command(rename_all = "camelCase")]
pub async fn f22_get_thumbnail(
    file_id: String,
    updated: String,
    url: String,
    cache: State<'_, Arc<ThumbnailCache>>,
) -> Result<ThumbnailResult, String> {
    let cache = cache.inner().clone();
    cache.get(file_id, updated, url).await
}

/// 缩略图缓存统计（条目数/占用/容量上限/命中/下载/失效/淘汰/损坏等）。
#[tauri::command]
pub async fn f22_get_thumbnail_cache_stats(
    cache: State<'_, Arc<ThumbnailCache>>,
) -> Result<ThumbnailCacheStats, String> {
    let cache = cache.inner().clone();
    tokio::task::spawn_blocking(move || cache.stats())
        .await
        .map_err(|_| "ERR_THUMB_STATS:读取缩略图缓存统计失败".to_string())
}

/// 清空缩略图磁盘缓存（只删缓存目录中本模块命名的条目）。
#[tauri::command]
pub async fn f22_clear_thumbnail_cache(
    cache: State<'_, Arc<ThumbnailCache>>,
) -> Result<ThumbnailClearResult, String> {
    let cache = cache.inner().clone();
    tokio::task::spawn_blocking(move || cache.clear())
        .await
        .map_err(|_| "ERR_THUMB_CACHE_CLEAR:清空缩略图缓存失败".to_string())?
}
