use std::sync::Arc;

use tauri::State;

use crate::state::AppState;
use crate::types::{EnqueueUploadResult, FileItem, TransferSettings, TransferTask};

#[tauri::command(rename_all = "camelCase")]
pub async fn enqueue_upload(local_paths: Vec<String>, remote_dir: String, state: State<'_, Arc<AppState>>) -> Result<EnqueueUploadResult, String> {
    let task_ids = state.uploads.enqueue(local_paths, remote_dir)?;
    Ok(EnqueueUploadResult { task_ids })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn enqueue_download(
    remote_paths: Option<Vec<String>>,
    items: Option<Vec<FileItem>>,
    local_dir: String,
    single_file_save_path: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Vec<String>, String> {
    let forced = single_file_save_path.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|sp| {
        let p = std::path::PathBuf::from(sp);
        let d = p.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| local_dir.clone());
        let f = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
        (d, f)
    });
    let res = super::download::add_cloud_items(&state, items, remote_paths, Some(local_dir), forced).await?;
    Ok(res.gids)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn pause_transfer(task_id: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.uploads.pause(&task_id)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn resume_transfer(task_id: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.uploads.resume(&task_id)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn cancel_transfer(task_id: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.uploads.cancel(&task_id)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn retry_transfer(task_id: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.uploads.retry(&task_id)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn clear_completed_transfers(state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.uploads.clear_completed();
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_transfers(state: State<'_, Arc<AppState>>) -> Result<Vec<TransferTask>, String> {
    Ok(state.uploads.list())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_transfer_settings(state: State<'_, Arc<AppState>>) -> Result<TransferSettings, String> {
    Ok(state.transfer_settings())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn set_transfer_settings(settings: TransferSettings, state: State<'_, Arc<AppState>>) -> Result<TransferSettings, String> {
    let effective = state.update_transfer_settings(settings)?;
    let _ = state.aria2.apply_download_settings(&effective).await;
    Ok(effective)
}
