pub mod accounts;
pub mod ai;
pub mod aria2;
pub mod commands;
pub mod credential;
pub mod features;
pub mod cross_window;
pub mod login;
pub mod path_utils;
pub mod protocol;
pub mod queue_ipc;
pub mod settings;
pub mod state;
pub mod transfer;
pub mod types;
pub mod updater;

use std::path::PathBuf;
use std::sync::Arc;

use state::AppState;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{DragDropEvent, Emitter, Manager, RunEvent, WindowEvent};

fn app_data_dir_path(app: &tauri::App) -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).map(|p| p.join("139PanNext"))
        .or_else(|| app.path().app_data_dir().ok())
        .unwrap_or_else(|| PathBuf::from("139PanNext-data"))
}

fn reveal_main_window(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut ctx = tauri::generate_context!();
    // Debug-only CDP support for real WebView2 E2E: wry overrides WebView2 options args
    // (which suppresses WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS env). Merge env args into
    // main window only in debug builds; release binaries strip this out at compile time.
    #[cfg(debug_assertions)]
    if let Ok(extra) = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") {
        let extra = extra.trim();
        if !extra.is_empty() {
            for w in ctx.config_mut().app.windows.iter_mut() {
                if w.label == "main" {
                    w.additional_browser_args = Some(format!(
                        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection {extra}"
                    ));
                    // Unique WebView2 profile per test run avoids 0x8007139F conflicts
                    // with leftover browser processes from earlier runs.
                    w.data_directory = Some(format!("webview-cdp-{}", std::process::id()).into());
                }
            }
        }
    }

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        // Signed updater plugin: registered for its Rust command surface only;
        // the frontend never invokes the plugin's JS APIs and no capability
        // permission is granted to them.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::favorites::favorites_get,
            commands::favorites::favorites_set_star,
            commands::favorites::favorites_create_tag,
            commands::favorites::favorites_rename_tag,
            commands::favorites::favorites_delete_tag,
            commands::favorites::favorites_set_file_tags,
            commands::updater::get_update_status,
            commands::updater::get_update_activity,
            commands::updater::check_for_update,
            commands::updater::download_update,
            commands::updater::install_update,
            commands::updater::restart_for_update,
            commands::session::get_status,
            commands::session::get_quota,
            commands::session::refresh_session,
            commands::session::login_embedded_start,
            commands::session::login_embedded_cancel,
            commands::session::login_external_start,
            commands::session::login_external_cancel,
            commands::session::get_login_progress,
            commands::session::login_with_authorization,
            commands::session::login_with_password,
            commands::session::login_with_mail_cookies,
            commands::session::logout,
            commands::session::import_legacy_config,
            commands::session::list_accounts,
            commands::session::switch_account,
            commands::session::remove_account,
            commands::files::list_dir,
            commands::search::search_files,
            commands::files::create_folder,
            commands::files::rename_item,
            commands::files::move_items,
            commands::files::remove_items,
            commands::files::get_download_url,
            commands::preview::get_preview,
            commands::files::share_list,
            commands::files::share_download_url,
            commands::share_manage::create_share,
            commands::share_manage::list_my_shares,
            commands::share_manage::revoke_shares,
            commands::transfer::enqueue_upload,
            commands::transfer::enqueue_download,
            commands::transfer::pause_transfer,
            commands::transfer::resume_transfer,
            commands::transfer::cancel_transfer,
            commands::transfer::retry_transfer,
            commands::transfer::clear_completed_transfers,
            commands::transfer::list_transfers,
            commands::transfer::get_transfer_settings,
            commands::transfer::set_transfer_settings,
            commands::download::add_cloud_downloads,
            commands::archive::add_archive_downloads,
            commands::archive::cancel_archive_download,
            commands::download::add_url_downloads,
            commands::download::list_downloads,
            commands::download::pause_download,
            commands::download::resume_download,
            commands::download::remove_download,
            commands::download::retry_download,
            commands::download::pause_all_downloads,
            commands::download::resume_all_downloads,
            commands::download::restart_aria2_engine,
            commands::download::get_download_engine_status,
            commands::download::get_download_dir,
            commands::download::validate_download_dir,
            commands::download::set_download_dir,
            commands::recycle::recycle_list,
            commands::recycle::recycle_restore,
            commands::recycle::recycle_delete_forever,
            commands::recycle::recycle_clear,
            commands::native::open_local_path,
            commands::native::get_security_info,
            commands::native::get_app_paths,
            commands::native::app_version,
            commands::notifications::get_notification_state,
            commands::notifications::request_notification_permission,
            features::prevent_sleep::prevent_sleep_get_status,
            features::prevent_sleep::prevent_sleep_set_enabled,
            // F18 桌面悬浮窗（features/float_window.rs）
            features::float_window::float_get_state,
            features::float_window::float_set_enabled,
            features::float_window::float_pause_all,
            features::float_window::float_resume_all,
            features::float_window::float_open_main,
            features::float_window::float_start_drag,
            commands::thumbnails::f22_get_thumbnail,
            commands::thumbnails::f22_get_thumbnail_cache_stats,
            commands::thumbnails::f22_clear_thumbnail_cache,
            commands::clipboard_upload::f22_upload_clipboard_screenshot,
            cross_window::cross_window_open_workspace_window,
            cross_window::cross_window_drag_begin,
            cross_window::cross_window_drag_claim,
            cross_window::cross_window_drag_release,
            cross_window::cross_window_drag_cancel,
            cross_window::cross_window_drag_execute,
        ])
        .setup(|app| {
            let state = AppState::init(app_data_dir_path(app));
            app.manage(state.clone());
            app.manage(cross_window::DragRegistry::new());
            state.install_app(&app.handle());
            // F16：桌面 GUI 是运行中任务的唯一所有者；启动仅当前用户可访问的本机 IPC 监听。
            // 端口被同目录的另一个 GUI 占用/ACL 创建失败时返回 None，不影响桌面功能。
            let queue_ipc_server = queue_ipc::start(state.clone());
            app.manage(queue_ipc_server);
            // F18：按持久化偏好恢复桌面悬浮窗（默认关闭；失败自动回退偏好，不影响主窗口）。
            state.restore_float_on_startup();

            // F22：持久缩略图缓存（AppData/cache/thumbnails）+ 剪贴板截图临时目录周期清理。
            let thumbnail_cache = features::thumbnail_cache::ThumbnailCache::new(
                state.app_data_dir.join("cache").join("thumbnails"),
            );
            app.manage(thumbnail_cache.clone());
            thumbnail_cache.spawn_maintenance();
            features::clipboard_upload::spawn_maintenance(Arc::downgrade(&state));
            // Inert until the user explicitly calls an update command. The
            // manager snapshots the build-time config; no background polling.
            let updater = updater::build_manager(&app.handle());
            app.manage(updater);

            let show_item = MenuItemBuilder::with_id("tray-show", "显示 139PanNext").build(app)?;
            let quit_item = MenuItemBuilder::with_id("tray-quit", "退出").build(app)?;
            let menu = MenuBuilder::new(app).item(&show_item).item(&quit_item).build()?;
            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .tooltip("139PanNext")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app_handle, event| {
                    if event.id().as_ref() == "tray-show" {
                        reveal_main_window(app_handle);
                    } else if event.id().as_ref() == "tray-quit" {
                        let app2 = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Some(st) = app2.try_state::<Arc<AppState>>() {
                                st.aria2.shutdown_clean().await;
                            }
                            app2.exit(0);
                        });
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        reveal_main_window(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            tray_builder.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // F18：悬浮窗被系统途径关闭（Alt+F4 等）= 关闭悬浮窗偏好并销毁，不触碰主窗口。
            if window.label() == features::float_window::FLOAT_WINDOW_LABEL {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    if let Some(st) = window.app_handle().try_state::<Arc<AppState>>() {
                        let _ = st.set_float_widget_enabled(false);
                    }
                }
                return;
            }
            let label = window.label();
            // F20 额外工作区窗口（tabs-1..tabs-8）：真实关闭并清理拖拽会话；
            // 原生文件拖入事件只回发给本窗口，不能广播给其它窗口。
            if cross_window::is_tab_label(label) {
                match event {
                    WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed => {
                        cross_window::cleanup_window(&window.app_handle(), label);
                    }
                    WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                        let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string())
                            .filter(|s| !s.is_empty()).collect();
                        if !paths.is_empty() {
                            let _ = window.app_handle().emit_to(
                                label,
                                "native-drop",
                                serde_json::json!({ "paths": paths }),
                            );
                        }
                    }
                    _ => {}
                }
                return;
            }
            if label != "main" {
                return;
            }
            match event {
                WindowEvent::CloseRequested { api, .. } => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                    let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().to_string())
                        .filter(|s| !s.is_empty()).collect();
                    if !paths.is_empty() {
                        // 仅回发给主窗口：多窗口下全局 emit 会把主窗口的拖入路径误送给其它窗口。
                        let _ = window.app_handle().emit_to(
                            label,
                            "native-drop",
                            serde_json::json!({ "paths": paths }),
                        );
                    }
                }
                _ => {}
            }
        });

    let app = builder.build(ctx).expect("error while building 139PanNext");
    let cleaned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    app.run(move |handle, event| {
        if matches!(event, RunEvent::Exit | RunEvent::ExitRequested { .. }) {
            if let Some(reg) = handle.try_state::<cross_window::DragRegistry>() {
                reg.clear();
            }
            if !cleaned.swap(true, std::sync::atomic::Ordering::SeqCst) {
                // F16：先停止接收新的 CLI/MCP 队列请求，再关闭引擎并刷盘。
                if let Some(server) = handle.try_state::<Option<Arc<queue_ipc::QueueIpcServer>>>() {
                    if let Some(server) = server.as_ref() {
                        server.shutdown();
                    }
                }
                if let Some(st) = handle.try_state::<Arc<AppState>>() {
                    let _ = tauri::async_runtime::block_on(st.aria2.shutdown_clean());
                    // F21：退出时无条件复位本进程的“阻止系统空闲睡眠”，并等待专用管理线程确认。
                    let released = st
                        .prevent_sleep
                        .release_blocking(crate::features::prevent_sleep::RELEASE_TIMEOUT);
                    if !released {
                        eprintln!("[prevent-sleep] 退出时未能确认复位系统空闲阻止（见 last_error）；管理线程退出/进程终止后请求随之释放");
                    }

                    // F02：退出前把队列里尚未落盘的脏区（被节流的进度等）刷盘。
                    let _ = st.queue_store.flush_pending();
                }
            }
        }
    });
}
