//! F18 桌面悬浮窗：可测试逻辑的集成测试。
//!
//! 说明：真实窗口的创建/显示/透明/置顶/不抢焦点/DPI/拖动依赖桌面环境与 WebView2，
//! 这些测试**不创建真实窗口**，只覆盖窗口配置、位置计算、生命周期状态机、控制目标判定、
//! 悬浮窗偏好持久化与「开启失败回退偏好」的闭环逻辑。

use std::path::PathBuf;

use pannext_lib::features::float_window::*;
use pannext_lib::settings::{load_settings, load_settings_with_status, save_settings, PersistedSettings};
use pannext_lib::state::AppState;
use pannext_lib::types::{DownloadStatus, TransferStatus};

fn temp_dir(tag: &str) -> PathBuf {
    let name = format!("pannext-float-{tag}-{}", std::process::id());
    let primary = std::env::temp_dir().join(&name);
    let _ = std::fs::remove_dir_all(&primary);
    match std::fs::create_dir_all(&primary) {
        Ok(()) => return primary,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(e) => panic!("create temp dir: {e}"),
    }
    // Windows 沙箱/受限测试运行器下，测试进程的 temp 根目录可能不可写（拒绝访问）：
    // 参考 aria2_engine_test 的做法回退到包目录内唯一的临时目录（测试结束即清理）。
    let fallback = std::env::current_dir()
        .expect("current dir")
        .join("target")
        .join("float-widget-test-tmp")
        .join(&name);
    let _ = std::fs::remove_dir_all(&fallback);
    std::fs::create_dir_all(&fallback).expect("create fallback temp dir");
    fallback
}

// ---------------------------------------------------------------------------
// 1. 窗口配置
// ---------------------------------------------------------------------------

#[test]
fn window_spec_is_compact_borderless_topmost_overlay() {
    let spec = float_window_spec();
    assert_eq!(spec.url, "index.html?mode=float");
    assert_eq!(FLOAT_WINDOW_LABEL, "float");
    assert_eq!(spec.width, FLOAT_WIDTH);
    assert_eq!(spec.height, FLOAT_HEIGHT);
    // 紧凑尺寸：固定 320 宽，不占用太多桌面。
    assert!((280.0..=360.0).contains(&spec.width));
    assert!((160.0..=220.0).contains(&spec.height));

    // 无边框、不可缩放/最大化/最小化，但允许系统关闭（走 CloseRequested → 关闭偏好）。
    assert!(!spec.decorations);
    assert!(!spec.resizable);
    assert!(!spec.maximizable);
    assert!(!spec.minimizable);
    assert!(spec.closable);
    assert!(!spec.visible, "先隐藏构建再由 show() 显示，避免白屏闪烁");

    // 置顶、透明、无系统阴影、跳过任务栏。
    assert!(spec.always_on_top);
    assert!(spec.transparent);
    assert!(!spec.shadow);
    assert!(spec.skip_taskbar);

    // 不抢焦点。
    assert!(!spec.focused);
    assert!(!spec.focusable);
}

#[test]
fn window_spec_is_pure_config_not_a_global_singleton() {
    // 返回值是 Copy 纯数据，重复调用结果一致（不会因调用产生副作用/重复窗口）。
    assert_eq!(float_window_spec(), float_window_spec());
    let a = float_window_spec();
    let b = FloatWindowSpec { title: "changed", ..a };
    assert_ne!(a, b);
}

// ---------------------------------------------------------------------------
// 2. 初始位置（主显示器工作区右下角，避开任务栏）
// ---------------------------------------------------------------------------

#[test]
fn position_bottom_right_of_work_area_1080p_100pct() {
    // 1920×1080 屏幕、任务栏 40px → 工作区 1920×1040。
    let (x, y) = initial_float_position((0, 0), (1920, 1040), 1.0, FLOAT_WIDTH, FLOAT_HEIGHT, FLOAT_MARGIN);
    assert_eq!(x, 1920.0 - 320.0 - 20.0);
    assert_eq!(y, 1040.0 - 188.0 - 20.0);
    assert_eq!((x, y), (1580.0, 832.0));
    // 完全落在工作区内，且右下各留 20 逻辑像素。
    assert!(x + FLOAT_WIDTH + FLOAT_MARGIN <= 1920.0);
    assert!(y + FLOAT_HEIGHT + FLOAT_MARGIN <= 1040.0);
}

