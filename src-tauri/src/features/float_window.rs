//! F18 桌面悬浮窗（Tauri 多窗口 + 前端 `?mode=float` 模式）。
//!
//! 设计要点：
//! - 窗口由后端按 [`float_window_spec`] 创建/复用/销毁，配置是纯数据，可在无 GUI 环境单测。
//! - 生命周期用 [`FloatLifecycle`] 状态机描述：开关偏好（enabled）与窗口存活（visible）保持一致，
//!   创建失败/恢复失败会回退偏好为 false 并把 `ERR_FLOAT_*` 错误留给 `float_get_state` 查询。
//! - 「关闭悬浮窗」= 销毁悬浮窗窗口 + 偏好置 false；与主窗口「关闭到托盘（hide）」互不影响。
//! - 权限：只新增 `capabilities/float.json`（windows: ["float"]，仅 core:default + core:event:default），
//!   悬浮窗的全部动作都经下列后端命令完成，不向 JS 暴露 window 级能力。
//!
//! 真实窗口的透明/置顶/不抢焦点/DPI/拖动取决于桌面环境，本模块单测只覆盖纯逻辑；
//! 实际窗口显示未在无桌面环境验证。

use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

use crate::state::AppState;
use crate::types::{DownloadStatus, TransferStatus};

/// 悬浮窗窗口 label（capabilities/float.json 与之匹配）。
pub const FLOAT_WINDOW_LABEL: &str = "float";
/// 悬浮窗加载的前端入口（相对 frontendDist / devUrl）。
pub const FLOAT_WINDOW_PAGE: &str = "index.html?mode=float";
/// 主窗口 label。
pub const FLOAT_MAIN_LABEL: &str = "main";

/// 悬浮窗逻辑尺寸：320×188，足够容纳上传/下载两行摘要 + 操作行 + 单行错误提示。
pub const FLOAT_WIDTH: f64 = 320.0;
pub const FLOAT_HEIGHT: f64 = 188.0;
/// 首次显示时距主显示器工作区（已扣除任务栏）右下角的逻辑像素间距。
pub const FLOAT_MARGIN: f64 = 20.0;

/// 偏好/可见性变化广播给主窗口（主窗口据此同步工具栏按钮状态）。
pub const EVENT_FLOAT_STATE: &str = "float://state";
/// 悬浮窗请求主窗口显示后，定向发给主窗口的「打开某区域」指令。
pub const EVENT_FLOAT_OPEN_MAIN: &str = "float://open-main";

/// 悬浮窗构建参数（纯数据）。运行时 [`build_float_window`] 原样应用到 WebviewWindowBuilder，
/// 单测直接断言本结构即可验证窗口属性，不依赖真实创建。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatWindowSpec {
    pub url: &'static str,
    pub width: f64,
    pub height: f64,
    pub decorations: bool,
    pub resizable: bool,
    pub maximizable: bool,
    pub minimizable: bool,
    pub closable: bool,
    pub always_on_top: bool,
    pub skip_taskbar: bool,
    pub transparent: bool,
    pub shadow: bool,
    /// 创建后是否可获得键盘焦点（Windows: WS_EX_NOACTIVATE，show() 不抢主窗口焦点）。
    pub focusable: bool,
    /// 创建时是否激活窗口。
    pub focused: bool,
    /// 创建时是否立即可见（先隐藏构建再由 show() 显示，避免空白闪烁）。
    pub visible: bool,
    pub title: &'static str,
}

/// 悬浮窗的固定窗口配置。
pub const fn float_window_spec() -> FloatWindowSpec {
    FloatWindowSpec {
        url: FLOAT_WINDOW_PAGE,
        width: FLOAT_WIDTH,
        height: FLOAT_HEIGHT,
        decorations: false,
        resizable: false,
        maximizable: false,
        minimizable: false,
        closable: true,
        always_on_top: true,
        skip_taskbar: true,
        transparent: true,
        // 透明无边框窗口关闭系统阴影，避免圆角外出现方形白边/阴影；圆角由前端 CSS 绘制。
        shadow: false,
        // 不抢焦点：focusable(false) 在 Windows 上以 WS_EX_NOACTIVATE 创建，show()/点击都不激活主窗口。
        focusable: false,
        focused: false,
        visible: false,
        title: "139PanNext 传输悬浮窗",
    }
}

