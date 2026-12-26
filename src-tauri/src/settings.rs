use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::credential::atomic_write_bytes;
use crate::path_utils::validate_dir_common;
use crate::types::{default_notify_on_complete, TransferSettings};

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
    /// 任务完成/失败系统通知开关；旧 settings.json 缺少该字段时默认开启。
    #[serde(default = "default_notify_on_complete")]
    pub notify_on_complete: bool,
    #[serde(default, rename = "last_account", alias = "lastAccount")]
    pub last_account: String,
    /// F21：「传输时阻止系统空闲睡眠」开关，默认开启；旧配置缺省时也视为开启。
    #[serde(default = "default_true")]
    pub prevent_sleep: bool,
    /// F18：桌面悬浮窗开启偏好（默认关闭；旧 settings.json 缺该字段时按 false 读取）。
    #[serde(default)]
    pub float_widget_enabled: bool,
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
            notify_on_complete: true,
            last_account: String::new(),
            prevent_sleep: true,
            float_widget_enabled: false,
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
            notify_on_complete: self.notify_on_complete,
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
    merged.notify_on_complete = next.notify_on_complete;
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

#[cfg(test)]
mod notify_compat_tests {
    use super::*;
    use std::fs;

    fn temp_file(tag: &str) -> std::path::PathBuf {
        // 放在 crate 的 target 目录下，避免系统临时目录在受限账户/沙箱下不可写。
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("f04-settings-tests");
        let _ = fs::create_dir_all(&dir);
        dir.join(format!(
            "pannext-f04-settings-{tag}-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    #[test]
    fn persisted_settings_default_enables_notify() {
        assert!(PersistedSettings::default().notify_on_complete);
        assert!(TransferSettings::default().notify_on_complete);
        assert!(default_notify_on_complete());
    }

    #[test]
    fn old_settings_json_without_notify_field_defaults_to_enabled() {
        let old = r#"{"downloadConcurrency":6,"uploadConcurrency":3,"defaultDownloadDir":"D:/Downloads","maxUploadBps":1024,"maxDownloadBps":2048}"#;
        let p: PersistedSettings = serde_json::from_str(old).unwrap();
        assert!(p.notify_on_complete);
        assert_eq!(p.download_concurrency, 6);
        assert_eq!(p.max_download_bps, 2048);
        let ts = p.transfer_settings();
        assert!(ts.notify_on_complete);
        assert_eq!(ts.upload_concurrency, 3);
    }

    #[test]
    fn persisted_settings_reads_explicit_false_and_roundtrips() {
        let p: PersistedSettings =
            serde_json::from_str(r#"{"notifyOnComplete":false}"#).unwrap();
        assert!(!p.notify_on_complete);
        let json = serde_json::to_string(&p).unwrap();
        let back: PersistedSettings = serde_json::from_str(&json).unwrap();
        assert!(!back.notify_on_complete);
    }

    #[test]
    fn transfer_settings_payload_compat_old_frontend_and_new_false() {
        let old = r#"{"downloadConcurrency":4,"uploadConcurrency":2,"defaultDownloadDir":"D:/Downloads","maxUploadBps":0,"maxDownloadBps":0}"#;
        let ts: TransferSettings = serde_json::from_str(old).unwrap();
        assert!(ts.notify_on_complete, "旧前端载荷缺少字段时应默认开启");
        let new = r#"{"downloadConcurrency":4,"uploadConcurrency":2,"defaultDownloadDir":"D:/Downloads","maxUploadBps":0,"maxDownloadBps":0,"notifyOnComplete":false}"#;
        let ts: TransferSettings = serde_json::from_str(new).unwrap();
        assert!(!ts.notify_on_complete);
        let out = serde_json::to_value(&ts).unwrap();
        assert_eq!(out.get("notifyOnComplete").and_then(|v| v.as_bool()), Some(false));
    }

    #[test]
    fn merge_transfer_settings_carries_toggle_both_directions() {
        let dir = default_download_dir();
        let base = PersistedSettings { default_download_dir: dir.clone(), ..PersistedSettings::default() };
        let next = TransferSettings { default_download_dir: dir.clone(), notify_on_complete: false, ..TransferSettings::default() };
        let merged = merge_transfer_settings(&base, &next).unwrap();
        assert!(!merged.notify_on_complete);
        assert!(!merged.transfer_settings().notify_on_complete);

        let base_off = PersistedSettings { default_download_dir: dir.clone(), notify_on_complete: false, ..PersistedSettings::default() };
        let next_on = TransferSettings { default_download_dir: dir, notify_on_complete: true, ..TransferSettings::default() };
        let merged_on = merge_transfer_settings(&base_off, &next_on).unwrap();
        assert!(merged_on.notify_on_complete);
    }

    #[test]
    fn disk_old_file_defaults_on_and_false_persists_across_save_load() {
        let path = temp_file("disk");
        let _ = fs::remove_file(&path);
        fs::write(&path, r#"{"downloadConcurrency":4}"#).unwrap();
        let (loaded, corrupt) = load_settings_with_status(&path);
        assert!(!corrupt);
        assert!(loaded.notify_on_complete);
        let _ = fs::remove_file(&path);

        let off = PersistedSettings { notify_on_complete: false, ..PersistedSettings::default() };
        save_settings(&path, &off).unwrap();
        let back = load_settings(&path);
        assert!(!back.notify_on_complete);
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("notifyOnComplete"));
        let _ = fs::remove_file(&path);
    }
}
