//! Signed, opt-in desktop updates.
//!
//! The updater deliberately has no background timer and never starts an
//! install without an explicit user command. Configuration comes from the
//! build-time Tauri config (`plugins.updater`) and is additionally inspected
//! here so a missing, insecure or downgrade-enabled configuration fails closed
//! before a request is made. The signing public key is public material; the
//! signing private key must only live in the release pipeline's secret store.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use semver::Version;
use serde::Serialize;
use serde_json::Value;
use tauri::AppHandle;
use tauri::Emitter;
use tauri_plugin_updater::{Error as PluginError, Update, UpdaterExt};

use crate::state::AppState;
use crate::types::{DownloadStatus, TransferStatus};

pub const UPDATE_STATUS_EVENT: &str = "update://status";
pub const UPDATE_PROGRESS_EVENT: &str = "update://progress";

pub const ERR_UPDATE_NOT_CONFIGURED: &str = "ERR_UPDATE_NOT_CONFIGURED";
pub const ERR_UPDATE_CONFIG_INVALID: &str = "ERR_UPDATE_CONFIG_INVALID";
pub const ERR_UPDATE_BUSY: &str = "ERR_UPDATE_BUSY";
pub const ERR_UPDATE_BUSY_READY: &str = "ERR_UPDATE_BUSY_READY";
pub const ERR_UPDATE_NOT_READY: &str = "ERR_UPDATE_NOT_READY";
pub const ERR_UPDATE_ACTIVE_TASKS: &str = "ERR_UPDATE_ACTIVE_TASKS";
pub const ERR_UPDATE_NETWORK: &str = "ERR_UPDATE_NETWORK";
pub const ERR_UPDATE_MANIFEST: &str = "ERR_UPDATE_MANIFEST";
pub const ERR_UPDATE_VERIFY: &str = "ERR_UPDATE_VERIFY";
pub const ERR_UPDATE_UNSUPPORTED: &str = "ERR_UPDATE_UNSUPPORTED";
pub const ERR_UPDATE_DOWNLOAD: &str = "ERR_UPDATE_DOWNLOAD";
pub const ERR_UPDATE_INSTALL: &str = "ERR_UPDATE_INSTALL";
pub const ERR_UPDATE_RESTART_FAILED: &str = "ERR_UPDATE_RESTART_FAILED";
pub const ERR_UPDATE_PENDING_RESTART: &str = "ERR_UPDATE_PENDING_RESTART";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    NotConfigured,
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    ReadyToInstall,
    Installing,
    InstalledPendingRestart,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureStage {
    Config,
    Check,
    Download,
    Install,
    Restart,
}

impl FailureStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::Check => "check",
            Self::Download => "download",
            Self::Install => "install",
            Self::Restart => "restart",
        }
    }
}

/// Serializable, sanitized error. Stable codes are consumed by the UI; the
/// message is user-facing and never includes headers, tokens or key material.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFailure {
    pub code: String,
    pub message: String,
    pub stage: String,
}

impl UpdateFailure {
    pub fn new(code: &str, message: impl Into<String>, stage: FailureStage) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            stage: stage.as_str().to_string(),
        }
    }

    pub fn ipc(&self) -> String {
        format!("{}:{}", self.code, self.message)
    }
}

fn not_configured() -> UpdateFailure {
    UpdateFailure::new(
        ERR_UPDATE_NOT_CONFIGURED,
        "更新服务未配置。此构建未设置更新地址与签名公钥，不会连接或下载任何更新。",
        FailureStage::Config,
    )
}

fn invalid_config(reason: &str) -> UpdateFailure {
    UpdateFailure::new(
        ERR_UPDATE_CONFIG_INVALID,
        format!("更新配置不安全或无效：{reason}。请修正受信任的构建配置。"),
        FailureStage::Config,
    )
}