#[test]
fn position_respects_hidpi_scale_factor() {
    // 200% 缩放：工作区物理 3840×2080 → 逻辑 1920×1040，结果应与 100% 时一致。
    let (x, y) = initial_float_position((0, 0), (3840, 2080), 2.0, FLOAT_WIDTH, FLOAT_HEIGHT, FLOAT_MARGIN);
    assert_eq!((x, y), (1580.0, 832.0));

    // 150% 缩放：物理 2880×1560 → 逻辑 1920×1040。
    let (x, y) = initial_float_position((0, 0), (2880, 1560), 1.5, FLOAT_WIDTH, FLOAT_HEIGHT, FLOAT_MARGIN);
    assert!((x - 1580.0).abs() < 1e-9);
    assert!((y - 832.0).abs() < 1e-9);
}

#[test]
fn position_handles_negative_origin_and_tiny_or_invalid_inputs() {
    // 副屏/左侧屏：工作区物理坐标原点为负。
    let (x, y) = initial_float_position((-1920, 0), (1920, 1040), 1.0, FLOAT_WIDTH, FLOAT_HEIGHT, FLOAT_MARGIN);
    assert_eq!((x, y), (-340.0, 832.0));
    assert!(x >= -1920.0);

    // 工作区比窗口还小：贴工作区左上角，不出现负偏移。
    let (x, y) = initial_float_position((0, 0), (300, 150), 1.0, FLOAT_WIDTH, FLOAT_HEIGHT, FLOAT_MARGIN);
    assert_eq!((x, y), (0.0, 0.0));

    // 非法缩放因子按 1.0 处理，不产生 NaN/Infinity。
    for bad in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        let (x, y) = initial_float_position((0, 0), (1920, 1040), bad, FLOAT_WIDTH, FLOAT_HEIGHT, FLOAT_MARGIN);
        assert_eq!((x, y), (1580.0, 832.0), "scale={bad}");
        assert!(x.is_finite() && y.is_finite());
    }
}

// ---------------------------------------------------------------------------
// 3. 生命周期状态机（不依赖真实窗口）
// ---------------------------------------------------------------------------

#[test]
fn lifecycle_defaults_off_and_enable_success_is_idempotent() {
    let mut lc = FloatLifecycle::default();
    assert_eq!(lc.snapshot(), FloatWindowState::default());
    assert!(!lc.snapshot().enabled && !lc.snapshot().visible);

    lc.finish_enable_ok();
    let st = lc.snapshot();
    assert!(st.enabled && st.visible);
    assert_eq!(st.last_error, None);

    // 重复开启（复用已有窗口）结果稳定，不产生额外状态。
    lc.finish_enable_ok();
    assert_eq!(lc.snapshot(), st);
}

#[test]
fn lifecycle_enable_failure_rolls_back_preference_and_keeps_error() {
    let mut lc = FloatLifecycle::new(true);
    // 偏好原本为开，但恢复失败：偏好回退为关、窗口不存活、错误保留可查。
    lc.finish_enable_err("ERR_FLOAT_WINDOW:创建悬浮窗失败（no display）");
    let st = lc.snapshot();
    assert!(!st.enabled);
    assert!(!st.visible);
    assert_eq!(st.last_error.as_deref(), Some("ERR_FLOAT_WINDOW:创建悬浮窗失败（no display）"));

    // 失败后再次开启成功：清空旧错误。
    lc.finish_enable_ok();
    let st = lc.snapshot();
    assert!(st.enabled && st.visible);
    assert_eq!(st.last_error, None);
}

