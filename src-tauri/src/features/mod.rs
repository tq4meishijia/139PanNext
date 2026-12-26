//! F22 功能域：云端缩略图磁盘缓存 + 剪贴板截图上传。
//! 仅包含与 UI 无关的可测试核心逻辑；命令入口在 `commands::thumbnails` / `commands::clipboard_upload`。

pub mod clipboard_upload;
pub mod thumbnail_cache;
