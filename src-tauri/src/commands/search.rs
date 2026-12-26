//! F05 全局搜索 IPC 命令层（只做参数透传，协议/解析见 `protocol::search`）。

use std::sync::Arc;

use tauri::State;

use crate::protocol::search::{search_files as do_search, SearchFilesResult};
use crate::protocol::to_ipc_err;
use crate::state::AppState;

/// 全盘关键词搜索。
///
/// 前端调用：`invoke('search_files', { keyword, fileType?, page?, pageSize? })`
/// （Tauri 的 `rename_all = "camelCase"` 把 `file_type` 映射为 `fileType`，
/// 避免 Rust 关键字 `type` 作为参数名；AI op `search_files` 的公开参数名仍是 `type`）。
#[tauri::command(rename_all = "camelCase")]
pub async fn search_files(
    keyword: String,
    file_type: Option<String>,
    page: Option<u32>,
    page_size: Option<u32>,
    state: State<'_, Arc<AppState>>,
) -> Result<SearchFilesResult, String> {
    let client = state.client();
    do_search(&client, &keyword, file_type.as_deref(), page, page_size)
        .await
        .map_err(to_ipc_err)
}
