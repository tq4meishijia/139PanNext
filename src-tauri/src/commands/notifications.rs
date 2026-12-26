//! 系统通知设置/权限查询命令。
//!
//! 只负责读取与请求系统通知权限；实际发送在后台轮询中由
//! `features::notifications::NotificationService` 完成，失败只记录日志。

use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_notification::{NotificationExt, PermissionState};

use crate::state::AppState;

/// 前端展示所需的通知状态快照。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotificationState {
    /// 用户设置中的「任务完成通知」开关。
    pub enabled: bool,
    /// 系统通知权限：`granted` / `denied` / `prompt` / `promptWithRationale` / `unknown`。
    pub permission: String,
    /// 当前平台是否需要/支持系统通知权限（桌面端恒为 true）。
    pub supported: bool,
}

/// 把插件权限状态映射为稳定的前端字符串。
pub fn permission_label(state: PermissionState) -> &'static str {
    match state {
        PermissionState::Granted => "granted",
        PermissionState::Denied => "denied",
        PermissionState::Prompt => "prompt",
        PermissionState::PromptWithRationale => "promptWithRationale",
    }
}

fn snapshot(enabled: bool, permission: &str) -> NotificationState {
    NotificationState {
        enabled,
        permission: permission.to_string(),
        supported: true,
    }
}

/// 读取当前开关与系统通知权限。读权限失败不抛错，降级为 `unknown` 并记日志。
#[tauri::command]
pub fn get_notification_state(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> NotificationState {
    let enabled = state.settings.lock().notify_on_complete;
    match app.notification().permission_state() {
        Ok(ps) => snapshot(enabled, permission_label(ps)),
        Err(err) => {
            eprintln!("[notify] 读取系统通知权限失败：{err}");
            snapshot(enabled, "unknown")
        }
    }
}

/// 请求系统通知权限（Windows 桌面端插件直接返回已授权），返回请求后的最新状态。
/// 权限被拒不会报错使前端崩溃，而是如实返回 `denied` 供界面提示。
#[tauri::command]
pub fn request_notification_permission(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
) -> NotificationState {
    let enabled = state.settings.lock().notify_on_complete;
    match app.notification().request_permission() {
        Ok(ps) => snapshot(enabled, permission_label(ps)),
        Err(err) => {
            eprintln!("[notify] 请求系统通知权限失败：{err}");
            snapshot(enabled, "unknown")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_labels_are_stable() {
        assert_eq!(permission_label(PermissionState::Granted), "granted");
        assert_eq!(permission_label(PermissionState::Denied), "denied");
        assert_eq!(permission_label(PermissionState::Prompt), "prompt");
        assert_eq!(
            permission_label(PermissionState::PromptWithRationale),
            "promptWithRationale"
        );
    }
}
