//! F22-B IPC 命令：把剪贴板 PNG 截图写入应用专属临时目录并加入现有上传队列。

use std::path::PathBuf;
use std::sync::Arc;

use tauri::State;

use crate::features::clipboard_upload::{
    clipboard_temp_dir, enqueue_clipboard_screenshot, ClipboardUploadResult,
};
use crate::state::AppState;

/// 上传剪贴板截图：
/// - `image_bytes`：前端从系统剪贴板读取 RGBA 后编码出的 PNG 字节；
/// - `name`：可选文件名（后端会清洗，缺省生成 `139PanNext_截图_时间.png`）；
/// - `target_remote_path`：可选远端目录（缺省 `/`，必须是合法的绝对路径）；
/// 返回入队后的任务信息；入队失败时本次创建的临时文件会被清理。
#[tauri::command(rename_all = "camelCase")]
pub async fn f22_upload_clipboard_screenshot(
    image_bytes: Vec<u8>,
    name: Option<String>,
    target_remote_path: Option<String>,
    state: State<'_, Arc<AppState>>,
) -> Result<ClipboardUploadResult, String> {
    let uploads = state.uploads.clone();
    let temp_dir = clipboard_temp_dir(&state.app_data_dir);
    // 所有仍在上传队列中的任务（排队/暂停/失败待重试等）引用的本地文件都受保护，绝不提前清理。
    let protected_paths: Vec<PathBuf> = uploads
        .list()
        .into_iter()
        .map(|task| PathBuf::from(task.local_path))
        .collect();
    let worker = uploads.clone();
    tokio::task::spawn_blocking(move || {
        enqueue_clipboard_screenshot(
            &image_bytes,
            name.as_deref(),
            target_remote_path.as_deref(),
            &temp_dir,
            chrono::Local::now(),
            &protected_paths,
            |local_paths, remote_dir| worker.enqueue(local_paths, remote_dir),
        )
    })
    .await
    .map_err(|_| "ERR_CLIPBOARD_FAILED:处理剪贴板截图失败，请稍后重试".to_string())?
}
