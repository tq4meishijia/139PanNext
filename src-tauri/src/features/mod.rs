//! F04：上传/下载完成通知与任务栏进度聚合。
//! F13：本机持久化的收藏与标签。
//! F18：桌面悬浮窗。
//! F21：传输期间阻止系统空闲休眠。
//! F22：云端缩略图磁盘缓存 + 剪贴板截图上传。
//!
//! 子模块都把纯逻辑与实际平台/Tauri 调用分开，便于单元测试。

pub mod clipboard_upload;
pub mod favorites_store;
pub mod float_window;
pub mod notifications;
pub mod prevent_sleep;
pub mod taskbar_progress;
pub mod thumbnail_cache;
