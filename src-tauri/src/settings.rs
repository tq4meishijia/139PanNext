use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::credential::atomic_write_bytes;
use crate::path_utils::validate_dir_common;
use crate::types::TransferSettings;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedSettings {
    #[serde(rename = "type", default = "default_type")]
    pub domain_type: String,
    #[serde(default, rename = "cloud_id", alias = "cloudId")]
    pub cloud_id: String,
    #[serde(default, rename = "link_id", alias = "linkId")]
    pub link_id: String,
    #[serde(default = "default_client_type", rename = "client_type", alias = "clientType")]
    pub client_type: String,
    #[serde(default, rename = "provider_root", alias = "providerRoot")]
    pub provider_root: String,
    #[serde(default)]
    pub download_concurrency: u32,
    #[serde(default)]
    pub upload_concurrency: u32,
    #[serde(default)]
    pub default_download_dir: String,
    #[serde(default)]
    pub max_upload_bps: u64,
    #[serde(default)]
    pub max_download_bps: u64,
    #[serde(default, rename = "last_account", alias = "lastAccount")]
    pub last_account: String,
    /// F21：「传输时阻止系统空闲睡眠」开关，默认开启；旧配置缺省时也视为开启。
    #[serde(default = "default_true")]
    pub prevent_sleep: bool,
}

fn default_type() -> String { "personal_new".into() }
fn default_client_type() -> String { "web".into() }
fn default_true() -> bool { true }

impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            domain_type: default_type(),
            cloud_id: String::new(),
            link_id: String::new(),
            client_type: default_client_type(),
            provider_root: String::new(),
            download_concurrency: 4,
            upload_concurrency: 2,
            default_download_dir: default_download_dir(),
            max_upload_bps: 0,
            max_download_bps: 0,
            last_account: String::new(),
            prevent_sleep: true,
        }
    }
}

pub fn default_download_dir() -> String {
    let base = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from)
        .map(|p| p.join("Downloads"))
        .unwrap_or_else(|| std::env::temp_dir());
    base.join("139PanNext").to_string_lossy().to_string()
}

impl PersistedSettings {
    pub fn normalize(&mut self) {
        if self.download_concurrency == 0 {
            self.download_concurrency = 4;
        }
        self.download_concurrency = self.download_concurrency.clamp(1, 32);
        if self.upload_concurrency == 0 {
            self.upload_concurrency = 2;
        }
        self.upload_concurrency = self.upload_concurrency.clamp(1, 16);
        if self.default_download_dir.trim().is_empty() {
            self.default_download_dir = default_download_dir();
        }
    }

    pub fn transfer_settings(&self) -> TransferSettings {
        TransferSettings {
            download_concurrency: self.download_concurrency,
            upload_concurrency: self.upload_concurrency,
            default_download_dir: self.default_download_dir.clone(),
            max_upload_bps: self.max_upload_bps,
            max_download_bps: self.max_download_bps,
        }
    }
}

/// 加载设置并返回「是否发生损坏回退」标志，供上层大声告警，避免静默重置。
pub fn load_settings_with_status(path: &Path) -> (PersistedSettings, bool) {
    if !path.exists() {
        let mut s = PersistedSettings::default();
        s.normalize();
        let _ = save_settings(path, &s);
        return (s, false);
    }
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<PersistedSettings>(&text) {
            Ok(mut s) => {
                s.normalize();
                (s, false)
            }
            Err(_) => {
                let backup = path.with_file_name(format!("settings.json.corrupt-{}", chrono::Local::now().timestamp()));
                let _ = std::fs::rename(path, &backup);
                let mut s = PersistedSettings::default();
                s.normalize();
                let _ = save_settings(path, &s);
                (s, true)
            }
        },
        Err(_) => {
            let mut s = PersistedSettings::default();
            s.normalize();
            (s, true)
        }
    }
}

pub fn load_settings(path: &Path) -> PersistedSettings {
    load_settings_with_status(path).0
}

pub fn save_settings(path: &Path, settings: &PersistedSettings) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(settings).map_err(|e| format!("序列化设置失败：{e}"))?;
    atomic_write_bytes(path, &bytes)
}

pub fn merge_transfer_settings(base: &PersistedSettings, next: &TransferSettings) -> Result<PersistedSettings, String> {
    let mut merged = base.clone();
    merged.download_concurrency = next.download_concurrency.clamp(1, 32);
    merged.upload_concurrency = next.upload_concurrency.clamp(1, 16);
    merged.max_upload_bps = next.max_upload_bps;
    merged.max_download_bps = next.max_download_bps;
    if next.default_download_dir.trim() != merged.default_download_dir {
        let v = validate_dir_common(&next.default_download_dir);
        if !v.valid {
            let err = v.error.unwrap_or_default();
            return Err(if err.contains("权限") || err.contains("不可写") {
                format!("ERR_PATH_NOT_WRITABLE:下载路径不可写，请更换目录或以管理员权限运行（{err}）")
            } else {
                format!("ERR_PATH_INVALID:路径不可用：{err}")
            });
        }
        merged.default_download_dir = v.normalized_path;
    }
    merged.normalize();
    Ok(merged)
}