/// Manifest-supplied artifact URLs are untrusted too. The plugin currently
/// only warns when an artifact URL is HTTP, so reject it explicitly before a
/// download or install can start. The request client below enforces HTTPS on
/// redirects as well (this helper alone cannot see a redirect target).
fn validate_download_url(url: &url::Url) -> Result<(), UpdateFailure> {
    if url.scheme() != "https" || url.host_str().is_none() {
        return Err(UpdateFailure::new(
            ERR_UPDATE_MANIFEST,
            "更新清单中的安装包下载地址必须使用 HTTPS，已拒绝该更新。",
            FailureStage::Check,
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(UpdateFailure::new(
            ERR_UPDATE_MANIFEST,
            "更新清单中的安装包下载地址不能包含账号或令牌。",
            FailureStage::Check,
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigStatus {
    NotConfigured,
    Invalid(String),
    Ready,
}

impl ConfigStatus {
    /// Validate the raw `plugins.updater` object embedded at build time.
    /// This is intentionally stricter than the plugin's deserializer: debug
    /// builds must not silently use HTTP, invalid certificates, silent install
    /// or downgrades either.
    pub fn inspect(raw: Option<&Value>) -> Self {
        let Some(raw) = raw else {
            return Self::NotConfigured;
        };
        let Some(obj) = raw.as_object() else {
            return Self::Invalid("updater 配置必须是对象".into());
        };

        for field in [
            "dangerousInsecureTransportProtocol",
            "dangerousAcceptInvalidCerts",
            "dangerousAcceptInvalidHostnames",
            "allowDowngrades",
        ] {
            if obj.get(field).and_then(Value::as_bool) == Some(true) {
                return Self::Invalid(format!("不允许启用 {field}"));
            }
        }
        if obj.get("requireSignedVersion").and_then(Value::as_bool) != Some(true) {
            return Self::Invalid("requireSignedVersion 必须为 true，以避免降级到旧的已签名版本".into());
        }
        if let Some(mode) = obj
            .get("windows")
            .and_then(Value::as_object)
            .and_then(|w| w.get("installMode"))
            .and_then(Value::as_str)
        {
            if mode.eq_ignore_ascii_case("quiet") {
                return Self::Invalid("Windows 安装模式不能是 quiet（不允许静默安装）".into());
            }
        }

        let pubkey = obj.get("pubkey").and_then(Value::as_str).unwrap_or("").trim();
        let endpoints_raw = obj.get("endpoints");
        let endpoints: Vec<&str> = match endpoints_raw {
            None => Vec::new(),
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    match item.as_str() {
                        Some(s) if !s.trim().is_empty() => out.push(s.trim()),
                        _ => return Self::Invalid("endpoints 中存在空值或非字符串地址".into()),
                    }
                }
                out
            }
            Some(_) => return Self::Invalid("endpoints 必须是 HTTPS 地址数组".into()),
        };

        if pubkey.is_empty() && endpoints.is_empty() {
            return Self::NotConfigured;
        }
        if pubkey.is_empty() || endpoints.is_empty() {
            return Self::Invalid("更新地址与签名公钥必须同时配置".into());
        }
        // A minisign public key is base64 text beginning with "RW" (legacy
        // base64) or "untrusted comment:" only for secret key files. Never
        // accept obvious private-key/encrypted-key documents as a public key.
        if pubkey.contains("PRIVATE KEY") || pubkey.contains("encrypted secret key") || pubkey.contains("minisign encrypted secret key") {
            return Self::Invalid("pubkey 位置不是签名公钥".into());
        }

        for endpoint in endpoints {
            let Ok(url) = url::Url::parse(endpoint) else {
                return Self::Invalid("更新地址无法解析".into());
            };
            if url.scheme() != "https" || url.host_str().is_none() {
                return Self::Invalid("更新地址必须使用 HTTPS 且包含主机名".into());
            }
            if !url.username().is_empty() || url.password().is_some() {
                return Self::Invalid("更新地址不能内嵌账号或令牌".into());
            }
        }
        Self::Ready
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    pub fn failure(&self) -> Option<UpdateFailure> {
        match self {
            Self::Ready => None,
            Self::NotConfigured => Some(not_configured()),
            Self::Invalid(reason) => Some(invalid_config(reason)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub version: String,
    pub notes: Option<String>,
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSnapshot {
    pub current_version: String,
    pub configured: bool,
    pub phase: UpdatePhase,
    pub update: Option<UpdateInfo>,
    pub progress: Option<UpdateProgress>,
    pub error: Option<UpdateFailure>,
    /// The official download API has no cancellation hook. Report the truth to
    /// the UI instead of showing a cancel button that cannot work.
    pub can_cancel: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressEvent {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateActivity {
    pub upload_ids: Vec<String>,
    pub download_ids: Vec<String>,
    pub uploads: usize,
    pub downloads: usize,
    pub total: usize,
}

impl UpdateActivity {
    pub fn message(&self) -> String {
        format!(
            "当前有 {} 个活动上传和 {} 个活动下载。安装会关闭应用并可能中断它们；请先暂停或选择稍后安装。",
            self.uploads, self.downloads
        )
    }
}

pub fn collect_activity(state: &AppState) -> UpdateActivity {
    let upload_ids: Vec<String> = state
        .uploads
        .list()
        .into_iter()
        .filter(|t| matches!(t.status, TransferStatus::Running | TransferStatus::Queued))
        .map(|t| t.id)
        .collect();
    let download_ids: Vec<String> = state
        .aria2
        .tasks
        .lock()
        .iter()
        .filter(|t| matches!(t.status, DownloadStatus::Active | DownloadStatus::Waiting))
        .map(|t| t.gid.clone())
        .collect();
    UpdateActivity {
        uploads: upload_ids.len(),
        downloads: download_ids.len(),
        total: upload_ids.len() + download_ids.len(),
        upload_ids,
        download_ids,
    }
}

/// Compare semantic versions strictly. Both values must be full SemVer
/// `MAJOR.MINOR.PATCH` (optional `v` prefix); pre-release precedence follows
/// SemVer 2.0.0, build metadata does not make a version newer.
pub fn is_newer_version(current: &str, candidate: &str) -> Result<bool, String> {
    let parse = |s: &str| Version::parse(s.trim().trim_start_matches('v')).map_err(|_| "版本号不符合语义化版本格式".to_string());
    Ok(parse(candidate)? > parse(current)?)
}

pub fn progress_percent(downloaded: u64, total: Option<u64>) -> Option<f64> {
    total.filter(|t| *t > 0).map(|t| ((downloaded.min(t) as f64 / t as f64) * 100.0).round().clamp(0.0, 100.0))
}

/// Pure, network-free update state machine. All plugin/network effects live in
/// `UpdateManager`; this part is covered by unit tests.
#[derive(Debug, Clone)]
pub struct UpdateMachine {
    pub current_version: String,
    pub config: ConfigStatus,
    pub phase: UpdatePhase,
    pub update: Option<UpdateInfo>,
    pub progress: Option<UpdateProgress>,
    pub error: Option<UpdateFailure>,
}

impl UpdateMachine {
    pub fn new(current_version: impl Into<String>, config: ConfigStatus) -> Self {
        Self {
            current_version: current_version.into(),
            config,
            phase: UpdatePhase::Idle,
            update: None,
            progress: None,
            error: None,
        }
    }

    pub fn snapshot(&self) -> UpdateSnapshot {
        let config_failure = self.config.failure();
        let (phase, error) = if let Some(f) = config_failure {
            (UpdatePhase::NotConfigured, Some(f))
        } else {
            (self.phase, self.error.clone())
        };
        UpdateSnapshot {
            current_version: self.current_version.clone(),
            configured: self.config.is_ready(),
            phase,
            update: self.update.clone(),
            progress: self.progress.clone(),
            error,
            can_cancel: false,
        }
    }

    pub fn begin_check(&mut self) -> Result<(), UpdateFailure> {
        if let Some(f) = self.config.failure() {
            return Err(f);
        }
        match self.phase {
            UpdatePhase::Checking | UpdatePhase::Downloading | UpdatePhase::Installing => {
                return Err(UpdateFailure::new(
                    ERR_UPDATE_BUSY,
                    "更新任务正在进行中，请等待当前操作完成。",
                    FailureStage::Check,
                ));
            }
            UpdatePhase::Available | UpdatePhase::ReadyToInstall => {
                return Err(UpdateFailure::new(
                    ERR_UPDATE_BUSY_READY,
                    "已有待处理的更新，请先安装、下载或稍后再检查。",
                    FailureStage::Check,
                ));
            }
            UpdatePhase::InstalledPendingRestart => {
                return Err(UpdateFailure::new(
                    ERR_UPDATE_PENDING_RESTART,
                    "更新已安装，请重启应用后再检查更新。",
                    FailureStage::Check,
                ));
            }
            _ => {}
        }
        self.phase = UpdatePhase::Checking;
        self.update = None;
        self.progress = None;
        self.error = None;
        Ok(())
    }

    /// Apply a successful `check()` result. The manager only calls this after
    /// the plugin returned; if no newer version is present, phase is UpToDate.
    pub fn finish_check_ok(&mut self, info: Option<UpdateInfo>) -> Result<(), UpdateFailure> {
        let Some(mut info) = info else {
            self.phase = UpdatePhase::UpToDate;
            self.update = None;
            self.progress = None;
            self.error = None;
            return Ok(());
        };
        // Defense in depth against downgrade announcements: never offer an
        // equal/older version even if a future plugin default changes.
        match is_newer_version(&self.current_version, &info.version) {
            Ok(true) => {
                info.current_version = self.current_version.clone();
                self.update = Some(info);
                self.phase = UpdatePhase::Available;
                self.progress = None;
                self.error = None;
                Ok(())
            }
            _ => {
                let f = UpdateFailure::new(
                    ERR_UPDATE_MANIFEST,
                    "更新清单提供的版本不高于当前版本或版本号无效，已拒绝该更新。",
                    FailureStage::Check,
                );
                self.phase = UpdatePhase::Failed;
                self.update = None;
                self.progress = None;
                self.error = Some(f.clone());
                Err(f)
            }
        }
    }

    pub fn finish_check_err(&mut self, failure: UpdateFailure) {
        self.phase = UpdatePhase::Failed;
        self.update = None;
        self.progress = None;
        self.error = Some(failure);
    }

    pub fn begin_download(&mut self) -> Result<(), UpdateFailure> {
        let retryable = self.phase == UpdatePhase::Available
            || (self.phase == UpdatePhase::Failed
                && self.error.as_ref().map(|e| e.stage.as_str()) == Some("download"));
        if !retryable {
            return Err(match self.phase {
                UpdatePhase::Downloading | UpdatePhase::Installing | UpdatePhase::Checking => {
                    UpdateFailure::new(ERR_UPDATE_BUSY, "更新任务正在进行中，请等待当前操作完成。", FailureStage::Download)
                }
                _ => UpdateFailure::new(
                    ERR_UPDATE_NOT_READY,
                    "当前没有可下载的更新，请先检查更新。",
                    FailureStage::Download,
                ),
            });
        }
        self.phase = UpdatePhase::Downloading;
        self.progress = Some(UpdateProgress {
            downloaded_bytes: 0,
            total_bytes: None,
            percent: None,
        });
        self.error = None;
        Ok(())
    }

    pub fn set_progress(&mut self, downloaded: u64, total: Option<u64>) {
        if self.phase != UpdatePhase::Downloading {
            return;
        }
        let total = total.filter(|t| *t > 0);
        self.progress = Some(UpdateProgress {
            downloaded_bytes: downloaded,
            total_bytes: total,
            percent: progress_percent(downloaded, total),
        });
    }

    pub fn finish_download_ok(&mut self) {
        self.phase = UpdatePhase::ReadyToInstall;
        self.error = None;
    }

    pub fn finish_download_err(&mut self, failure: UpdateFailure) {
        self.phase = UpdatePhase::Failed;
        self.progress = None;
        self.error = Some(failure);
    }

    /// Authorize installation. Active transfers block unless the user has
    /// explicitly confirmed continuing despite them. A second call while
    /// Installing is rejected, making repeated clicks harmless.
    pub fn begin_install(&mut self, active_tasks: usize, confirm_active_tasks: bool) -> Result<(), UpdateFailure> {
        if self.phase == UpdatePhase::Installing {
            return Err(UpdateFailure::new(
                ERR_UPDATE_BUSY,
                "正在启动安装程序，请勿重复操作。",
                FailureStage::Install,
            ));
        }
        let retryable = self.phase == UpdatePhase::ReadyToInstall
            || (self.phase == UpdatePhase::Failed
                && self.error.as_ref().map(|e| e.stage.as_str()) == Some("install"));
        if !retryable {
            return Err(UpdateFailure::new(
                ERR_UPDATE_NOT_READY,
                "更新尚未完成下载与签名校验，不能安装。",
                FailureStage::Install,
            ));
        }
        if active_tasks > 0 && !confirm_active_tasks {
            return Err(UpdateFailure::new(
                ERR_UPDATE_ACTIVE_TASKS,
                format!("检测到 {active_tasks} 个活动上传/下载任务，未确认前不会安装更新。"),
                FailureStage::Install,
            ));
        }
        self.phase = UpdatePhase::Installing;
        self.error = None;
        Ok(())
    }

    pub fn finish_install_ok(&mut self) -> Result<(), UpdateFailure> {
        if self.phase != UpdatePhase::Installing {
            return Err(UpdateFailure::new(
                ERR_UPDATE_NOT_READY,
                "当前不在安装阶段。",
                FailureStage::Install,
            ));
        }
        self.phase = UpdatePhase::InstalledPendingRestart;
        self.error = None;
        Ok(())
    }

    /// Recheck active transfers immediately before an explicit restart. The
    /// installed update remains pending if the user has not confirmed that
    /// interrupting the reported transfers is acceptable.
    pub fn authorize_restart(
        &self,
        active_tasks: usize,
        confirm_active_tasks: bool,
    ) -> Result<(), UpdateFailure> {
        if self.phase != UpdatePhase::InstalledPendingRestart {
            return Err(UpdateFailure::new(
                ERR_UPDATE_NOT_READY,
                "更新尚未安装完成，不能重启。",
                FailureStage::Restart,
            ));
        }
        if active_tasks > 0 && !confirm_active_tasks {
            return Err(UpdateFailure::new(
                ERR_UPDATE_ACTIVE_TASKS,
                format!("检测到 {active_tasks} 个活动上传/下载任务，未确认前不会重启应用。"),
                FailureStage::Restart,
            ));
        }
        Ok(())
    }

    pub fn finish_install_err(&mut self, failure: UpdateFailure) {
        self.phase = UpdatePhase::Failed;
        self.error = Some(failure);
    }
}

struct PreparedUpdate {
    update: Arc<Update>,
    info: UpdateInfo,
    /// Present only after the plugin returned bytes from `download()`, which
    /// has already verified the minisign signature over those exact bytes.
    bytes: Option<Arc<Vec<u8>>>,
}

struct Runtime {
    machine: UpdateMachine,
    prepared: Option<PreparedUpdate>,
}

pub struct UpdateManager {
    runtime: Mutex<Runtime>,
}

impl UpdateManager {
    pub fn new(current_version: impl Into<String>, config: ConfigStatus) -> Self {
        Self {
            runtime: Mutex::new(Runtime {
                machine: UpdateMachine::new(current_version, config),
                prepared: None,
            }),
        }
    }

    pub fn status(&self) -> UpdateSnapshot {
        self.runtime.lock().machine.snapshot()
    }

    fn emit_status(&self, app: &AppHandle) {
        let snapshot = self.status();
        let _ = app.emit(UPDATE_STATUS_EVENT, snapshot);
    }

    fn emit_progress(&self, app: &AppHandle, downloaded: u64, total: Option<u64>) {
        let event = UpdateProgressEvent {
            downloaded_bytes: downloaded,
            total_bytes: total.filter(|t| *t > 0),
            percent: progress_percent(downloaded, total),
        };
        let _ = app.emit(UPDATE_PROGRESS_EVENT, event);
    }

    /// Check the configured HTTPS endpoint for a newer signed release. This
    /// method performs a network request only when explicitly called.
    pub async fn check(&self, app: &AppHandle) -> Result<UpdateSnapshot, String> {
        {
            let mut rt = self.runtime.lock();
            rt.machine.begin_check().map_err(|f| f.ipc())?;
            rt.prepared = None;
        }
        self.emit_status(app);

        let result: Result<Option<(Update, UpdateInfo)>, UpdateFailure> = async {
            // Keep all transport decisions in the official plugin, but make
            // its reqwest client HTTPS-only. `https_only` also rejects a
            // redirect from an HTTPS manifest/artifact to a cleartext URL.
            // The plugin is pinned to the exact minor version because this
            // hook exposes its reqwest client builder.
            let updater = app
                .updater_builder()
                .configure_client(|builder| builder.https_only(true))
                .build()
                .map_err(|e| map_plugin_error(e, FailureStage::Check))?;
            let found = updater
                .check()
                .await
                .map_err(|e| map_plugin_error(e, FailureStage::Check))?;
            if let Some(ref update) = found {
                validate_download_url(&update.download_url)?;
            }
            Ok(found.map(|u| {
                let info = UpdateInfo {
                    current_version: self.runtime.lock().machine.current_version.clone(),
                    version: u.version.clone(),
                    notes: u.body.clone().filter(|s| !s.trim().is_empty()),
                    published_at: u
                        .date
                        .and_then(|d| {
                            chrono::DateTime::<chrono::Utc>::from_timestamp(d.unix_timestamp(), 0)
                        })
                        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
                };
                (u, info)
            }))
        }
        .await;

        let (snapshot, failure) = {
            let mut rt = self.runtime.lock();
            match result {
                Ok(found) => {
                    let info = found.as_ref().map(|(_, info)| info.clone());
                    match rt.machine.finish_check_ok(info) {
                        Ok(()) => {
                            rt.prepared = found.map(|(update, info)| PreparedUpdate {
                                update: Arc::new(update),
                                info,
                                bytes: None,
                            });
                            (rt.machine.snapshot(), None)
                        }
                        Err(f) => {
                            rt.prepared = None;
                            (rt.machine.snapshot(), Some(f))
                        }
                    }
                }
                Err(f) => {
                    rt.prepared = None;
                    rt.machine.finish_check_err(f.clone());
                    (rt.machine.snapshot(), Some(f))
                }
            }
        };
        self.emit_status(app);
        match failure {
            Some(f) => Err(f.ipc()),
            None => Ok(snapshot),
        }
    }

    /// Download and verify the new artifact in memory. Nothing is executed or
    /// installed here. The plugin has no cancellation API, so partial progress
    /// is never represented as a resumable/cancelable download.
    pub async fn download(&self, app: &AppHandle) -> Result<UpdateSnapshot, String> {
        let prepared = {
            let mut rt = self.runtime.lock();
            if let Some(existing) = rt.prepared.as_ref() {
                if let Err(f) = validate_download_url(&existing.update.download_url) {
                    rt.prepared = None;
                    rt.machine.finish_download_err(f.clone());
                    let snapshot = rt.machine.snapshot();
                    drop(rt);
                    let _ = app.emit(UPDATE_STATUS_EVENT, snapshot);
                    return Err(f.ipc());
                }
            }
            rt.machine.begin_download().map_err(|f| f.ipc())?;
            let Some(prepared) = rt.prepared.take() else {
                let f = UpdateFailure::new(
                    ERR_UPDATE_NOT_READY,
                    "没有可下载的更新，请重新检查更新。",
                    FailureStage::Download,
                );
                rt.machine.finish_download_err(f.clone());
                let snapshot = rt.machine.snapshot();
                drop(rt);
                let _ = app.emit(UPDATE_STATUS_EVENT, snapshot);
                return Err(f.ipc());
            };
            prepared
        };
        self.emit_status(app);

        let downloaded = Arc::new(AtomicU64::new(0));
        let total_seen = Arc::new(AtomicU64::new(0));
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let on_chunk = {
            let downloaded = downloaded.clone();
            let total_seen = total_seen.clone();
            let app = app.clone();
            move |chunk: usize, total: Option<u64>| {
                let current = downloaded.fetch_add(chunk as u64, Ordering::Relaxed) + chunk as u64;
                if let Some(t) = total {
                    total_seen.store(t, Ordering::Relaxed);
                }
                let now = Instant::now();
                if now.duration_since(last_emit) >= Duration::from_millis(80) {
                    last_emit = now;
                    let total_now = total_seen.load(Ordering::Relaxed);
                    let total_opt = (total_now > 0).then_some(total_now);
                    self.runtime.lock().machine.set_progress(current, total_opt);
                    self.emit_progress(&app, current, total_opt);
                }
            }
        };
        let on_finish = {
            let downloaded = downloaded.clone();
            let total_seen = total_seen.clone();
            let app = app.clone();
            move || {
                let current = downloaded.load(Ordering::Relaxed);
                let total_now = total_seen.load(Ordering::Relaxed);
                let total_opt = (total_now > 0).then_some(total_now);
                self.runtime.lock().machine.set_progress(current, total_opt);
                self.emit_progress(&app, current, total_opt);
            }
        };

        let result = prepared.update.download(on_chunk, on_finish).await;
        let (snapshot, failure) = {
            let mut rt = self.runtime.lock();
            match result {
                Ok(bytes) => {
                    rt.prepared = Some(PreparedUpdate {
                        update: prepared.update.clone(),
                        info: prepared.info.clone(),
                        bytes: Some(Arc::new(bytes)),
                    });
                    rt.machine.finish_download_ok();
                    (rt.machine.snapshot(), None)
                }
                Err(e) => {
                    let f = map_plugin_error(e, FailureStage::Download);
                    rt.prepared = Some(PreparedUpdate {
                        update: prepared.update.clone(),
                        info: prepared.info.clone(),
                        bytes: None,
                    });
                    rt.machine.finish_download_err(f.clone());
                    (rt.machine.snapshot(), Some(f))
                }
            }
        };
        self.emit_status(app);
        match failure {
            Some(f) => Err(f.ipc()),
            None => Ok(snapshot),
        }
    }

    /// Launch the previously verified installer. `confirm_active_tasks` must
    /// only be true after the UI showed the active transfer counts and the user
    /// explicitly chose to continue (or after pausing those tasks succeeded).
    ///
    /// Windows: the official plugin starts the NSIS installer with `/P`
    /// (passive, visible progress) and `/R`, then terminates this process. The
    /// installer relaunches the app on success. Consequently the UI cannot
    /// observe a post-install "success" state on Windows: it shows an honest
    /// "installation program is starting" state. If installer launch fails and
    /// the plugin returns, the previous version remains and the UI can retry.
    pub async fn install(
        &self,
        app: &AppHandle,
        state: &AppState,
        confirm_active_tasks: bool,
    ) -> Result<UpdateSnapshot, String> {
        let activity = collect_activity(state);
        let prepared = {
            let mut rt = self.runtime.lock();
            if let Some(existing) = rt.prepared.as_ref() {
                if let Err(f) = validate_download_url(&existing.update.download_url) {
                    rt.prepared = None;
                    rt.machine.finish_install_err(f.clone());
                    let snapshot = rt.machine.snapshot();
                    drop(rt);
                    let _ = app.emit(UPDATE_STATUS_EVENT, snapshot);
                    return Err(f.ipc());
                }
            }
            rt.machine
                .begin_install(activity.total, confirm_active_tasks)
                .map_err(|f| f.ipc())?;
            let Some(prepared) = rt.prepared.take() else {
                let f = UpdateFailure::new(
                    ERR_UPDATE_NOT_READY,
                    "未找到已校验的更新包，请重新检查并下载更新。",
                    FailureStage::Install,
                );
                rt.machine.finish_install_err(f.clone());
                let snapshot = rt.machine.snapshot();
                drop(rt);
                let _ = app.emit(UPDATE_STATUS_EVENT, snapshot);
                return Err(f.ipc());
            };
            prepared
        };
        let Some(bytes) = prepared.bytes.clone() else {
            let f = UpdateFailure::new(
                ERR_UPDATE_NOT_READY,
                "更新包尚未完成下载与签名校验，不能安装。",
                FailureStage::Install,
            );
            let snapshot = {
                let mut rt = self.runtime.lock();
                rt.prepared = Some(prepared);
                rt.machine.finish_install_err(f.clone());
                rt.machine.snapshot()
            };
            let _ = app.emit(UPDATE_STATUS_EVENT, snapshot);
            return Err(f.ipc());
        };

        self.emit_status(app);
        let updater = prepared.update.clone();
        let install_bytes = Arc::clone(&bytes);
        let install_result = tauri::async_runtime::spawn_blocking(move || updater.install(install_bytes.as_slice())).await;

        let (snapshot, failure) = {
            let mut rt = self.runtime.lock();
            match install_result {
                Ok(Ok(())) => {
                    // Reached on platforms where install() returns (and in a
                    // Windows failure that somehow reports Ok without exiting).
                    rt.prepared = None;
                    let _ = rt.machine.finish_install_ok();
                    (rt.machine.snapshot(), None)
                }
                Ok(Err(e)) => {
                    let f = map_plugin_error(e, FailureStage::Install);
                    rt.prepared = Some(PreparedUpdate {
                        update: prepared.update.clone(),
                        info: prepared.info.clone(),
                        bytes: Some(bytes),
                    });
                    rt.machine.finish_install_err(f.clone());
                    (rt.machine.snapshot(), Some(f))
                }
                Err(_) => {
                    let f = UpdateFailure::new(
                        ERR_UPDATE_INSTALL,
                        "安装任务异常终止，未能确认安装程序已启动；当前版本保持不变，可重试。",
                        FailureStage::Install,
                    );
                    rt.prepared = Some(PreparedUpdate {
                        update: prepared.update.clone(),
                        info: prepared.info.clone(),
                        bytes: Some(bytes),
                    });
                    rt.machine.finish_install_err(f.clone());
                    (rt.machine.snapshot(), Some(f))
                }
            }
        };
        self.emit_status(app);
        match failure {
            Some(f) => Err(f.ipc()),
            None => Ok(snapshot),
        }
    }

    /// Only valid after `install()` returned with a pending-restart state
    /// (non-Windows platforms). Windows is relaunched by the NSIS installer
    /// launched from the official plugin.
    pub fn restart_if_installed(
        &self,
        app: &AppHandle,
        state: &AppState,
        confirm_active_tasks: bool,
    ) -> Result<(), String> {
        let active_tasks = collect_activity(state).total;
        self.runtime
            .lock()
            .machine
            .authorize_restart(active_tasks, confirm_active_tasks)
            .map_err(|failure| failure.ipc())?;
        app.restart();
    }
}

/// Map official plugin errors to stable, sanitized IPC errors. Verification
/// failures always have their own code and the current version is never
/// replaced unless the plugin verified the exact downloaded bytes.
pub fn map_plugin_error(error: PluginError, stage: FailureStage) -> UpdateFailure {
    use tauri_plugin_updater::Error as E;
    let fail = |code: &str, message: &str| UpdateFailure::new(code, message, stage);
    match error {
        E::EmptyEndpoints => not_configured(),
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) | E::SignedVersionMismatch { .. } | E::MissingSignedVersion => {
            fail(
                ERR_UPDATE_VERIFY,
                "更新包签名校验失败：安装包不是发布密钥签名的对应版本，已拒绝安装并保留当前版本。",
            )
        }
        E::Network(_) | E::Reqwest(_) | E::Http(_) | E::InvalidHeaderName(_) | E::InvalidHeaderValue(_) => {
            fail(ERR_UPDATE_NETWORK, "无法连接更新服务，请检查网络、代理或稍后重试。")
        }
        E::ReleaseNotFound | E::Serialization(_) | E::TargetNotFound(_) | E::TargetsNotFound(_) | E::UrlParse(_) | E::Semver(_) => {
            fail(ERR_UPDATE_MANIFEST, "更新清单无效，或清单中没有当前平台与架构的更新包。")
        }
        E::UnsupportedArch | E::UnsupportedOs => {
            fail(ERR_UPDATE_UNSUPPORTED, "当前系统或 CPU 架构不受此更新包支持。")
        }
        E::InvalidUpdaterFormat | E::Extract(_) | E::BinaryNotFoundInArchive => {
            fail(ERR_UPDATE_INSTALL, "更新包格式无效或无法解包，未进行安装，当前版本保持不变。")
        }
        E::InsecureTransportProtocol => invalid_config("更新地址必须使用 HTTPS"),
        _ => match stage {
            FailureStage::Check => fail(ERR_UPDATE_NETWORK, "检查更新失败，请稍后重试。"),
            FailureStage::Download => fail(ERR_UPDATE_DOWNLOAD, "下载更新失败，未进行安装，可重试。"),
            FailureStage::Install => fail(ERR_UPDATE_INSTALL, "安装更新失败，当前版本保持不变，可重试。"),
            FailureStage::Restart => fail(ERR_UPDATE_RESTART_FAILED, "重启应用失败，已安装的更新仍待重启，可重试。"),
            FailureStage::Config => invalid_config("配置无效"),
        },
    }
}

/// Read the actual build-time updater configuration from Tauri's merged
/// config. Nothing is read from environment variables or a remote source.
pub fn config_from_app(app: &AppHandle) -> ConfigStatus {
    let cfg = app.config();
    ConfigStatus::inspect(cfg.plugins.0.get("updater"))
}

/// Tauri setup helper: install the plugin state with the same version string
/// the bundle reports to the updater plugin.
pub fn build_manager(app: &AppHandle) -> Arc<UpdateManager> {
    let version = app.package_info().version.to_string();
    Arc::new(UpdateManager::new(version, config_from_app(app)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ready_machine() -> UpdateMachine {
        UpdateMachine::new("0.2.0", ConfigStatus::Ready)
    }

    fn info(version: &str) -> UpdateInfo {
        UpdateInfo {
            current_version: "0.2.0".into(),
            version: version.into(),
            notes: Some("修复若干问题\n第二行".into()),
            published_at: Some("2026-12-01T00:00:00Z".into()),
        }
    }

    fn valid_config() -> Value {
        json!({
            "pubkey": "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3",
            "endpoints": ["https://updates.example.com/139pannext/latest.json"],
            "requireSignedVersion": true,
            "allowDowngrades": false,
            "windows": { "installMode": "passive" }
        })
    }

    #[test]
    fn config_absent_is_not_configured_and_reports_stable_code() {
        let m = UpdateMachine::new("0.2.0", ConfigStatus::inspect(None));
        let s = m.snapshot();
        assert_eq!(s.phase, UpdatePhase::NotConfigured);
        assert!(!s.configured);
        let f = s.error.unwrap();
        assert_eq!(f.code, ERR_UPDATE_NOT_CONFIGURED);
        assert_eq!(f.stage, "config");
    }

    #[test]
    fn config_with_empty_placeholder_is_not_configured() {
        let raw = json!({"pubkey": "", "endpoints": [], "requireSignedVersion": true});
        assert_eq!(ConfigStatus::inspect(Some(&raw)), ConfigStatus::NotConfigured);
    }

    #[test]
    fn config_accepts_https_and_required_signed_version() {
        let raw = valid_config();
        assert_eq!(ConfigStatus::inspect(Some(&raw)), ConfigStatus::Ready);
    }

    #[test]
    fn download_url_must_be_https_without_embedded_credentials() {
        let good = url::Url::parse("https://updates.example.com/139PanNext_0.2.1_x64-setup.exe").unwrap();
        assert_eq!(validate_download_url(&good), Ok(()));

        for bad in [
            "http://updates.example.com/139PanNext_0.2.1_x64-setup.exe",
            "file:///C:/Windows/System32/calc.exe",
            "https://user:token@updates.example.com/139PanNext_0.2.1_x64-setup.exe",
        ] {
            let failure = validate_download_url(&url::Url::parse(bad).unwrap()).unwrap_err();
            assert_eq!(failure.code, ERR_UPDATE_MANIFEST);
            assert_eq!(failure.stage, "check");
            assert!(!failure.message.contains("token"));
        }
    }

    #[test]
    fn config_rejects_http_or_insecure_or_downgrade_flags() {
        for field in [
            "dangerousInsecureTransportProtocol",
            "dangerousAcceptInvalidCerts",
            "dangerousAcceptInvalidHostnames",
            "allowDowngrades",
        ] {
            let mut raw = valid_config();
            raw[field] = json!(true);
            assert!(matches!(ConfigStatus::inspect(Some(&raw)), ConfigStatus::Invalid(_)), "{field}");
        }
        let mut http = valid_config();
        http["endpoints"] = json!(["http://updates.example.com/latest.json"]);
        assert!(matches!(ConfigStatus::inspect(Some(&http)), ConfigStatus::Invalid(_)));
        let mut creds = valid_config();
        creds["endpoints"] = json!(["https://token:secret@updates.example.com/latest.json"]);
        assert!(matches!(ConfigStatus::inspect(Some(&creds)), ConfigStatus::Invalid(_)));
    }

    #[test]
    fn config_rejects_partial_or_quiet_or_unsigned_version() {
        let mut partial = valid_config();
        partial["pubkey"] = json!("");
        assert!(matches!(ConfigStatus::inspect(Some(&partial)), ConfigStatus::Invalid(_)));
        let mut quiet = valid_config();
        quiet["windows"]["installMode"] = json!("quiet");
        assert!(matches!(ConfigStatus::inspect(Some(&quiet)), ConfigStatus::Invalid(_)));
        let mut unsigned = valid_config();
        unsigned["requireSignedVersion"] = json!(false);
        assert!(matches!(ConfigStatus::inspect(Some(&unsigned)), ConfigStatus::Invalid(_)));
        let mut key = valid_config();
        key["pubkey"] = json!("-----BEGIN PRIVATE KEY-----");
        assert!(matches!(ConfigStatus::inspect(Some(&key)), ConfigStatus::Invalid(_)));
    }

    #[test]
    fn semver_comparison_is_strict_and_semver_ordered() {
        assert_eq!(is_newer_version("0.2.0", "0.2.1"), Ok(true));
        assert_eq!(is_newer_version("0.2.0", "0.3.0"), Ok(true));
        assert_eq!(is_newer_version("0.2.0", "1.0.0"), Ok(true));
        assert_eq!(is_newer_version("v0.2.0", "v0.2.1"), Ok(true));
        assert_eq!(is_newer_version("0.2.0", "0.2.0"), Ok(false));
        assert_eq!(is_newer_version("0.3.0", "0.2.9"), Ok(false));
        assert_eq!(is_newer_version("0.2.0", "0.3.0-beta.1"), Ok(true));
        assert_eq!(is_newer_version("0.3.0-beta.2", "0.3.0-beta.10"), Ok(true));
        assert_eq!(is_newer_version("0.3.0-beta.1", "0.3.0"), Ok(true));
        assert_eq!(is_newer_version("0.2.0", "not-a-version"), Err("版本号不符合语义化版本格式".into()));
    }

    #[test]
    fn check_available_up_to_date_and_reject_downgrade() {
        let mut m = ready_machine();
        assert_eq!(m.begin_check(), Ok(()));
        assert_eq!(m.snapshot().phase, UpdatePhase::Checking);
        assert_eq!(m.finish_check_ok(Some(info("0.2.1"))), Ok(()));
        let s = m.snapshot();
        assert_eq!(s.phase, UpdatePhase::Available);
        assert_eq!(s.current_version, "0.2.0");
        assert_eq!(s.update.unwrap().version, "0.2.1");

        let mut up = ready_machine();
        up.begin_check().unwrap();
        assert_eq!(up.finish_check_ok(None), Ok(()));
        assert_eq!(up.snapshot().phase, UpdatePhase::UpToDate);
        assert!(up.snapshot().update.is_none());

        let mut older = ready_machine();
        older.begin_check().unwrap();
        let f = older.finish_check_ok(Some(info("0.1.9"))).unwrap_err();
        assert_eq!(f.code, ERR_UPDATE_MANIFEST);
        assert_eq!(older.snapshot().phase, UpdatePhase::Failed);
        assert!(older.snapshot().update.is_none());
    }

    #[test]
    fn repeated_check_while_checking_is_rejected_without_changing_phase() {
        let mut m = ready_machine();
        m.begin_check().unwrap();
        let f = m.begin_check().unwrap_err();
        assert_eq!(f.code, ERR_UPDATE_BUSY);
        assert_eq!(m.phase, UpdatePhase::Checking);
    }

    #[test]
    fn not_configured_check_does_not_enter_checking() {
        let mut m = UpdateMachine::new("0.2.0", ConfigStatus::NotConfigured);
        let f = m.begin_check().unwrap_err();
        assert_eq!(f.code, ERR_UPDATE_NOT_CONFIGURED);
        assert_eq!(m.phase, UpdatePhase::Idle);
        assert_eq!(m.snapshot().phase, UpdatePhase::NotConfigured);
    }

    #[test]
    fn invalid_config_check_reports_config_invalid() {
        let mut m = UpdateMachine::new("0.2.0", ConfigStatus::Invalid("HTTP".into()));
        assert_eq!(m.begin_check().unwrap_err().code, ERR_UPDATE_CONFIG_INVALID);
        assert_eq!(m.snapshot().phase, UpdatePhase::NotConfigured);
        assert_eq!(m.snapshot().error.unwrap().code, ERR_UPDATE_CONFIG_INVALID);
    }

    #[test]
    fn download_requires_available_and_blocks_check_while_downloading() {
        let mut m = ready_machine();
        assert_eq!(m.begin_download().unwrap_err().code, ERR_UPDATE_NOT_READY);
        m.begin_check().unwrap();
        assert_eq!(m.begin_download().unwrap_err().code, ERR_UPDATE_BUSY);
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        m.begin_check().unwrap_err();
        assert_eq!(m.begin_download(), Ok(()));
        assert_eq!(m.phase, UpdatePhase::Downloading);
        assert_eq!(m.begin_check().unwrap_err().code, ERR_UPDATE_BUSY);
        assert_eq!(m.begin_download().unwrap_err().code, ERR_UPDATE_BUSY);
    }

    #[test]
    fn progress_handles_known_unknown_and_overrun_content_length() {
        assert_eq!(progress_percent(0, Some(100)), Some(0.0));
        assert_eq!(progress_percent(25, Some(100)), Some(25.0));
        assert_eq!(progress_percent(100, Some(100)), Some(100.0));
        assert_eq!(progress_percent(120, Some(100)), Some(100.0));
        assert_eq!(progress_percent(10, None), None);
        assert_eq!(progress_percent(10, Some(0)), None);
        let mut m = ready_machine();
        m.begin_check().unwrap();
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        m.begin_download().unwrap();
        m.set_progress(10, Some(100));
        let p = m.snapshot().progress.unwrap();
        assert_eq!((p.downloaded_bytes, p.total_bytes, p.percent), (10, Some(100), Some(10.0)));
        m.set_progress(20, None);
        let p = m.snapshot().progress.unwrap();
        assert_eq!((p.downloaded_bytes, p.total_bytes, p.percent), (20, None, None));
    }

    #[test]
    fn download_failure_can_retry_but_never_reaches_ready() {
        let mut m = ready_machine();
        m.begin_check().unwrap();
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        m.begin_download().unwrap();
        m.set_progress(50, Some(100));
        let f = UpdateFailure::new(ERR_UPDATE_VERIFY, "签名失败", FailureStage::Download);
        m.finish_download_err(f);
        assert_eq!(m.phase, UpdatePhase::Failed);
        assert!(m.progress.is_none());
        assert_eq!(m.begin_install(0, false).unwrap_err().code, ERR_UPDATE_NOT_READY);
        assert_eq!(m.begin_download(), Ok(()));
        assert_eq!(m.phase, UpdatePhase::Downloading);
        assert!(m.snapshot().error.is_none());
        m.finish_download_ok();
        assert_eq!(m.phase, UpdatePhase::ReadyToInstall);
    }

    #[test]
    fn signature_verification_failure_maps_to_distinct_code_for_every_stage() {
        for stage in [FailureStage::Check, FailureStage::Download, FailureStage::Install, FailureStage::Restart] {
            let f = map_plugin_error(PluginError::SignedVersionMismatch { signed: "0.2.0".into(), announced: "9.9.9".into() }, stage);
            assert_eq!(f.code, ERR_UPDATE_VERIFY);
            assert!(f.message.contains("签名校验失败"));
            let f = map_plugin_error(PluginError::MissingSignedVersion, stage);
            assert_eq!(f.code, ERR_UPDATE_VERIFY);
        }
    }

    #[test]
    fn error_mapping_is_stable_and_sanitized() {
        let f = map_plugin_error(PluginError::ReleaseNotFound, FailureStage::Check);
        assert_eq!(f.code, ERR_UPDATE_MANIFEST);
        let f = map_plugin_error(PluginError::TargetNotFound("windows-x86_64".into()), FailureStage::Check);
        assert_eq!(f.code, ERR_UPDATE_MANIFEST);
        let f = map_plugin_error(PluginError::Network("https://host/path?token=TOPSECRET".into()), FailureStage::Download);
        assert_eq!(f.code, ERR_UPDATE_NETWORK);
        assert!(!f.message.contains("TOPSECRET"));
        let f = map_plugin_error(PluginError::InvalidUpdaterFormat, FailureStage::Install);
        assert_eq!(f.code, ERR_UPDATE_INSTALL);
        let f = map_plugin_error(PluginError::EmptyEndpoints, FailureStage::Check);
        assert_eq!(f.code, ERR_UPDATE_NOT_CONFIGURED);
        let f = map_plugin_error(PluginError::UnsupportedArch, FailureStage::Check);
        assert_eq!(f.code, ERR_UPDATE_UNSUPPORTED);
        let f = map_plugin_error(PluginError::InsecureTransportProtocol, FailureStage::Check);
        assert_eq!(f.code, ERR_UPDATE_CONFIG_INVALID);
        assert_eq!(f.ipc(), format!("{}:{}", f.code, f.message));
    }

    #[test]
    fn install_blocked_by_active_tasks_until_explicit_confirmation() {
        let mut m = ready_machine();
        m.begin_check().unwrap();
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        m.begin_download().unwrap();
        m.finish_download_ok();
        let f = m.begin_install(2, false).unwrap_err();
        assert_eq!(f.code, ERR_UPDATE_ACTIVE_TASKS);
        assert_eq!(m.phase, UpdatePhase::ReadyToInstall);
        assert_eq!(m.begin_install(2, true), Ok(()));
        assert_eq!(m.phase, UpdatePhase::Installing);
    }

    #[test]
    fn restart_rechecks_active_tasks_and_requires_an_installed_update() {
        let mut m = ready_machine();
        let f = m.authorize_restart(0, true).unwrap_err();
        assert_eq!(f.code, ERR_UPDATE_NOT_READY);
        assert_eq!(f.stage, "restart");
        assert_eq!(m.phase, UpdatePhase::Idle);

        m.begin_check().unwrap();
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        m.begin_download().unwrap();
        m.finish_download_ok();
        m.begin_install(0, false).unwrap();
        m.finish_install_ok().unwrap();

        // The backend rechecks immediately before restart; a confirmation
        // obtained earlier does not cover transfers started in the meantime.
        let f = m.authorize_restart(2, false).unwrap_err();
        assert_eq!(f.code, ERR_UPDATE_ACTIVE_TASKS);
        assert_eq!(f.stage, "restart");
        assert_eq!(m.phase, UpdatePhase::InstalledPendingRestart);
        assert_eq!(m.authorize_restart(0, false), Ok(()));
        assert_eq!(m.authorize_restart(2, true), Ok(()));
        assert_eq!(m.phase, UpdatePhase::InstalledPendingRestart);
    }

    #[test]
    fn install_reentry_is_rejected_and_error_keeps_retry_available() {
        let mut m = ready_machine();
        m.begin_check().unwrap();
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        m.begin_download().unwrap();
        m.finish_download_ok();
        assert_eq!(m.begin_install(0, false), Ok(()));
        let f = m.begin_install(0, false).unwrap_err();
        assert_eq!(f.code, ERR_UPDATE_BUSY);
        assert_eq!(m.phase, UpdatePhase::Installing);
        let fail = UpdateFailure::new(ERR_UPDATE_INSTALL, "安装失败", FailureStage::Install);
        m.finish_install_err(fail.clone());
        let s = m.snapshot();
        assert_eq!(s.phase, UpdatePhase::Failed);
        assert_eq!(s.error.unwrap().code, ERR_UPDATE_INSTALL);
        assert_eq!(s.update.unwrap().version, "0.2.1");
        // Retrying install from a failed install is allowed; still blocked for active tasks.
        assert_eq!(m.begin_install(1, false).unwrap_err().code, ERR_UPDATE_ACTIVE_TASKS);
        assert_eq!(m.begin_install(0, false), Ok(()));
        m.finish_install_ok().unwrap();
        assert_eq!(m.phase, UpdatePhase::InstalledPendingRestart);
    }

    #[test]
    fn install_cannot_run_before_verified_download() {
        let mut m = ready_machine();
        assert_eq!(m.begin_install(0, false).unwrap_err().code, ERR_UPDATE_NOT_READY);
        m.begin_check().unwrap();
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        m.begin_download().unwrap();
        assert_eq!(m.begin_install(0, false).unwrap_err().code, ERR_UPDATE_NOT_READY);
        assert_eq!(m.phase, UpdatePhase::Downloading);
    }

    #[test]
    fn check_is_blocked_while_install_running_and_ready_update_is_preserved() {
        let mut m = ready_machine();
        m.begin_check().unwrap();
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        assert_eq!(m.begin_check().unwrap_err().code, ERR_UPDATE_BUSY_READY);
        assert_eq!(m.phase, UpdatePhase::Available);
        m.begin_download().unwrap();
        m.finish_download_ok();
        m.begin_install(0, true).unwrap();
        assert_eq!(m.begin_check().unwrap_err().code, ERR_UPDATE_BUSY);
        assert_eq!(m.begin_download().unwrap_err().code, ERR_UPDATE_BUSY);
    }

    #[test]
    fn failure_keeps_version_information_and_retry_clears_error() {
        let mut m = ready_machine();
        m.current_version = "0.2.0".into();
        m.begin_check().unwrap();
        m.finish_check_ok(Some(info("0.2.1"))).unwrap();
        m.begin_download().unwrap();
        m.finish_download_err(UpdateFailure::new(ERR_UPDATE_NETWORK, "网络中断", FailureStage::Download));
        let s = m.snapshot();
        assert_eq!(s.phase, UpdatePhase::Failed);
        assert_eq!(s.current_version, "0.2.0");
        assert_eq!(s.update.unwrap().version, "0.2.1");
        assert_eq!(m.begin_download(), Ok(()));
        assert!(m.snapshot().error.is_none());
        m.finish_download_ok();
        assert!(!m.snapshot().can_cancel);
    }
}
