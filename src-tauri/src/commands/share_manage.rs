//! “我的分享”管理 IPC：创建分享、列出我发出/我收到的分享、取消分享。
//! Tauri 命令与 AI CLI/MCP 共用这里的实现（`*_impl`），保证校验与错误文案一致。

use std::sync::Arc;

use tauri::State;

use crate::protocol::share_manage_api::{
    self, CreateShareInput, CreatedShare, RevokeSharesResult, SharePage,
};
use crate::protocol::to_ipc_err;
use crate::state::AppState;

/// 创建分享。`item_ids` 为文件/文件夹的 contentID（1..=50 项）。
pub async fn create_share_impl(
    state: &AppState,
    input: CreateShareInput,
) -> Result<CreatedShare, String> {
    let client = state.client();
    share_manage_api::create_share(&client, &input)
        .await
        .map_err(to_ipc_err)
}

/// 列出我的分享。`qry_type`：1 我发出的、2 我收到的；`page` 从 1 开始，`page_size` 1..=100。
pub async fn list_shares_impl(
    state: &AppState,
    qry_type: i64,
    page: u32,
    page_size: u32,
) -> Result<SharePage, String> {
    let client = state.client();
    share_manage_api::list_shares(&client, qry_type, page, page_size)
        .await
        .map_err(to_ipc_err)
}

/// 取消分享（逐个调用，返回逐项成败）。
pub async fn revoke_shares_impl(
    state: &AppState,
    link_ids: Vec<String>,
) -> Result<RevokeSharesResult, String> {
    let client = state.client();
    share_manage_api::revoke_shares(&client, &link_ids)
        .await
        .map_err(to_ipc_err)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_share(
    item_ids: Vec<String>,
    expires: String,
    password: String,
    name: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<CreatedShare, String> {
    let input = CreateShareInput {
        item_ids,
        expires,
        password,
        name: name.unwrap_or_default(),
    };
    create_share_impl(&state, input).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn list_my_shares(
    qry_type: Option<i64>,
    page: Option<u32>,
    page_size: Option<u32>,
    state: State<'_, Arc<AppState>>,
) -> Result<SharePage, String> {
    let qry_type = qry_type.unwrap_or(1);
    let page = page.unwrap_or(1);
    let page_size = page_size.unwrap_or(share_manage_api::DEFAULT_PAGE_SIZE);
    list_shares_impl(&state, qry_type, page, page_size).await
}

#[tauri::command(rename_all = "camelCase")]
pub async fn revoke_shares(
    link_ids: Vec<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<RevokeSharesResult, String> {
    revoke_shares_impl(&state, link_ids).await
}