/// 悬浮窗状态快照（IPC `float_get_state` / 事件 `float://state` 的载荷）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FloatWindowState {
    /// 用户偏好是否开启（与持久化 settings.floatWidgetEnabled 一致）。
    pub enabled: bool,
    /// 悬浮窗当前是否存活并可见。
    pub visible: bool,
    /// 最近一次开启/恢复失败的 ERR_ 错误；成功开启或关闭后清空。
    pub last_error: Option<String>,
}

impl Default for FloatWindowState {
    fn default() -> Self {
        Self { enabled: false, visible: false, last_error: None }
    }
}

/// 悬浮窗生命周期状态机（纯逻辑，无 Tauri 依赖，可单测）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FloatLifecycle {
    enabled: bool,
    window_live: bool,
    last_error: Option<String>,
}

impl FloatLifecycle {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, window_live: false, last_error: None }
    }

    pub fn snapshot(&self) -> FloatWindowState {
        FloatWindowState {
            enabled: self.enabled,
            visible: self.window_live,
            last_error: self.last_error.clone(),
        }
    }

    /// 开启/恢复成功：偏好开启、窗口存活、清除旧错误。重复开启保持幂等。
    pub fn finish_enable_ok(&mut self) {
        self.enabled = true;
        self.window_live = true;
        self.last_error = None;
    }

    /// 开启/恢复失败：回退为关闭且无窗口（与 AppState 回写持久化偏好保持一致），保留错误供查询。
    pub fn finish_enable_err(&mut self, error: impl Into<String>) {
        self.enabled = false;
        self.window_live = false;
        self.last_error = Some(error.into());
    }

    /// 关闭/销毁完成：偏好关闭、窗口不再存活、清除错误。对未开启状态幂等。
    pub fn finish_disable(&mut self) {
        self.enabled = false;
        self.window_live = false;
        self.last_error = None;
    }

    /// 窗口被动销毁（例如系统强制销毁）时同步存活标志，不改动偏好。
    pub fn mark_window_destroyed(&mut self) {
        self.window_live = false;
    }
}

impl Default for FloatLifecycle {
    fn default() -> Self {
        Self::new(false)
    }
}

/// 以逻辑像素计算悬浮窗左上角：置于主显示器工作区右下角并内缩 margin（避开任务栏）。
/// `work_area_pos`/`work_area_size` 为物理像素；scale_factor 非法时按 1.0 处理；工作区小于窗口时贴左上角。
pub fn initial_float_position(
    work_area_pos: (i32, i32),
    work_area_size: (u32, u32),
    scale_factor: f64,
    width: f64,
    height: f64,
    margin: f64,
) -> (f64, f64) {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 { scale_factor } else { 1.0 };
    let left = work_area_pos.0 as f64 / scale;
    let top = work_area_pos.1 as f64 / scale;
    let right = left + work_area_size.0 as f64 / scale;
    let bottom = top + work_area_size.1 as f64 / scale;
    let x = (right - width - margin).max(left);
    let y = (bottom - height - margin).max(top);
    (x, y)
}

fn compute_float_position(app: &AppHandle) -> (f64, f64) {
    match app.primary_monitor() {
        Ok(Some(monitor)) => {
            let wa = monitor.work_area();
            initial_float_position(
                (wa.position.x, wa.position.y),
                (wa.size.width, wa.size.height),
                monitor.scale_factor(),
                FLOAT_WIDTH,
                FLOAT_HEIGHT,
                FLOAT_MARGIN,
            )
        }
        // 拿不到显示器信息（极端环境）：退回左上角内缩位置，至少保证窗口可见。
        _ => (40.0, 40.0),
    }
}

