//! F13 本机收藏 / 标签 Tauri 命令：薄封装，核心逻辑全部在 `features::favorites_store`。
//!
//! - 数据只写应用数据目录 `favorites.json`，不发任何网络请求、不写云盘；
//! - account key 来源：`AppState::status().account`（完整账号，非脱敏值；`build_app_status` 已处理从
//!   authorization 推导账号的逻辑）。F07 多账号把当前会话切到目标账号后，这里自动落到对应账号桶；
//! - 同一进程内用 `STORE_LOCK` 串行化「读-改-写」，避免快速连点或批量操作互相覆盖。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tauri::State;

use crate::features::favorites_store::{self, Bucket, FavoritesFile, LoadedFavorites};
use crate::state::AppState;

static STORE_LOCK: Mutex<()> = Mutex::new(());

fn lock_store() -> std::sync::MutexGuard<'static, ()> {
    STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn store_path(state: &AppState) -> PathBuf {
    state.app_data_dir.join(favorites_store::FAVORITES_FILENAME)
}

fn key_for(state: &AppState, domain: Option<&str>, cloud_id: Option<&str>) -> Result<String, String> {
    let account = state.status().account;
    favorites_store::bucket_key(&account, domain.unwrap_or(""), cloud_id.unwrap_or(""))
}

/// 读取并在必要时落盘修复：
/// - 损坏/未知版本：`load` 已把原文件备份为 `favorites.json.corrupt-<ms>` / `.unsupported-<ms>`，
///   这里把恢复出的空数据写回，避免后续每次读取重复触发备份；
/// - 读时清洗（悬空标签引用等）发现修复时写回。
fn load_state(state: &AppState) -> FavoritesFile {
    let path = store_path(state);
    let loaded: LoadedFavorites = favorites_store::load(&path);
    if loaded.recovered_from_corruption || loaded.sanitized {
        if let Some(b) = &loaded.backup_path {
            eprintln!("[favorites] 本机收藏文件损坏或不兼容，已备份到 {}", b.display());
        }
        if let Err(e) = favorites_store::save(&path, &loaded.data) {
            eprintln!("[favorites] 修复后写回本机收藏失败：{e}");
        }
    }
    loaded.data
}

/// 串行执行一次「读 → 变更 → 仅在有变化时原子写回」，返回变更后的桶快照。
fn mutate_bucket<F>(state: &AppState, domain: Option<&str>, cloud_id: Option<&str>, f: F) -> Result<Bucket, String>
where
    F: FnOnce(&mut Bucket) -> Result<bool, String>,
{
    let _guard = lock_store();
    let path = store_path(state);
    let key = key_for(state, domain, cloud_id)?;
    let mut data = load_state(state);
    let mut bucket = data.buckets.get(&key).cloned().unwrap_or_default();
    let changed = f(&mut bucket)?;
    if changed {
        if bucket.is_empty() {
            data.buckets.remove(&key);
        } else {
            data.buckets.insert(key, bucket.clone());
        }
        favorites_store::save(&path, &data)?;
    }
    Ok(bucket)
}

#[tauri::command(rename_all = "camelCase")]
pub fn favorites_get(
    domain: Option<String>,
    cloud_id: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Bucket, String> {
    let _guard = lock_store();
    let key = key_for(&state, domain.as_deref(), cloud_id.as_deref())?;
    let data = load_state(&state);
    Ok(data.buckets.get(&key).cloned().unwrap_or_default())
}

#[tauri::command(rename_all = "camelCase")]
pub fn favorites_set_star(
    file_id: String,
    name: String,
    is_dir: bool,
    dir_path: Option<String>,
    starred: bool,
    domain: Option<String>,
    cloud_id: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Bucket, String> {
    let dir = dir_path.unwrap_or_default();
    let now = favorites_store::now_ms();
    mutate_bucket(&state, domain.as_deref(), cloud_id.as_deref(), move |b| {
        favorites_store::set_favorite(b, &file_id, &name, is_dir, &dir, starred, now)
    })
}

#[tauri::command(rename_all = "camelCase")]
pub fn favorites_create_tag(
    name: String,
    domain: Option<String>,
    cloud_id: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Bucket, String> {
    let now = favorites_store::now_ms();
    mutate_bucket(&state, domain.as_deref(), cloud_id.as_deref(), move |b| {
        let before = b.tags.len();
        favorites_store::create_tag(b, &name, now)?;
        Ok(b.tags.len() != before)
    })
}

#[tauri::command(rename_all = "camelCase")]
pub fn favorites_rename_tag(
    tag_id: String,
    name: String,
    domain: Option<String>,
    cloud_id: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Bucket, String> {
    let now = favorites_store::now_ms();
    mutate_bucket(&state, domain.as_deref(), cloud_id.as_deref(), move |b| {
        let before = b.clone();
        favorites_store::rename_tag(b, &tag_id, &name, now)?;
        Ok(*b != before)
    })
}

#[tauri::command(rename_all = "camelCase")]
pub fn favorites_delete_tag(
    tag_id: String,
    domain: Option<String>,
    cloud_id: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Bucket, String> {
    let now = favorites_store::now_ms();
    mutate_bucket(&state, domain.as_deref(), cloud_id.as_deref(), move |b| {
        favorites_store::delete_tag(b, &tag_id, now)
    })
}

#[tauri::command(rename_all = "camelCase")]
pub fn favorites_set_file_tags(
    file_id: String,
    tag_ids: Vec<String>,
    domain: Option<String>,
    cloud_id: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<Bucket, String> {
    let now = favorites_store::now_ms();
    mutate_bucket(&state, domain.as_deref(), cloud_id.as_deref(), move |b| {
        favorites_store::set_file_tags(b, &file_id, &tag_ids, now)
    })
}