#[test]
fn lifecycle_disable_is_idempotent_and_clears_error() {
    let mut lc = FloatLifecycle::new(true);
    lc.finish_enable_err("ERR_FLOAT_WINDOW:boom");
    assert!(lc.snapshot().last_error.is_some());

    lc.finish_disable();
    assert_eq!(lc.snapshot(), FloatWindowState::default());

    // 未开启/已关闭时再次关闭仍是安全的关闭态。
    lc.finish_disable();
    assert_eq!(lc.snapshot(), FloatWindowState::default());
}

#[test]
fn lifecycle_window_destroyed_only_clears_live_flag() {
    let mut lc = FloatLifecycle::new(false);
    lc.finish_enable_ok();
    lc.mark_window_destroyed();
    let st = lc.snapshot();
    assert!(st.enabled, "偏好由关闭流程单独回写");
    assert!(!st.visible);
    assert_eq!(st.last_error, None);
}

#[test]
fn controller_without_app_degrades_safely_and_never_panics() {
    let ctl = FloatWindowController::new(false);
    assert_eq!(ctl.state(), FloatWindowState::default());

    // 无 GUI/未绑定应用：开启返回 ERR_ 错误而不是 panic，并把偏好回退为关闭。
    let err = ctl.enable().expect_err("enable must fail without app handle");
    assert!(err.starts_with("ERR_FLOAT_UNAVAILABLE:"), "unexpected error: {err}");
    let st = ctl.state();
    assert!(!st.enabled);
    assert!(!st.visible);
    assert_eq!(st.last_error.as_deref(), Some(err.as_str()));

    // 关闭幂等。
    let st = ctl.disable();
    assert_eq!(st, FloatWindowState::default());
    assert_eq!(ctl.disable(), FloatWindowState::default());

    // 打开主窗口同样给出带前缀的错误，不影响主窗口状态（无任何窗口可被破坏）。
    let err = ctl.open_main("settings").expect_err("open_main must fail without app handle");
    assert!(err.starts_with("ERR_FLOAT_UNAVAILABLE:"), "unexpected error: {err}");

    // 关闭请求（无 app）保持安全关闭态。
    ctl.handle_close_requested();
    assert_eq!(ctl.state(), FloatWindowState::default());
}

// ---------------------------------------------------------------------------
// 4. 一键暂停/继续的目标判定
// ---------------------------------------------------------------------------

#[test]
fn upload_control_targets() {
    use TransferStatus::*;
    let pause = |s| upload_needs_control(FloatControlKind::Pause, s);
    let resume = |s| upload_needs_control(FloatControlKind::Resume, s);

    assert!(pause(Queued));
    assert!(pause(Running));
    for s in [Paused, Completed, Failed, Canceled] {
        assert!(!pause(s), "pause should skip {s:?}");
    }

    assert!(resume(Paused));
    for s in [Queued, Running, Completed, Failed, Canceled] {
        assert!(!resume(s), "resume should skip {s:?}");
    }

    // 两个动作互不重叠：同一任务不会同时被暂停与继续。
    for s in [Queued, Running, Paused, Completed, Failed, Canceled] {
        assert!(!(pause(s) && resume(s)));
    }
}

#[test]
fn download_control_targets() {
    use DownloadStatus::*;
    let pause = |s| download_needs_control(FloatControlKind::Pause, s);
    let resume = |s| download_needs_control(FloatControlKind::Resume, s);

    assert!(pause(Active));
    assert!(pause(Waiting));
    for s in [Paused, Complete, Error, Removed] {
        assert!(!pause(s), "pause should skip {s:?}");
    }

    assert!(resume(Paused));
    for s in [Active, Waiting, Complete, Error, Removed] {
        assert!(!resume(s), "resume should skip {s:?}");
    }

    for s in [Active, Waiting, Paused, Complete, Error, Removed] {
        assert!(!(pause(s) && resume(s)));
    }
}