/// 按 [`float_window_spec`] 创建悬浮窗。仅在桌面运行时调用；失败返回 `ERR_FLOAT_WINDOW:*`。
fn build_float_window(app: &AppHandle) -> Result<WebviewWindow, String> {
    let spec = float_window_spec();
    let (x, y) = compute_float_position(app);
    WebviewWindowBuilder::new(app, FLOAT_WINDOW_LABEL, WebviewUrl::App(spec.url.into()))
        .title(spec.title)
        .inner_size(spec.width, spec.height)
        .position(x, y)
        .decorations(spec.decorations)
        .resizable(spec.resizable)
        .maximizable(spec.maximizable)
        .minimizable(spec.minimizable)
        .closable(spec.closable)
        .always_on_top(spec.always_on_top)
        .skip_taskbar(spec.skip_taskbar)
        .transparent(spec.transparent)
        .shadow(spec.shadow)
        .focusable(spec.focusable)
        .focused(spec.focused)
        .visible(spec.visible)
        .zoom_hotkeys_enabled(false)
        .build()
        .map_err(|e| format!("ERR_FLOAT_WINDOW:创建悬浮窗失败（{e}）"))
}

fn show_existing_float(win: &WebviewWindow) -> Result<(), String> {
    // 复用已存在（隐藏/尚未销毁）的悬浮窗：重新确保置顶再显示，避免重复创建造成 label 冲突。
    win.set_always_on_top(true)
        .map_err(|e| format!("ERR_FLOAT_WINDOW:无法置顶悬浮窗（{e}）"))?;
    win.show().map_err(|e| format!("ERR_FLOAT_WINDOW:无法显示悬浮窗（{e}）"))
}

/// 悬浮窗控制器（Tauri 运行时部分）：管理窗口创建/复用/销毁与事件广播。
/// 失败时不 panic，全部转成 `ERR_FLOAT_*` 字符串；`lifecycle` 始终记录真实结果。
pub struct FloatWindowController {
    lifecycle: Mutex<FloatLifecycle>,
    app: Mutex<Option<AppHandle>>,
}

impl FloatWindowController {
    pub fn new(enabled: bool) -> Self {
        Self { lifecycle: Mutex::new(FloatLifecycle::new(enabled)), app: Mutex::new(None) }
    }

    pub fn attach_app(&self, app: AppHandle) {
        *self.app.lock() = Some(app);
    }

    pub fn state(&self) -> FloatWindowState {
        self.lifecycle.lock().snapshot()
    }

    fn app(&self) -> Result<AppHandle, String> {
        self.app
            .lock()
            .clone()
            .ok_or_else(|| "ERR_FLOAT_UNAVAILABLE:悬浮窗控制器尚未绑定应用窗口".to_string())
    }

    /// 开启（或启动时恢复）悬浮窗：已有存活/隐藏窗口则复用，否则新建；幂等且不重复创建。
    /// 成功/失败都会更新状态机并广播 `float://state`。
    pub fn enable(&self) -> Result<FloatWindowState, String> {
        let app = match self.app() {
            Ok(a) => a,
            Err(e) => {
                self.lifecycle.lock().finish_enable_err(e.clone());
                return Err(e);
            }
        };
        let result = self.show_or_create(&app);
        {
            let mut lc = self.lifecycle.lock();
            match &result {
                Ok(()) => lc.finish_enable_ok(),
                Err(e) => lc.finish_enable_err(e.clone()),
            }
        }
        let snapshot = self.state();
        let _ = app.emit(EVENT_FLOAT_STATE, &snapshot);
        result.map(|_| snapshot)
    }

    fn show_or_create(&self, app: &AppHandle) -> Result<(), String> {
        if let Some(win) = app.get_webview_window(FLOAT_WINDOW_LABEL) {
            return show_existing_float(&win);
        }
        build_float_window(app).map(|_| ())
    }

    /// 关闭悬浮窗：销毁 `float` 窗口（失败时至少隐藏，避免残留遮挡），偏好置 false；不影响主窗口。
    pub fn disable(&self) -> FloatWindowState {
        let app = self.app.lock().clone();
        let Some(app) = app else {
            let mut lc = self.lifecycle.lock();
            lc.finish_disable();
            return lc.snapshot();
        };
        if let Some(win) = app.get_webview_window(FLOAT_WINDOW_LABEL) {
            if win.destroy().is_err() {
                let _ = win.hide();
            }
        }
        self.lifecycle.lock().finish_disable();
        let snapshot = self.state();
        let _ = app.emit(EVENT_FLOAT_STATE, &snapshot);
        snapshot
    }

