//! F02 起引入的功能模块：上传/下载队列持久化与恢复映射。
//!
//! - [`queue_store`]：跨进程安全的队列 JSON 存储（原子写、schema 版本、容错、日志脱敏、节流）。
//! - [`queue_recovery`]：纯函数的恢复状态映射（上传状态矩阵 / 下载恢复动作）。

pub mod queue_recovery;
pub mod queue_store;
