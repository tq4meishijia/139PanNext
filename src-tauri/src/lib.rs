pub mod ai;
pub mod aria2;
pub mod commands;
pub mod credential;
pub mod cross_window;
pub mod login;
pub mod path_utils;
pub mod protocol;
pub mod settings;
pub mod state;
pub mod transfer;
pub mod types;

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
        .invoke_handler(tauri::generate_handler![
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
            commands::files::list_dir,
            commands::files::create_folder,
            commands::files::rename_item,
            commands::files::move_items,
            commands::files::remove_items,
            commands::files::get_download_url,
            commands::files::share_list,
            commands::files::share_download_url,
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
            commands::native::open_local_path,
            commands::native::get_security_info,
            commands::native::get_app_paths,
            commands::native::app_version,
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
                if let Some(st) = handle.try_state::<Arc<AppState>>() {
                    let _ = tauri::async_runtime::block_on(st.aria2.shutdown_clean());
                }
            }
        }
    });
}