    /// 用户从系统途径直接关闭悬浮窗（Alt+F4 等）：视为关闭偏好（销毁 + 偏好置 false），不影响主窗口。
    pub fn handle_close_requested(&self) {
        let app = self.app.lock().clone();
        let Some(app) = app else {
            self.lifecycle.lock().finish_disable();
            return;
        };
        if let Some(st) = app.try_state::<Arc<AppState>>() {
            let _ = st.set_float_widget_enabled(false);
        } else {
            self.disable();
        }
    }

    /// 显示/还原并聚焦主窗口，然后定向通知主窗口打开指定区域（settings / downloads / uploads / shares / files）。
    pub fn open_main(&self, section: &str) -> Result<(), String> {
        let app = self.app()?;
        let target = normalize_open_section(section);
        let main = app
            .get_webview_window(FLOAT_MAIN_LABEL)
            .ok_or_else(|| "ERR_FLOAT_MAIN:主窗口不可用".to_string())?;
        main.show().map_err(|e| format!("ERR_FLOAT_MAIN:无法显示主窗口（{e}）"))?;
        let _ = main.unminimize();
        let _ = main.set_focus();
        app.emit_to(
            FLOAT_MAIN_LABEL,
            EVENT_FLOAT_OPEN_MAIN,
            FloatOpenMainPayload { section: target.to_string() },
        )
        .map_err(|e| format!("ERR_FLOAT_MAIN:无法通知主窗口（{e}）"))?;
        Ok(())
    }
}

/// `float://open-main` 事件载荷。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FloatOpenMainPayload {
    pub section: String,
}

/// 归一化「打开主窗口」目标区域；未知值退回 `main`（仅显示主窗口，不切换页面）。
pub fn normalize_open_section(section: &str) -> &'static str {
    match section.trim().to_ascii_lowercase().as_str() {
        "settings" => "settings",
        "downloads" => "downloads",
        "uploads" => "uploads",
        "shares" => "shares",
        "files" => "files",
        _ => "main",
    }
}

/// 悬浮窗「暂停全部/继续全部」要执行的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloatControlKind {
    Pause,
    Resume,
}

/// 上传任务是否需要在 Pause/Resume 全部时执行单任务操作。
pub fn upload_needs_control(kind: FloatControlKind, status: TransferStatus) -> bool {
    match kind {
        // UploadManager::pause 只接受 Queued/Running，其余状态是 no-op（不请求后端）。
        FloatControlKind::Pause => matches!(status, TransferStatus::Queued | TransferStatus::Running),
        // UploadManager::resume 只接受 Paused。
        FloatControlKind::Resume => matches!(status, TransferStatus::Paused),
    }
}

/// 下载任务是否属于 Pause/Resume 全部的作用对象（aria2 pauseAll 作用于 active/waiting；unpauseAll 作用于 paused）。
pub fn download_needs_control(kind: FloatControlKind, status: DownloadStatus) -> bool {
    match kind {
        FloatControlKind::Pause => matches!(status, DownloadStatus::Active | DownloadStatus::Waiting),
        FloatControlKind::Resume => matches!(status, DownloadStatus::Paused),
    }
}

/// 「暂停/继续全部」结果摘要（IPC `float_pause_all` / `float_resume_all`）。
/// 命令本身总是 Ok；部分失败收集在 errors（每条以 ERR_ 开头），全部成功时 errors 为空。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct FloatControlResult {
    /// 实际上被暂停/继续的上传任务数。
    pub uploads_changed: usize,
    /// 是否向 aria2 下发了 pauseAll/unpauseAll。
    pub downloads_control_sent: bool,
    /// 部分失败明细（ERR_ 前缀中文说明）。
    pub errors: Vec<String>,
}

impl FloatControlResult {
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }
}

/// 统一错误前缀：已有 `ERR_` 的错误原样保留，否则补 `ERR_FLOAT_*`。
pub fn ensure_err_prefix(code: &str, err: &str) -> String {
    let err = err.trim();
    if err.starts_with("ERR_") {
        err.to_string()
    } else if err.is_empty() {
        format!("{code}:操作失败")
    } else {
        format!("{code}:{err}")
    }
}

