use std::sync::Arc;

use tauri::State;

use crate::protocol::to_ipc_err;
use crate::state::AppState;
use crate::types::{BatchOpResult, FileItem, ListDirResult, TaskFailure};

const DOMAINS: [&str; 5] = ["personal_new", "personal", "family", "group", "share"];

#[tauri::command(rename_all = "camelCase")]
pub async fn list_dir(
    path: Option<String>,
    folder_id: Option<String>,
    domain: Option<String>,
    cloud_id: Option<String>,
    link_id: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<ListDirResult, String> {
    let client = state.client();
    let cur_domain = client.domain_type();
    let eff_domain = domain.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&cur_domain).to_string();
    if !DOMAINS.contains(&eff_domain.as_str()) {
        return Err(format!("ERR_SETTINGS_INVALID:不支持的存储域类型：{eff_domain}"));
    }

    let mut switched = false;
    {
        let mut d = client.data.write();
        if d.domain_type != eff_domain {
            d.domain_type = eff_domain.clone();
            switched = true;
        }
        if let Some(cid) = cloud_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if d.cloud_id != cid {
                d.cloud_id = cid.to_string();
                switched = true;
            }
        }
        if let Some(lid) = link_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if d.link_id != lid {
                d.link_id = lid.to_string();
                switched = true;
            }
        }
        if switched {
            d.invalidate_dir_cache();
        }
    }
    if switched {
        state.save_domain_settings_only();
    }

    if eff_domain != "share" {
        client.init_hosts().await.map_err(to_ipc_err)?;
    } else {
        client.init_hosts().await.map_err(to_ipc_err)?;
    }

    let fid_opt = folder_id.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let (resolved_folder_id, out_path, items) = if let Some(fid) = fid_opt {
        let items = client.list_dir_by_id(fid).await.map_err(to_ipc_err)?;
        let p = path.unwrap_or_default();
        (fid.to_string(), p, items)
    } else {
        let req_path = path.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("/");
        let target = client.resolve(req_path).await.map_err(to_ipc_err)?;
        if !target.is_dir {
            return Err(format!("ERR_NOT_DIR:不是目录：{req_path}"));
        }
        let items = client.list_dir_by_id(&target.id).await.map_err(to_ipc_err)?;
        (target.id, req_path.to_string(), items)
    };

    let quota = client.data.read().quota_cache.clone();
    Ok(ListDirResult {
        path: out_path,
        folder_id: resolved_folder_id,
        domain: eff_domain,
        items,
        quota,
    })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn create_folder(parent_path: String, name: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.client().create_folder(&parent_path, &name).await.map_err(to_ipc_err)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn rename_item(path: String, new_name: String, state: State<'_, Arc<AppState>>) -> Result<(), String> {
    state.client().rename_item(&path, &new_name).await.map_err(to_ipc_err)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn move_items(src_paths: Vec<String>, dst_dir: String, copy: bool, state: State<'_, Arc<AppState>>) -> Result<BatchOpResult, String> {
    let client = state.client();
    client.need_personal_new(if copy { "move/copy" } else { "move/copy" }).map_err(to_ipc_err)?;
    let target = client.resolve(&dst_dir).await.map_err(to_ipc_err)?;
    if !target.is_dir {
        return Err("ERR_NOT_DIR:目标不是目录".into());
    }
    let total = src_paths.len();
    let mut succeeded = 0usize;
    let mut failed = Vec::new();
    for src in src_paths {
        match client.move_one(&src, &dst_dir, copy).await {
            Ok(()) => succeeded += 1,
            Err(e) => failed.push(TaskFailure { path: src, error: to_ipc_err(e) }),
        }
    }
    client.clear_dir_cache();
    Ok(BatchOpResult { total, succeeded, failed })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn remove_items(paths: Vec<String>, state: State<'_, Arc<AppState>>) -> Result<BatchOpResult, String> {
    let client = state.client();
    client.need_personal_new("remove").map_err(to_ipc_err)?;
    let total = paths.len();
    let mut succeeded = 0usize;
    let mut failed = Vec::new();
    for p in paths {
        match client.trash_one(&p).await {
            Ok(()) => succeeded += 1,
            Err(e) => failed.push(TaskFailure { path: p, error: to_ipc_err(e) }),
        }
    }
    client.clear_dir_cache();
    Ok(BatchOpResult { total, succeeded, failed })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_download_url(
    remote_path: Option<String>,
    item: Option<FileItem>,
    domain: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<String, String> {
    let client = state.client();
    let eff_domain = domain.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| client.domain_type());
    let target_item = if let Some(it) = item {
        it
    } else if let Some(rp) = remote_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        client.resolve(rp).await.map_err(to_ipc_err)?
    } else {
        return Err("ERR_API:请提供 item 或 remotePath 参数".into());
    };
    client.download_url_for(&target_item, &eff_domain).await.map_err(to_ipc_err)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn share_list(link_id: String, password: Option<String>, node_id: Option<String>, state: State<'_, Arc<AppState>>) -> Result<Vec<FileItem>, String> {
    let lid = link_id.trim();
    if lid.is_empty() {
        return Err("ERR_API:linkId 不能为空".into());
    }
    let client = state.client();
    client.init_hosts().await.map_err(to_ipc_err)?;
    let raw_node = node_id.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("root");
    let nid = if raw_node.contains('|') { raw_node.rsplit('|').next().unwrap_or("root") } else { raw_node };
    let pwd = password.as_deref().unwrap_or("").trim().to_string();
    let items = client.share_list(lid, &pwd, nid).await.map_err(to_ipc_err)?;
    {
        let mut d = client.data.write();
        d.set_share_session(lid.to_string(), pwd);
    }
    Ok(items)
}

#[tauri::command(rename_all = "camelCase")]
pub async fn share_download_url(link_id: String, password: Option<String>, co_id: String, state: State<'_, Arc<AppState>>) -> Result<String, String> {
    if co_id.trim().is_empty() {
        return Err("ERR_API:coId 不能为空".into());
    }
    let client = state.client();
    let (lid, pwd) = {
        let d = client.data.read();
        d.share_session.as_ref()
            .map(|s| (s.link_id.clone(), s.password.clone()))
            .unwrap_or_else(|| (link_id.trim().to_string(), password.as_deref().unwrap_or("").trim().to_string()))
    };
    let lid = if lid.is_empty() { link_id.trim().to_string() } else { lid };
    if lid.is_empty() {
        return Err("ERR_API:请先打开分享链接".into());
    }
    client.share_download_url(&lid, &pwd, co_id.trim()).await.map_err(to_ipc_err)
}