#[test]
fn control_result_and_error_prefix() {
    let ok = FloatControlResult::default();
    assert!(ok.is_ok());
    assert_eq!(ok.uploads_changed, 0);
    assert!(!ok.downloads_control_sent);

    let partial = FloatControlResult {
        uploads_changed: 2,
        downloads_control_sent: true,
        errors: vec!["ERR_FLOAT_PAUSE:aria2 RPC 失败".into()],
    };
    assert!(!partial.is_ok());

    // 已带 ERR_ 前缀的原样保留；否则补前缀；空错误也有兜底文案。
    assert_eq!(ensure_err_prefix("ERR_FLOAT_PAUSE", "ERR_ARIA2_DOWN:timeout"), "ERR_ARIA2_DOWN:timeout");
    assert_eq!(ensure_err_prefix("ERR_FLOAT_PAUSE", "rpc timeout"), "ERR_FLOAT_PAUSE:rpc timeout");
    assert_eq!(ensure_err_prefix("ERR_FLOAT_PAUSE", "   "), "ERR_FLOAT_PAUSE:操作失败");
}

#[test]
fn control_result_serializes_camel_case_for_ipc() {
    let partial = FloatControlResult {
        uploads_changed: 3,
        downloads_control_sent: true,
        errors: vec!["ERR_FLOAT_RESUME:x".into()],
    };
    let json = serde_json::to_value(&partial).unwrap();
    assert_eq!(json["uploadsChanged"], 3);
    assert_eq!(json["downloadsControlSent"], true);
    assert_eq!(json["errors"][0], "ERR_FLOAT_RESUME:x");

    // FloatWindowState 的 IPC 字段同样为 camelCase，前端按 lastError 读取。
    let st = FloatWindowState { enabled: true, visible: false, last_error: Some("ERR_FLOAT_WINDOW:e".into()) };
    let json = serde_json::to_value(&st).unwrap();
    assert_eq!(json["enabled"], true);
    assert_eq!(json["visible"], false);
    assert_eq!(json["lastError"], "ERR_FLOAT_WINDOW:e");
}

#[test]
fn open_main_section_is_normalized() {
    assert_eq!(normalize_open_section("settings"), "settings");
    assert_eq!(normalize_open_section("  SETTINGS "), "settings");
    assert_eq!(normalize_open_section("downloads"), "downloads");
    assert_eq!(normalize_open_section("uploads"), "uploads");
    assert_eq!(normalize_open_section("shares"), "shares");
    assert_eq!(normalize_open_section("files"), "files");
    for other in ["", "main", "unknown", "../settings", "<script>"] {
        assert_eq!(normalize_open_section(other), "main", "section={other:?}");
    }
}

// ---------------------------------------------------------------------------
// 5. 偏好持久化（settings.json）
// ---------------------------------------------------------------------------

#[test]
fn settings_default_is_off() {
    assert!(!PersistedSettings::default().float_widget_enabled);
    let mut s = PersistedSettings::default();
    s.normalize();
    assert!(!s.float_widget_enabled, "normalize 不应改变悬浮窗偏好");
}