/// 暂停全部上传与下载（供命令与测试共用）。
pub async fn pause_all_transfers(state: &AppState) -> FloatControlResult {
    let mut result = FloatControlResult::default();
    for task in state.uploads.list() {
        if upload_needs_control(FloatControlKind::Pause, task.status) {
            match state.uploads.pause(&task.id) {
                Ok(()) => result.uploads_changed += 1,
                Err(e) => result.errors.push(ensure_err_prefix("ERR_FLOAT_PAUSE", &e)),
            }
        }
    }
    let download_targets = {
        let tasks = state.aria2.tasks.lock();
        tasks.iter().filter(|t| download_needs_control(FloatControlKind::Pause, t.status)).count()
    };
    // 仅在有 active/waiting 下载时才调用暂停，避免引擎尚未启动时误报 ERR_ARIA2_CONNECT。
    if download_targets > 0 {
        result.downloads_control_sent = true;
        if let Err(e) = state.aria2.pause_all().await {
            result.errors.push(ensure_err_prefix("ERR_FLOAT_PAUSE", &e));
        }
    }
    result
}

/// 继续全部上传与下载（供命令与测试共用）。
pub async fn resume_all_transfers(state: &AppState) -> FloatControlResult {
    let mut result = FloatControlResult::default();
    for task in state.uploads.list() {
        if upload_needs_control(FloatControlKind::Resume, task.status) {
            match state.uploads.resume(&task.id) {
                Ok(()) => result.uploads_changed += 1,
                Err(e) => result.errors.push(ensure_err_prefix("ERR_FLOAT_RESUME", &e)),
            }
        }
    }
    let download_targets = {
        let tasks = state.aria2.tasks.lock();
        tasks.iter().filter(|t| download_needs_control(FloatControlKind::Resume, t.status)).count()
    };
    if download_targets > 0 {
        result.downloads_control_sent = true;
        if let Err(e) = state.aria2.resume_all().await {
            result.errors.push(ensure_err_prefix("ERR_FLOAT_RESUME", &e));
        }
    }
    result
}

// ---------------------------------------------------------------------------
// IPC 命令
// ---------------------------------------------------------------------------

/// 查询悬浮窗开启偏好、可见性与最近错误。
#[tauri::command]
pub fn float_get_state(state: State<'_, Arc<AppState>>) -> FloatWindowState {
    state.float_window.state()
}

/// 开启/关闭悬浮窗并持久化偏好。开启失败会回退偏好为 false 并返回 `ERR_FLOAT_*`。
#[tauri::command]
pub async fn float_set_enabled(
    enabled: bool,
    state: State<'_, Arc<AppState>>,
) -> Result<FloatWindowState, String> {
    state.set_float_widget_enabled(enabled)
}

/// 一键暂停全部上传与下载。
#[tauri::command]
pub async fn float_pause_all(state: State<'_, Arc<AppState>>) -> Result<FloatControlResult, String> {
    Ok(pause_all_transfers(&state).await)
}

/// 一键继续全部上传与下载。
#[tauri::command]
pub async fn float_resume_all(state: State<'_, Arc<AppState>>) -> Result<FloatControlResult, String> {
    Ok(resume_all_transfers(&state).await)
}

/// 显示并聚焦主窗口，再通知主窗口打开指定区域（`settings` 打开设置对话框）。
/// `section` 为 None 时仅显示主窗口。
#[tauri::command]
pub async fn float_open_main(
    section: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<(), String> {
    state.float_window.open_main(section.as_deref().unwrap_or("main"))
}

/// 开始拖动悬浮窗（仅允许 `float` 窗口调用，避免主窗口被误拖无边框）。
#[tauri::command]
pub fn float_start_drag(window: WebviewWindow) -> Result<(), String> {
    if window.label() != FLOAT_WINDOW_LABEL {
        return Err("ERR_FLOAT_DRAG:仅悬浮窗允许拖动".to_string());
    }
    window
        .start_dragging()
        .map_err(|e| format!("ERR_FLOAT_DRAG:拖动失败（{e}）"))
}
