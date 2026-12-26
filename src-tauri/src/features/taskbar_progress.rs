//! Windows 任务栏进度聚合与托盘 tooltip 文案（纯逻辑 + Tauri 应用层）。
//!
//! 修复旧实现「只看上传、下载进行中时任务栏冻结」的问题：
//! - 上传（Queued/Running）与下载（Active/Waiting）按总字节数合并计算整体百分比；
//! - 没有可计算的总字节时使用不确定进度（Indeterminate），而不是停在 0；
//! - 无活动任务但有暂停任务时显示暂停态（Paused）；
//! - 全部结束/空闲时清除进度条（`ProgressBarStatus::None`，Windows 上对应 TBPF_NOPROGRESS）；
//! - 新近失败会短暂显示错误态（Error），随后自动清除，不会永久滞留红色进度条。

use std::collections::HashSet;

use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Runtime};

use crate::types::{DownloadStatus, DownloadTask, TransferStatus, TransferTask};

/// 新的失败出现后，错误态在任务栏上保留的时长（毫秒）。
pub const ERROR_DISPLAY_MS: i64 = 4000;
/// 托盘 tooltip 基础文案，空闲时保持原样。
pub const TRAY_BASE_TOOLTIP: &str = "139PanNext";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarStatus {
    /// 清除/隐藏任务栏进度条。
    Clear,
    /// 正常进度（0..=100）。
    Normal(u64),
    /// 总字节未知（为 0），显示不确定进度。
    Indeterminate,
    /// 仅有暂停中的任务（0..=100）。
    Paused(u64),
    /// 新近有任务失败，短暂显示错误态。
    Error,
}

impl TaskbarStatus {
    pub fn is_visible(self) -> bool {
        !matches!(self, TaskbarStatus::Clear)
    }
}