#[test]
fn settings_legacy_json_without_float_field_reads_as_off() {
    let dir = temp_dir("legacy");
    let path = dir.join("settings.json");
    // 旧版本 settings.json：没有 floatWidgetEnabled 字段，其余字段完整。
    std::fs::write(
        &path,
        r#"{"type":"personal_new","cloud_id":"c1","client_type":"web","download_concurrency":4,"upload_concurrency":2,"max_download_bps":0}"#,
    )
    .unwrap();
    let (s, recovered) = load_settings_with_status(&path);
    assert!(!recovered, "旧 JSON 不应被判定为损坏");
    assert!(!s.float_widget_enabled);
    assert_eq!(s.download_concurrency, 4);
    assert_eq!(s.cloud_id, "c1");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_float_preference_roundtrip_preserves_other_fields() {
    let dir = temp_dir("roundtrip");
    let path = dir.join("settings.json");
    let mut s = PersistedSettings::default();
    s.float_widget_enabled = true;
    s.upload_concurrency = 3;
    save_settings(&path, &s).unwrap();

    let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["floatWidgetEnabled"], true);

    let loaded = load_settings(&path);
    assert!(loaded.float_widget_enabled);
    assert_eq!(loaded.upload_concurrency, 3);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_corrupt_file_falls_back_to_off_and_flags_recovery() {
    let dir = temp_dir("corrupt");
    let path = dir.join("settings.json");
    std::fs::write(&path, "{ not valid json").unwrap();
    let (s, recovered) = load_settings_with_status(&path);
    assert!(recovered);
    assert!(!s.float_widget_enabled);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// 6. AppState 闭环：偏好读写、开启失败回退、启动恢复（无真实窗口）
// ---------------------------------------------------------------------------

#[test]
fn app_state_float_preference_defaults_off_and_stays_consistent() {
    let dir = temp_dir("appstate-default");
    let state = AppState::init(dir.clone());
    assert!(!state.float_widget_enabled());
    assert_eq!(state.float_window.state(), FloatWindowState::default());
    // init 会把默认设置写盘。
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(raw["floatWidgetEnabled"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn app_state_enable_without_desktop_fails_and_rolls_back_persisted_preference() {
    let dir = temp_dir("appstate-enable-fail");
    let state = AppState::init(dir.clone());
    // 没有 install_app（无 GUI）：开启必须失败，且偏好不能停留在 true（内存与文件都要回退）。
    let err = state.set_float_widget_enabled(true).expect_err("enable must fail without app handle");
    assert!(err.starts_with("ERR_FLOAT_UNAVAILABLE:"), "unexpected error: {err}");
    assert!(!state.float_widget_enabled());
    let st = state.float_window.state();
    assert!(!st.enabled && !st.visible);
    assert_eq!(st.last_error.as_deref(), Some(err.as_str()));
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(raw["floatWidgetEnabled"], false, "失败后必须回退持久化偏好");

    // 关闭路径始终可用且幂等，不报错、不影响其它设置。
    let st = state.set_float_widget_enabled(false).expect("disable should succeed");
    assert_eq!(st, FloatWindowState::default());
    assert!(!state.float_widget_enabled());
    let st = state.set_float_widget_enabled(false).expect("disable should be idempotent");
    assert_eq!(st, FloatWindowState::default());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn app_state_startup_restore_attempts_only_when_preference_on_and_rolls_back_on_failure() {
    let dir = temp_dir("appstate-restore-fail");
    // 模拟上次退出时偏好为开启（true）。
    let mut s = PersistedSettings::default();
    s.float_widget_enabled = true;
    save_settings(&dir.join("settings.json"), &s).unwrap();

    let state = AppState::init(dir.clone());
    assert!(state.float_widget_enabled(), "init 应读取到开启偏好");
    assert!(state.float_window.state().enabled);
    assert!(!state.float_window.state().visible, "窗口尚未恢复前不可见");

    // 无桌面环境下恢复失败：偏好回退 false 并写盘，错误保留供 float_get_state 查询。
    state.restore_float_on_startup();
    let st = state.float_window.state();
    assert!(!st.enabled && !st.visible);
    assert!(st.last_error.as_deref().unwrap_or("").starts_with("ERR_FLOAT_UNAVAILABLE:"), "lastError={:?}", st.last_error);
    assert!(!state.float_widget_enabled());
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(raw["floatWidgetEnabled"], false);

    // 再次恢复（偏好已 false）不再尝试、不改变状态。
    state.restore_float_on_startup();
    assert_eq!(state.float_window.state(), st);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn app_state_startup_restore_is_noop_when_preference_off() {
    let dir = temp_dir("appstate-restore-off");
    let state = AppState::init(dir.clone());
    state.restore_float_on_startup();
    assert!(!state.float_widget_enabled());
    // 默认关闭：不会尝试建窗，也不会留下错误。
    assert_eq!(state.float_window.state(), FloatWindowState::default());
    let _ = std::fs::remove_dir_all(&dir);
}

// 说明：`install_app` / 真实 `WebviewWindowBuilder::build()` / `show()` / 置顶 / 透明 / 拖动
// 需要真实 Tauri 事件循环与桌面会话，未纳入自动化测试（见最终报告「未真机验证」）。
