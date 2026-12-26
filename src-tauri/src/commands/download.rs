use std::path::Path;
use std::sync::Arc;

use serde_json::json;
use tauri::State;

use crate::path_utils::{sanitize_download_name, unique_download_name, validate_dir_common};
use crate::protocol::to_ipc_err;
use crate::state::AppState;
use crate::types::{
    AddDownloadsResult, DownloadDirValidation, DownloadEngineStatus, DownloadSourceKind, DownloadTask,
    FileItem, TaskFailure, TransferSettings,
};

pub fn path_err_for_validation(v: &DownloadDirValidation) -> String {
    let err = v.error.clone().unwrap_or_else(|| "路径不可用".into());
    let is_perm = ["权限", "不可写", "写入", "探针", "创建目录", "拒绝访问"].iter().any(|k| err.contains(k));
    if is_perm {
        format!("ERR_PATH_NOT_WRITABLE:下载路径不可写，请更换目录或以管理员权限运行（{err}）")
    } else {
        format!("ERR_PATH_INVALID:路径不可用：{err}")
    }
}

pub(crate) fn resolve_target_dir(state: &AppState, dir: Option<String>) -> Result<String, String> {
    if let Some(d) = dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let v = validate_dir_common(d);
        if !v.valid { return Err(path_err_for_validation(&v)); }
        return Ok(v.normalized_path);
    }
    let default_dir = state.settings.lock().default_download_dir.clone();
    let v = validate_dir_common(&default_dir);
    if v.valid { Ok(v.normalized_path) } else { Err(path_err_for_validation(&v)) }
}