/// 从已完成/总字节计算 0..=100 的整数百分比；总字节为 0 时返回 None（无法计算）。
/// 使用 u128 中间量，避免大文件 `* 100` 溢出。
pub fn percent(done: u64, total: u64) -> Option<u64> {
    if total == 0 {
        return None;
    }
    let done = done.min(total) as u128;
    let total = total as u128;
    Some(((done * 100) / total).min(100) as u64)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProgressAggregate {
    pub active_count: usize,
    pub paused_count: usize,
    pub active_total_bytes: u64,
    pub active_done_bytes: u64,
    pub paused_total_bytes: u64,
    pub paused_done_bytes: u64,
}

fn download_done_bytes(task: &DownloadTask) -> u64 {
    if task.total_bytes == 0 {
        return 0;
    }
    let done = if task.completed_bytes > 0 {
        task.completed_bytes
    } else {
        (task.progress.clamp(0.0, 1.0) * task.total_bytes as f64).round() as u64
    };
    done.min(task.total_bytes)
}

/// 按总字节数合并上传与下载的进度。上传 `Queued/Running`、下载 `Active/Waiting`
/// 视为活动中的待完成工作并计入分母；暂停任务单独统计。
pub fn aggregate_transfer_progress(uploads: &[TransferTask], downloads: &[DownloadTask]) -> ProgressAggregate {
    let mut agg = ProgressAggregate::default();
    for t in uploads {
        match t.status {
            TransferStatus::Queued | TransferStatus::Running => {
                agg.active_count += 1;
                agg.active_total_bytes = agg.active_total_bytes.saturating_add(t.total_bytes);
                if t.total_bytes > 0 {
                    agg.active_done_bytes = agg
                        .active_done_bytes
                        .saturating_add(t.transferred_bytes.min(t.total_bytes));
                }
            }
            TransferStatus::Paused => {
                agg.paused_count += 1;
                agg.paused_total_bytes = agg.paused_total_bytes.saturating_add(t.total_bytes);
                if t.total_bytes > 0 {
                    agg.paused_done_bytes = agg
                        .paused_done_bytes
                        .saturating_add(t.transferred_bytes.min(t.total_bytes));
                }
            }
            TransferStatus::Completed | TransferStatus::Failed | TransferStatus::Canceled => {}
        }
    }
    for d in downloads {
        match d.status {
            DownloadStatus::Active | DownloadStatus::Waiting => {
                agg.active_count += 1;
                agg.active_total_bytes = agg.active_total_bytes.saturating_add(d.total_bytes);
                agg.active_done_bytes = agg.active_done_bytes.saturating_add(download_done_bytes(d));
            }
            DownloadStatus::Paused => {
                agg.paused_count += 1;
                agg.paused_total_bytes = agg.paused_total_bytes.saturating_add(d.total_bytes);
                agg.paused_done_bytes = agg.paused_done_bytes.saturating_add(download_done_bytes(d));
            }
            DownloadStatus::Complete | DownloadStatus::Error | DownloadStatus::Removed => {}
        }
    }
    agg
}

fn active_status(agg: &ProgressAggregate) -> TaskbarStatus {
    match percent(agg.active_done_bytes, agg.active_total_bytes) {
        Some(pct) => TaskbarStatus::Normal(pct),
        None => TaskbarStatus::Indeterminate,
    }
}

fn paused_status(agg: &ProgressAggregate) -> TaskbarStatus {
    match percent(agg.paused_done_bytes, agg.paused_total_bytes) {
        Some(pct) => TaskbarStatus::Paused(pct),
        None => TaskbarStatus::Paused(0),
    }
}

/// 纯函数：不跟踪「最近失败」的简化聚合（无活动/暂停任务时一律 Clear）。
pub fn compute_taskbar_status(uploads: &[TransferTask], downloads: &[DownloadTask]) -> TaskbarStatus {
    let agg = aggregate_transfer_progress(uploads, downloads);
    if agg.active_count > 0 {
        return active_status(&agg);
    }
    if agg.paused_count > 0 {
        return paused_status(&agg);
    }
    TaskbarStatus::Clear
}

/// 带少量状态的聚合器：在纯聚合之上识别「新出现的失败任务」，让任务栏短暂显示
/// Error 后自动清除。首次快照只登记基线，避免应用启动时把历史失败任务当作新失败。
#[derive(Debug, Clone)]
pub struct TaskbarProgressTracker {
    primed: bool,
    failed_seen: HashSet<String>,
    error_until_ms: Option<i64>,
    error_display_ms: i64,
}

impl Default for TaskbarProgressTracker {
    fn default() -> Self {
        Self::new(ERROR_DISPLAY_MS)
    }
}

impl TaskbarProgressTracker {
    pub fn new(error_display_ms: i64) -> Self {
        Self {
            primed: false,
            failed_seen: HashSet::new(),
            error_until_ms: None,
            error_display_ms: error_display_ms.max(0),
        }
    }

    pub fn reset(&mut self) {
        self.primed = false;
        self.failed_seen.clear();
        self.error_until_ms = None;
    }

    fn failed_keys(uploads: &[TransferTask], downloads: &[DownloadTask]) -> HashSet<String> {
        let mut keys = HashSet::new();
        for t in uploads {
            if t.status == TransferStatus::Failed {
                keys.insert(format!("upload:{}", t.id));
            }
        }
        for d in downloads {
            if d.status == DownloadStatus::Error {
                keys.insert(format!("download:{}", d.gid));
            }
        }
        keys
    }

    /// 观察一次快照并返回此刻应显示的任务栏状态。
    pub fn update(&mut self, uploads: &[TransferTask], downloads: &[DownloadTask], now_ms: i64) -> TaskbarStatus {
        let failed_now = Self::failed_keys(uploads, downloads);
        if !self.primed {
            self.failed_seen = failed_now;
            self.primed = true;
            self.error_until_ms = None;
        } else {
            // 离开失败态（重试/清除）的任务从集合移除，重试后再次失败还能重新触发。
            self.failed_seen.retain(|k| failed_now.contains(k));
            let mut new_failure = false;
            for key in failed_now {
                if self.failed_seen.insert(key) {
                    new_failure = true;
                }
            }
            if new_failure {
                self.error_until_ms = Some(now_ms.saturating_add(self.error_display_ms));
            }
        }

        let agg = aggregate_transfer_progress(uploads, downloads);
        if agg.active_count > 0 {
            return active_status(&agg);
        }
        if agg.paused_count > 0 {
            return paused_status(&agg);
        }
        if let Some(until) = self.error_until_ms {
            if now_ms < until {
                return TaskbarStatus::Error;
            }
            self.error_until_ms = None;
        }
        TaskbarStatus::Clear
    }
}

/// 把聚合状态映射到 Tauri 2 的 `ProgressBarState`。
///
/// 注意：tao 在 Windows 上只有在 `status` 为 `Some(..)` 时才会调用 `SetProgressState`，
/// 旧代码用 `status: None, progress: Some(0)` 永远无法清除进度条。清除必须显式传
/// `Some(ProgressBarStatus::None)`；此时不再传进度值。
pub fn to_progress_bar_state(status: TaskbarStatus) -> ProgressBarState {
    match status {
        TaskbarStatus::Clear => ProgressBarState {
            status: Some(ProgressBarStatus::None),
            progress: None,
        },
        TaskbarStatus::Normal(pct) => ProgressBarState {
            status: Some(ProgressBarStatus::Normal),
            progress: Some(pct.min(100)),
        },
        TaskbarStatus::Indeterminate => ProgressBarState {
            status: Some(ProgressBarStatus::Indeterminate),
            progress: None,
        },
        TaskbarStatus::Paused(pct) => ProgressBarState {
            status: Some(ProgressBarStatus::Paused),
            progress: Some(pct.min(100)),
        },
        TaskbarStatus::Error => ProgressBarState {
            status: Some(ProgressBarStatus::Error),
            progress: Some(100),
        },
    }
}

/// 实际调用 Tauri 更新任务栏进度；失败只记录日志，不 panic。
pub fn apply_taskbar_status<R: Runtime>(window: &tauri::WebviewWindow<R>, status: TaskbarStatus) {
    if let Err(err) = window.set_progress_bar(to_progress_bar_state(status)) {
        eprintln!("[taskbar] 更新任务栏进度失败（已忽略）：{err}");
    }
}

/// 托盘悬停 tooltip 文案（纯函数）。始终以 `139PanNext` 开头；空闲时保持原样；
/// 有活动/暂停任务时补充上下行数量与整体进度；长度受控，不会超过 Windows 托盘提示上限。
pub fn tray_tooltip(status: TaskbarStatus, uploads: &[TransferTask], downloads: &[DownloadTask]) -> String {
    let agg = aggregate_transfer_progress(uploads, downloads);
    let mut parts: Vec<String> = vec![TRAY_BASE_TOOLTIP.to_string()];

    if agg.active_count > 0 || agg.paused_count > 0 {
        let active_uploads = uploads
            .iter()
            .filter(|t| matches!(t.status, TransferStatus::Queued | TransferStatus::Running))
            .count();
        let paused_uploads = uploads.iter().filter(|t| t.status == TransferStatus::Paused).count();
        let active_downloads = downloads
            .iter()
            .filter(|d| matches!(d.status, DownloadStatus::Active | DownloadStatus::Waiting))
            .count();
        let paused_downloads = downloads.iter().filter(|d| d.status == DownloadStatus::Paused).count();
        if active_uploads > 0 {
            parts.push(format!("上传 {active_uploads}"));
        }
        if active_downloads > 0 {
            parts.push(format!("下载 {active_downloads}"));
        }
        let paused = paused_uploads + paused_downloads;
        if paused > 0 {
            parts.push(format!("已暂停 {paused}"));
        }
    }

    match status {
        TaskbarStatus::Normal(pct) if agg.active_count > 0 => parts.push(format!("总进度 {pct}%")),
        TaskbarStatus::Paused(pct) if agg.paused_count > 0 => parts.push(format!("暂停进度 {pct}%")),
        TaskbarStatus::Indeterminate => parts.push("正在计算进度".to_string()),
        TaskbarStatus::Error => parts.push("有任务失败".to_string()),
        TaskbarStatus::Normal(_) | TaskbarStatus::Paused(_) | TaskbarStatus::Clear => {}
    }
    parts.join(" · ")
}

/// 更新托盘 tooltip；托盘不存在或设置失败时静默忽略并记录日志，不影响任务栏进度。
pub fn apply_tray_tooltip<R: Runtime>(app: &AppHandle<R>, tooltip: &str) {
    if let Some(tray) = app.tray_by_id("main-tray") {
        if let Err(err) = tray.set_tooltip(Some(tooltip)) {
            eprintln!("[taskbar] 更新托盘提示失败（已忽略）：{err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::DownloadSourceKind;

    fn up(id: &str, status: TransferStatus, total: u64, done: u64) -> TransferTask {
        TransferTask {
            id: id.to_string(),
            kind: "file".to_string(),
            name: format!("{id}.bin"),
            local_path: String::new(),
            remote_path: String::new(),
            total_bytes: total,
            transferred_bytes: done,
            status,
            error: None,
            speed_bps: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn dl(gid: &str, status: DownloadStatus, total: u64, done: u64) -> DownloadTask {
        DownloadTask {
            gid: gid.to_string(),
            name: format!("{gid}.bin"),
            status,
            progress: if total > 0 { done as f64 / total as f64 } else { 0.0 },
            total_bytes: total,
            completed_bytes: done,
            speed_bps: 0,
            error_code: None,
            error_message: None,
            dir: String::new(),
            out: format!("{gid}.bin"),
            source_kind: DownloadSourceKind::Url,
            remote_path: None,
            created_at: 0,
        }
    }

    #[test]
    fn idle_is_clear() {
        assert_eq!(compute_taskbar_status(&[], &[]), TaskbarStatus::Clear);
        let mut t = TaskbarProgressTracker::default();
        assert_eq!(t.update(&[], &[], 0), TaskbarStatus::Clear);
        assert!(!TaskbarStatus::Clear.is_visible());
    }

    #[test]
    fn single_upload_progress() {
        assert_eq!(
            compute_taskbar_status(&[up("u1", TransferStatus::Running, 100, 50)], &[]),
            TaskbarStatus::Normal(50)
        );
        assert_eq!(
            compute_taskbar_status(&[up("u1", TransferStatus::Running, 3, 1)], &[]),
            TaskbarStatus::Normal(33)
        );
    }

    #[test]
    fn pure_download_updates_taskbar() {
        // 旧实现只看上传：纯下载进行中时任务栏冻结。现在必须显示下载进度。
        assert_eq!(
            compute_taskbar_status(&[], &[dl("g1", DownloadStatus::Active, 100, 25)]),
            TaskbarStatus::Normal(25)
        );
        // 下载完成后清空
        assert_eq!(
            compute_taskbar_status(&[], &[dl("g1", DownloadStatus::Complete, 100, 100)]),
            TaskbarStatus::Clear
        );
        // 下载处于 waiting 队列也算活动中的待完成工作
        assert_eq!(
            compute_taskbar_status(&[], &[dl("g1", DownloadStatus::Waiting, 100, 0)]),
            TaskbarStatus::Normal(0)
        );
    }

    #[test]
    fn download_falls_back_to_progress_when_completed_bytes_missing() {
        let mut d = dl("g1", DownloadStatus::Active, 1000, 0);
        d.progress = 0.42;
        assert_eq!(compute_taskbar_status(&[], &[d]), TaskbarStatus::Normal(42));
    }

    #[test]
    fn mixed_upload_and_download_merges_by_bytes() {
        // 上传 50/100 + 下载 150/300 = 200/400 = 50%
        let uploads = [up("u1", TransferStatus::Running, 100, 50)];
        let downloads = [dl("g1", DownloadStatus::Active, 300, 150)];
        assert_eq!(compute_taskbar_status(&uploads, &downloads), TaskbarStatus::Normal(50));
        // 不是按任务数平均，也不是只算上传：上传 90/100、下载 10/900 → 100/1000 = 10%
        assert_eq!(
            compute_taskbar_status(
                &[up("u1", TransferStatus::Running, 100, 90)],
                &[dl("g1", DownloadStatus::Active, 900, 10)]
            ),
            TaskbarStatus::Normal(10)
        );
    }

    #[test]
    fn multi_task_queue_counts_pending_work_in_total() {
        let uploads = [
            up("u1", TransferStatus::Running, 100, 50),
            up("u2", TransferStatus::Queued, 100, 0),
        ];
        let downloads = [
            dl("g1", DownloadStatus::Active, 100, 50),
            dl("g2", DownloadStatus::Waiting, 100, 0),
        ];
        // 合计 100/400 = 25%
        assert_eq!(compute_taskbar_status(&uploads, &downloads), TaskbarStatus::Normal(25));
    }

    #[test]
    fn zero_total_active_is_indeterminate() {
        assert_eq!(
            compute_taskbar_status(&[up("u1", TransferStatus::Running, 0, 0)], &[]),
            TaskbarStatus::Indeterminate
        );
        assert_eq!(
            compute_taskbar_status(&[], &[dl("g1", DownloadStatus::Active, 0, 0)]),
            TaskbarStatus::Indeterminate
        );
        // 一个任务总字节未知、另一个已知：按已知的算，不能被零总量任务带偏
        assert_eq!(
            compute_taskbar_status(
                &[up("u1", TransferStatus::Running, 0, 0), up("u2", TransferStatus::Running, 100, 20)],
                &[dl("g1", DownloadStatus::Waiting, 0, 0)]
            ),
            TaskbarStatus::Normal(20)
        );
    }

    #[test]
    fn completed_or_canceled_tasks_clear_taskbar() {
        let uploads = [
            up("u1", TransferStatus::Completed, 100, 100),
            up("u2", TransferStatus::Canceled, 100, 10),
        ];
        let downloads = [dl("g1", DownloadStatus::Complete, 100, 100), dl("g2", DownloadStatus::Removed, 100, 10)];
        assert_eq!(compute_taskbar_status(&uploads, &downloads), TaskbarStatus::Clear);
    }

    #[test]
    fn paused_only_shows_paused_progress() {
        let uploads = [up("u1", TransferStatus::Paused, 100, 30)];
        let downloads = [dl("g1", DownloadStatus::Paused, 100, 70)];
        assert_eq!(compute_taskbar_status(&uploads, &downloads), TaskbarStatus::Paused(50));
        // 暂停且总字节未知：Paused(0)，不能 panic
        assert_eq!(
            compute_taskbar_status(&[up("u1", TransferStatus::Paused, 0, 0)], &[]),
            TaskbarStatus::Paused(0)
        );
    }

    #[test]
    fn active_takes_priority_over_paused() {
        let uploads = [up("u1", TransferStatus::Paused, 100, 90)];
        let downloads = [dl("g1", DownloadStatus::Active, 100, 10)];
        assert_eq!(compute_taskbar_status(&uploads, &downloads), TaskbarStatus::Normal(10));
    }

    #[test]
    fn percent_clamps_and_handles_large_values() {
        assert_eq!(percent(150, 100), Some(100));
        assert_eq!(percent(0, 0), None);
        assert_eq!(percent(1, 3), Some(33));
        assert_eq!(percent(2, 3), Some(66));
        // u64::MAX * 100 若用 u64 会溢出；u128 中间量必须得到 100
        assert_eq!(percent(u64::MAX, u64::MAX), Some(100));
        assert_eq!(percent(u64::MAX / 2, u64::MAX), Some(49));
        // 超额完成的下载/上传被钳制在 100%，不显示 666%
        assert_eq!(
            compute_taskbar_status(&[up("u1", TransferStatus::Running, 3, 999)], &[]),
            TaskbarStatus::Normal(100)
        );
        let mut d = dl("g1", DownloadStatus::Active, 100, 0);
        d.progress = 9.0;
        d.completed_bytes = 0;
        assert_eq!(compute_taskbar_status(&[], &[d]), TaskbarStatus::Normal(100));
    }

    #[test]
    fn failure_shows_error_briefly_then_clears() {
        let mut t = TaskbarProgressTracker::new(4000);
        // 启动时已有的历史失败任务：只登记基线，不显示错误态
        let historical = [dl("old", DownloadStatus::Error, 100, 0)];
        assert_eq!(t.update(&[], &historical, 0), TaskbarStatus::Clear);
        // 新任务从 Active → Error
        let active = [dl("old", DownloadStatus::Error, 100, 0), dl("g1", DownloadStatus::Active, 100, 40)];
        assert_eq!(t.update(&[], &active, 1_000), TaskbarStatus::Normal(40));
        let failed = [dl("old", DownloadStatus::Error, 100, 0), dl("g1", DownloadStatus::Error, 100, 40)];
        assert_eq!(t.update(&[], &failed, 2_000), TaskbarStatus::Error);
        // 错误态保留窗口内保持 Error
        assert_eq!(t.update(&[], &failed, 5_999), TaskbarStatus::Error);
        // 超过窗口后自动清除，且不会因为任务仍在失败列表中反复触发
        assert_eq!(t.update(&[], &failed, 6_000), TaskbarStatus::Clear);
        assert_eq!(t.update(&[], &failed, 20_000), TaskbarStatus::Clear);
    }

    #[test]
    fn failed_upload_also_triggers_error() {
        let mut t = TaskbarProgressTracker::new(3000);
        let running = [up("u1", TransferStatus::Running, 100, 50)];
        assert_eq!(t.update(&running, &[], 0), TaskbarStatus::Normal(50));
        let failed = [up("u1", TransferStatus::Failed, 100, 50)];
        assert_eq!(t.update(&failed, &[], 1_000), TaskbarStatus::Error);
        assert_eq!(t.update(&failed, &[], 4_000), TaskbarStatus::Clear);
    }

    #[test]
    fn error_hidden_while_other_tasks_active_then_shown() {
        let mut t = TaskbarProgressTracker::new(4000);
        let s0 = [up("u1", TransferStatus::Running, 100, 0), up("u2", TransferStatus::Running, 100, 0)];
        assert_eq!(t.update(&s0, &[], 0), TaskbarStatus::Normal(0));
        let s1 = [up("u1", TransferStatus::Failed, 100, 0), up("u2", TransferStatus::Running, 100, 50)];
        // 还有活动任务：显示正常进度而不是错误态
        assert_eq!(t.update(&s1, &[], 1_000), TaskbarStatus::Normal(50));
        let s2 = [up("u1", TransferStatus::Failed, 100, 0), up("u2", TransferStatus::Completed, 100, 100)];
        // 活动任务结束后错误窗口尚未过期：短暂显示 Error
        assert_eq!(t.update(&s2, &[], 2_000), TaskbarStatus::Error);
        assert_eq!(t.update(&s2, &[], 5_000), TaskbarStatus::Clear);
    }

    #[test]
    fn retry_and_fail_again_retriggers_error() {
        let mut t = TaskbarProgressTracker::new(2000);
        assert_eq!(t.update(&[up("u1", TransferStatus::Running, 100, 0)], &[], 0), TaskbarStatus::Normal(0));
        assert_eq!(t.update(&[up("u1", TransferStatus::Failed, 100, 0)], &[], 1_000), TaskbarStatus::Error);
        assert_eq!(t.update(&[up("u1", TransferStatus::Failed, 100, 0)], &[], 3_000), TaskbarStatus::Clear);
        // 重试 → 再次运行 → 再次失败：应重新显示错误态
        assert_eq!(t.update(&[up("u1", TransferStatus::Queued, 100, 0)], &[], 4_000), TaskbarStatus::Normal(0));
        assert_eq!(t.update(&[up("u1", TransferStatus::Running, 100, 30)], &[], 5_000), TaskbarStatus::Normal(30));
        assert_eq!(t.update(&[up("u1", TransferStatus::Failed, 100, 30)], &[], 6_000), TaskbarStatus::Error);
        assert_eq!(t.update(&[up("u1", TransferStatus::Failed, 100, 30)], &[], 8_000), TaskbarStatus::Clear);
    }

    #[test]
    fn error_state_does_not_stick_after_new_task_starts() {
        let mut t = TaskbarProgressTracker::new(4000);
        assert_eq!(t.update(&[], &[dl("g1", DownloadStatus::Error, 100, 0)], 0), TaskbarStatus::Clear);
        // 历史失败基线之后新任务开始：显示正常进度
        assert_eq!(
            t.update(&[], &[dl("g1", DownloadStatus::Error, 100, 0), dl("g2", DownloadStatus::Active, 100, 10)], 1_000),
            TaskbarStatus::Normal(10)
        );
    }

    #[test]
    fn progress_bar_state_mapping_uses_explicit_status() {
        // 清除必须是 Some(None)（tao Windows 才会调用 SetProgressState(TBPF_NOPROGRESS)）
        let clear = to_progress_bar_state(TaskbarStatus::Clear);
        assert!(matches!(clear.status, Some(ProgressBarStatus::None)));
        assert_eq!(clear.progress, None);

        let normal = to_progress_bar_state(TaskbarStatus::Normal(42));
        assert!(matches!(normal.status, Some(ProgressBarStatus::Normal)));
        assert_eq!(normal.progress, Some(42));

        let clamped = to_progress_bar_state(TaskbarStatus::Normal(150));
        assert!(matches!(clamped.status, Some(ProgressBarStatus::Normal)));
        assert_eq!(clamped.progress, Some(100));

        let pending_unknown = to_progress_bar_state(TaskbarStatus::Indeterminate);
        assert!(matches!(pending_unknown.status, Some(ProgressBarStatus::Indeterminate)));
        assert_eq!(pending_unknown.progress, None);

        let paused = to_progress_bar_state(TaskbarStatus::Paused(75));
        assert!(matches!(paused.status, Some(ProgressBarStatus::Paused)));
        assert_eq!(paused.progress, Some(75));

        let error = to_progress_bar_state(TaskbarStatus::Error);
        assert!(matches!(error.status, Some(ProgressBarStatus::Error)));
        assert_eq!(error.progress, Some(100));
    }

    #[test]
    fn tray_tooltip_idle_is_stable() {
        assert_eq!(tray_tooltip(TaskbarStatus::Clear, &[], &[]), "139PanNext");
        // 仅剩下完成/失败任务：空闲时必须回到基础文案，不残留进度
        assert_eq!(
            tray_tooltip(
                TaskbarStatus::Clear,
                &[up("u1", TransferStatus::Completed, 100, 100)],
                &[dl("g1", DownloadStatus::Complete, 100, 100)]
            ),
            "139PanNext"
        );
        // 历史失败任务（状态 Clear 时不显示错误）也保持基础文案
        assert_eq!(
            tray_tooltip(TaskbarStatus::Clear, &[up("u1", TransferStatus::Failed, 100, 0)], &[]),
            "139PanNext"
        );
    }

    #[test]
    fn tray_tooltip_describes_active_upload_and_download() {
        let uploads = [up("u1", TransferStatus::Running, 100, 50)];
        let downloads = [
            dl("g1", DownloadStatus::Active, 100, 50),
            dl("g2", DownloadStatus::Waiting, 100, 0),
        ];
        let tip = tray_tooltip(
            TaskbarStatus::Normal(33),
            &uploads,
            &downloads,
        );
        assert!(tip.starts_with("139PanNext"), "tooltip: {tip}");
        assert!(tip.contains("上传 1"), "tooltip: {tip}");
        assert!(tip.contains("下载 2"), "tooltip: {tip}");
        assert!(tip.contains("总进度 33%"), "tooltip: {tip}");
        assert!(tip.chars().count() <= 127);
    }

    #[test]
    fn tray_tooltip_paused_indeterminate_and_error() {
        let paused = [up("u1", TransferStatus::Paused, 100, 40)];
        let tip = tray_tooltip(TaskbarStatus::Paused(40), &paused, &[]);
        assert!(tip.contains("已暂停 1"), "tooltip: {tip}");
        assert!(tip.contains("暂停进度 40%"), "tooltip: {tip}");

        let unknown = [up("u1", TransferStatus::Running, 0, 0)];
        let tip = tray_tooltip(TaskbarStatus::Indeterminate, &unknown, &[]);
        assert!(tip.contains("正在计算进度"), "tooltip: {tip}");

        let tip = tray_tooltip(TaskbarStatus::Error, &[], &[]);
        assert!(tip.contains("有任务失败"), "tooltip: {tip}");
        assert!(tip.starts_with("139PanNext"));
    }

    #[test]
    fn aggregate_saturates_without_panic() {
        let uploads = [
            up("u1", TransferStatus::Running, u64::MAX, u64::MAX),
            up("u2", TransferStatus::Running, u64::MAX, u64::MAX),
        ];
        let downloads = [dl("g1", DownloadStatus::Active, u64::MAX, u64::MAX)];
        let agg = aggregate_transfer_progress(&uploads, &downloads);
        assert_eq!(agg.active_count, 3);
        assert_eq!(agg.active_total_bytes, u64::MAX);
        assert_eq!(agg.active_done_bytes, u64::MAX);
        assert_eq!(compute_taskbar_status(&uploads, &downloads), TaskbarStatus::Normal(100));
        // 空名称、负 progress 等异常输入不能 panic
        let mut bad = dl("g1", DownloadStatus::Active, 100, 0);
        bad.progress = -3.0;
        bad.name.clear();
        let _ = tray_tooltip(compute_taskbar_status(&[], &[bad]), &[], &[]);
    }
}
