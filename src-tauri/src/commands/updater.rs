//! Desktop-only update commands. These are intentionally not exposed through
//! the AI ops / MCP surface: a GUI update is installed only by the person at
//! the desktop after explicit confirmation.

use std::sync::Arc;

use tauri::{AppHandle, State};

use crate::state::AppState;
use crate::updater::{
    collect_activity, UpdateActivity, UpdateManager, UpdateSnapshot,
};

#[tauri::command]
pub fn get_update_status(manager: State<'_, Arc<UpdateManager>>) -> UpdateSnapshot {
    manager.status()
}

/// Reports active upload/download counts from the authoritative backend
/// queues, so the UI can warn before closing the app for an installation.
#[tauri::command]
pub fn get_update_activity(state: State<'_, AppState>) -> UpdateActivity {
    collect_activity(&state)
}

/// Explicit user action only. No startup call, interval, or background poll.
#[tauri::command]
pub async fn check_for_update(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
) -> Result<UpdateSnapshot, String> {
    manager.check(&app).await
}

#[tauri::command]
pub async fn download_update(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
) -> Result<UpdateSnapshot, String> {
    manager.download(&app).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn install_update(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
    state: State<'_, AppState>,
    confirm_active_tasks: bool,
) -> Result<UpdateSnapshot, String> {
    manager.install(&app, &state, confirm_active_tasks).await
}

#[tauri::command(rename_all = "camelCase")]
pub fn restart_for_update(
    app: AppHandle,
    manager: State<'_, Arc<UpdateManager>>,
    state: State<'_, AppState>,
    confirm_active_tasks: bool,
) -> Result<(), String> {
    manager.restart_if_installed(&app, &state, confirm_active_tasks)
}
