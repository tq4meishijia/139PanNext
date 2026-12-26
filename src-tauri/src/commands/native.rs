use std::path::Path;
use std::sync::Arc;

use tauri::State;

use crate::credential::{credential_path_in, legacy_config_path};
use crate::state::AppState;
use crate::types::{AppPaths, SecurityInfo};

#[tauri::command]
pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command(rename_all = "camelCase")]
pub async fn open_local_path(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if !p.exists() {
        return Err(format!("ERR_NOT_FOUND:本地路径不存在：{path}"));
    }
    let mut cmd = std::process::Command::new("explorer.exe");
    if p.is_dir() {
        cmd.arg(&path);
    } else {
        cmd.arg(format!("/select,{}", path));
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.spawn().map_err(|e| format!("ERR_NOT_FOUND:打开资源管理器失败：{e}"))?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_security_info(state: State<'_, Arc<AppState>>) -> Result<SecurityInfo, String> {
    Ok(SecurityInfo {
        storage_mode: "dpapi".into(),
        credential_path: state.credential_path.to_string_lossy().to_string(),
        legacy_plaintext_exists: legacy_config_path().exists(),
        settings_corrupt_recovered: state.settings_corrupt_recovered,
    })
}

#[tauri::command(rename_all = "camelCase")]
pub async fn get_app_paths(state: State<'_, Arc<AppState>>) -> Result<AppPaths, String> {
    let manifest_bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries/aria2c-x86_64-pc-windows-msvc.exe");
    let aria2_path = crate::aria2::resolve_aria2_binary(None).unwrap_or_else(|_| manifest_bin);
    let app_dir = &state.app_data_dir;
    let _ = credential_path_in(app_dir);
    Ok(AppPaths {
        app_data_dir: app_dir.to_string_lossy().to_string(),
        config_dir: app_dir.to_string_lossy().to_string(),
        credential_path: state.credential_path.to_string_lossy().to_string(),
        settings_path: state.settings_path.to_string_lossy().to_string(),
        default_download_dir: state.transfer_settings().default_download_dir,
        legacy_config_path: legacy_config_path().to_string_lossy().to_string(),
        aria2_bin_path: aria2_path.to_string_lossy().to_string(),
    })
}
