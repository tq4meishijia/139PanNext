//! F01 回收站 Tauri 命令（personal_new 域）。
//!
//! 统一复用 `AppState.client()`（沿用现有单账号会话）；所有错误以 `ERR_*` 文本返回，
//! 前端按 `parseIpcError` 展示，不做“假成功”。命令不做任何本地文件删除（D10）。

use std::sync::Arc;

use tauri::State;

use crate::protocol::to_ipc_err;
use crate::state::AppState;
use crate::types::{RecycleListResult, RecycleTaskResult};

/// 拉取一页回收站列表。`cursor` 为空/缺省表示首页；`page_size` 缺省 100（上限 100）。
#[tauri::command(rename_all = "camelCase")]
pub async fn recycle_list(
    cursor: Option<String>,
    page_size: Option<u32>,
    state: State<'_, Arc<AppState>>,
) -> Result<RecycleListResult, String> {
    let client = state.client();
    client
        .recycle_list(cursor.as_deref(), page_size.unwrap_or(100))
        .await
        .map_err(to_ipc_err)
}

/// 从回收站还原指定项目：提交 `/recyclebin/batchRestore` 并等待任务终态。
#[tauri::command(rename_all = "camelCase")]
pub async fn recycle_restore(
    file_ids: Vec<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<RecycleTaskResult, String> {
    let client = state.client();
    client.recycle_restore(&file_ids).await.map_err(to_ipc_err)
}

/// 永久删除回收站项目（不可恢复）：提交并等待任务终态。
#[tauri::command(rename_all = "camelCase")]
pub async fn recycle_delete_forever(
    file_ids: Vec<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<RecycleTaskResult, String> {
    let client = state.client();
    client
        .recycle_delete_forever(&file_ids)
        .await
        .map_err(to_ipc_err)
}

/// 清空回收站（不可恢复）：提交并等待任务终态。
#[tauri::command(rename_all = "camelCase")]
pub async fn recycle_clear(state: State<'_, Arc<AppState>>) -> Result<RecycleTaskResult, String> {
    let client = state.client();
    client.recycle_clear().await.map_err(to_ipc_err)
}