pub(crate) async fn add_cloud_items(
    state: &Arc<AppState>,
    items: Option<Vec<FileItem>>,
    remote_paths: Option<Vec<String>>,
    dir: Option<String>,
    forced: Option<(String, String)>,
) -> Result<AddDownloadsResult, String> {
    let target_dir = resolve_target_dir(state, dir)?;
    let forced_target = if let Some((fd, fo)) = &forced {
        let v = validate_dir_common(fd);
        if !v.valid { return Err(path_err_for_validation(&v)); }
        Some((v.normalized_path, sanitize_download_name(fo)))
    } else { None };

    let client = state.client();
    client.init_hosts().await.map_err(to_ipc_err)?;
    let domain = client.domain_type();
    let now_ms = crate::protocol::now_ms();

    let mut work: Vec<(FileItem, Option<String>)> = Vec::new();
    let mut failed: Vec<TaskFailure> = Vec::new();
    for it in items.unwrap_or_default() {
        if it.is_dir {
            failed.push(TaskFailure { path: it.name, error: "ERR_API:不能对目录取下载链接".into() });
        } else {
            work.push((it, None));
        }
    }
    for rp in remote_paths.unwrap_or_default() {
        let rp = rp.trim();
        if rp.is_empty() { continue; }
        match client.resolve(rp).await {
            Ok(it) if it.is_dir => failed.push(TaskFailure { path: rp.to_string(), error: "ERR_API:不能对目录取下载链接".into() }),
            Ok(it) => work.push((it, Some(rp.to_string()))),
            Err(e) => failed.push(TaskFailure { path: rp.to_string(), error: to_ipc_err(e) }),
        }
    }

    let mut seen = std::collections::HashSet::new();
    work.retain(|(it, _)| seen.insert(it.id.clone()));

    let mut gids = Vec::new();
    for (item, rp) in work {
        match client.download_url_for(&item, &domain).await {
            Ok(url) => {
                let out = if let Some((_, fo)) = &forced_target {
                    fo.clone()
                } else {
                    unique_download_name(Path::new(&target_dir), &item.name)
                };
                let use_dir = forced_target.as_ref().map(|(fd, _)| fd.as_str()).unwrap_or(&target_dir);
                let item_label = item.name.clone();
                match state.aria2.add_download(&url, use_dir, &out, DownloadSourceKind::Cloud, rp, Some(item), Some(domain.clone()), now_ms).await {
                    Ok(gid) => gids.push(gid),
                    Err(e) => failed.push(TaskFailure { path: item_label, error: e }),
                }
            }
            Err(e) => failed.push(TaskFailure { path: item.name, error: to_ipc_err(e) }),
        }
    }
    state.aria2.refresh_and_emit().await;
    if gids.is_empty() {
        let reason = failed.first().map(|f| f.error.as_str()).unwrap_or("没有可下载的文件");
        return Err(format!("ERR_TASK_START_FAILED:任务启动失败：{reason}"));
    }
    Ok(AddDownloadsResult { gids, failed })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn add_cloud_downloads(items: Option<Vec<FileItem>>, remote_paths: Option<Vec<String>>, dir: Option<String>, state: State<'_, Arc<AppState>>) -> Result<AddDownloadsResult, String> {
    add_cloud_items(&state, items, remote_paths, dir, None).await
}

pub(crate) async fn add_url_items(
    state: &Arc<AppState>,
    urls: Vec<String>,
    dir: Option<String>,
) -> Result<AddDownloadsResult, String> {
    let target_dir = resolve_target_dir(state, dir)?;
    let mut flat = Vec::new();
    for chunk in urls {
        for line in chunk.split(['\n', '\r']) {
            let t = line.trim();
            if !t.is_empty() { flat.push(t.to_string()); }
        }
    }
    let mut gids = Vec::new();
    let mut failed = Vec::new();
    let now = crate::protocol::now_ms();
    for u in flat {
        if !(u.starts_with("http://") || u.starts_with("https://")) {
            failed.push(TaskFailure { path: u, error: "仅支持 HTTP/HTTPS 直链地址".into() });
            continue;
        }
        let raw_name = url::Url::parse(&u).ok()
            .and_then(|p| p.path_segments().map(|s| s.filter(|x| !x.is_empty()).last().map(str::to_string)))
            .flatten()
            .map(|n| crate::protocol::json_ext::url_decode(&n))
            .unwrap_or_else(|| "download".to_string());
        let out = unique_download_name(Path::new(&target_dir), &raw_name);
        match state.aria2.add_download(&u, &target_dir, &out, DownloadSourceKind::Url, None, None, None, now).await {
            Ok(g) => gids.push(g),
            Err(e) => failed.push(TaskFailure { path: u, error: e }),
        }
    }
    state.aria2.refresh_and_emit().await;
    if gids.is_empty() {
        let reason = failed.first().map(|f| f.error.as_str()).unwrap_or("未提供有效下载地址");
        return Err(format!("ERR_TASK_START_FAILED:{reason}"));
    }
    Ok(AddDownloadsResult { gids, failed })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn add_url_downloads(urls: Vec<String>, dir: Option<String>, state: State<'_, Arc<AppState>>) -> Result<AddDownloadsResult, String> {
    add_url_items(&state, urls, dir).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_downloads(state: State<'_, Arc<AppState>>) -> Result<Vec<DownloadTask>, String> {
    Ok(state.aria2.tasks.lock().clone())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn pause_download(gid: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.aria2.pause_gid(&gid).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn resume_download(gid: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.aria2.resume_gid(&gid).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn remove_download(gid: String, delete_files: Option<bool>, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    let _ = delete_files; // 契约硬约束：永不删除本地文件
    state.aria2.remove_gid(&gid).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn retry_download(gid: String, state: State<'_, Arc<AppState>>) -> Result<String, String> {
    let meta = state.aria2.meta_of(&gid).ok_or_else(|| "ERR_NOT_FOUND:未找到该下载任务的元数据，请重新添加下载".to_string())?;
    if let Some(task) = state.aria2.cached_task(&gid) {
        if !matches!(task.status, crate::types::DownloadStatus::Error
            | crate::types::DownloadStatus::Removed
            | crate::types::DownloadStatus::Complete) {
            return Err(format!("ERR_TASK_STATE:当前任务状态为 {:?}，仅失败、已移除或已完成任务可重试", task.status));
        }
    }
    let new_url = if meta.source_kind == DownloadSourceKind::Cloud {
        let client = state.client();
        if let Some(item) = &meta.cloud_item {
            let dom = meta.cloud_domain.clone().unwrap_or_else(|| client.domain_type());
            client.download_url_for(item, &dom).await.map_err(to_ipc_err)?
        } else if let Some(rp) = &meta.remote_path {
            let it = client.resolve(rp).await.map_err(to_ipc_err)?;
            let dom = client.domain_type();
            client.download_url_for(&it, &dom).await.map_err(to_ipc_err)?
        } else {
            meta.url.clone()
        }
    } else {
        meta.url.clone()
    };
    state.aria2.replace_retry(&gid, &new_url).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn pause_all_downloads(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.aria2.pause_all().await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn resume_all_downloads(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.aria2.resume_all().await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn restart_aria2_engine(state: State<'_, Arc<AppState>>) -> Result<DownloadEngineStatus, String> {
    let ts = state.transfer_settings();
    state.aria2.restart(&ts).await.map_err(|e| if e.starts_with("ERR_") { e } else { format!("ERR_ARIA2_CONNECT:{e}") })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_download_engine_status(state: State<'_, Arc<AppState>>) -> Result<DownloadEngineStatus, String> {
    Ok(state.aria2.get_status())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_download_dir(state: State<'_, Arc<AppState>>) -> Result<String, String> {
    Ok(state.transfer_settings().default_download_dir)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn validate_download_dir(path: String) -> Result<DownloadDirValidation, String> {
    Ok(validate_dir_common(&path))
}

#[tauri::command(rename_all = "camelCase")]
pub async fn set_download_dir(path: String, state: State<'_, Arc<AppState>>) -> Result<TransferSettings, String> {
    let v = validate_dir_common(&path);
    if !v.valid {
        return Err(path_err_for_validation(&v));
    }
    state.settings.lock().default_download_dir = v.normalized_path.clone();
    state.persist_settings()?;
    let _ = state.aria2.change_global_options(json!({"dir": v.normalized_path})).await;
    Ok(state.transfer_settings())
}
