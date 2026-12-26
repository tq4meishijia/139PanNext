//! F04：上传/下载完成通知与任务栏进度聚合。
//!
//! 两个子模块都把「何时触发 / 显示什么」的纯逻辑与实际 Tauri 调用分开，
//! 便于单元测试与在真实运行时中保持最小副作用。

pub mod notifications;
pub mod taskbar_progress;
