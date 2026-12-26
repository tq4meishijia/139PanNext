//! 上传/下载终态系统通知：状态机（纯逻辑）+ tauri-plugin-notification 发送层。
//!
//! 设计要点：
//! - 只观察**状态迁移**：首次看到已是终态的任务（历史记录、应用启动时的旧终态、
//!   恢复的已结束队列）不会触发通知；重试后再次进入终态才重新通知。
//! - 合并/节流：同一批完成的多个任务合并为一条通知，`merge_window_ms` 内的
//!   终态事件合并；两条通知之间至少间隔 `min_interval_ms`，积压的事件顺延合并。
//! - 通知正文只包含文件名与成功/失败结果，不带 token、完整路径或云盘直链。
//! - 实际发送失败（权限被拒、插件错误）只记录日志，绝不影响传输与轮询。

use std::collections::{HashMap, HashSet};

use tauri::{AppHandle, Runtime};

use crate::types::{DownloadStatus, DownloadTask, TransferStatus, TransferTask};

/// 默认合并窗口：第一次看到终态后等待多久再合并下发的窗口（毫秒）。
pub const DEFAULT_MERGE_WINDOW_MS: i64 = 1000;
/// 两条通知之间的最小间隔（毫秒）；期间到达的事件会累积到下一条合并通知。
pub const DEFAULT_MIN_INTERVAL_MS: i64 = 3000;
/// 一条通知里每组最多列出的文件名数量。
pub const MAX_NAMES_PER_GROUP: usize = 3;
/// 单个文件名最多展示的字符数。
pub const MAX_NAME_CHARS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyOutcome {
    Completed,
    Failed,
}

/// 归一化后的任务阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyPhase {
    /// 上传 Queued / 下载 Waiting
    Pending,
    /// 上传 Running / 下载 Active
    Active,
    Paused,
    Completed,
    Failed,
    /// 用户取消 / 移除：不通知
    Canceled,
}

pub fn upload_phase(status: TransferStatus) -> NotifyPhase {
    match status {
        TransferStatus::Queued => NotifyPhase::Pending,
        TransferStatus::Running => NotifyPhase::Active,
        TransferStatus::Paused => NotifyPhase::Paused,
        TransferStatus::Completed => NotifyPhase::Completed,
        TransferStatus::Failed => NotifyPhase::Failed,
        TransferStatus::Canceled => NotifyPhase::Canceled,
    }
}

pub fn download_phase(status: DownloadStatus) -> NotifyPhase {
    match status {
        DownloadStatus::Active => NotifyPhase::Active,
        DownloadStatus::Waiting => NotifyPhase::Pending,
        DownloadStatus::Paused => NotifyPhase::Paused,
        DownloadStatus::Complete => NotifyPhase::Completed,
        DownloadStatus::Error => NotifyPhase::Failed,
        DownloadStatus::Removed => NotifyPhase::Canceled,
    }
}

fn is_eligible_previous(phase: NotifyPhase) -> bool {
    matches!(phase, NotifyPhase::Pending | NotifyPhase::Active | NotifyPhase::Paused)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationCandidate {
    /// 稳定任务键："upload:<id>" / "download:<gid>"，只用于去重与撤回，不进入通知正文。
    pub key: String,
    pub kind: NotifyKind,
    pub outcome: NotifyOutcome,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationContent {
    pub title: String,
    pub body: String,
}

/// 纯状态机：观察上传/下载任务快照，决定何时产生一条（已合并的）通知内容。
#[derive(Debug, Clone)]
pub struct NotificationTracker {
    seen: HashMap<String, NotifyPhase>,
    pending: Vec<NotificationCandidate>,
    window_started_ms: Option<i64>,
    last_emit_ms: Option<i64>,
    merge_window_ms: i64,
    min_interval_ms: i64,
}

impl Default for NotificationTracker {
    fn default() -> Self {
        Self::new(DEFAULT_MERGE_WINDOW_MS, DEFAULT_MIN_INTERVAL_MS)
    }
}

impl NotificationTracker {
    pub fn new(merge_window_ms: i64, min_interval_ms: i64) -> Self {
        Self {
            seen: HashMap::new(),
            pending: Vec::new(),
            window_started_ms: None,
            last_emit_ms: None,
            merge_window_ms: merge_window_ms.max(0),
            min_interval_ms: min_interval_ms.max(0),
        }
    }

    /// 丢弃全部状态（测试/登出清理用）。下次调用 `observe` 时，现有任务会重新作为基线，不会补发旧终态。
    pub fn reset(&mut self) {
        self.seen.clear();
        self.pending.clear();
        self.window_started_ms = None;
        self.last_emit_ms = None;
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// 观察一次快照。`enabled == false` 时只更新已见状态并丢弃待发批次，
    /// 这样重新开启通知后不会把开启前已经结束的旧任务补发出来。
    ///
    /// 返回 `Some` 表示此刻应发送一条合并后的通知。
    pub fn observe(
        &mut self,
        uploads: &[TransferTask],
        downloads: &[DownloadTask],
        enabled: bool,
        now_ms: i64,
    ) -> Option<NotificationContent> {
        let mut present: Vec<(String, NotifyPhase, NotifyKind, String)> =
            Vec::with_capacity(uploads.len() + downloads.len());
        for t in uploads {
            present.push((
                format!("upload:{}", t.id),
                upload_phase(t.status),
                NotifyKind::Upload,
                t.name.clone(),
            ));
        }
        for d in downloads {
            present.push((
                format!("download:{}", d.gid),
                download_phase(d.status),
                NotifyKind::Download,
                d.name.clone(),
            ));
        }
        let active_keys: HashSet<&str> = present.iter().map(|(k, ..)| k.as_str()).collect();
        // 已从快照消失的任务（被清除/移除）不再跟踪，避免无限增长；同一任务键再次出现时按新任务处理。
        self.seen.retain(|k, _| active_keys.contains(k.as_str()));

        for (key, phase, kind, name) in present {
            let previous = self.seen.get(&key).copied();
            match previous {
                // 首次观察：只登记基线，不通知（历史终态、启动恢复、恢复队列都不轰炸）。
                None => {}
                Some(prev) if is_eligible_previous(prev) => {
                    let outcome = match phase {
                        NotifyPhase::Completed => Some(NotifyOutcome::Completed),
                        NotifyPhase::Failed => Some(NotifyOutcome::Failed),
                        _ => None,
                    };
                    if let Some(outcome) = outcome {
                        // 任务在合并窗口内被重试/取消/移除后，撤回它的待发通知。
                        if enabled {
                            self.pending.push(NotificationCandidate { key: key.clone(), kind, outcome, name });
                        }
                    }
                }
                Some(_prev) => {}
            }
            // 任务重新回到非终态（重试、重新入队）时，撤回尚未发出的旧终态通知。
            if !matches!(phase, NotifyPhase::Completed | NotifyPhase::Failed) {
                self.pending.retain(|c| c.key != key);
            }
            self.seen.insert(key, phase);
        }

        if !enabled {
            self.pending.clear();
            self.window_started_ms = None;
            return None;
        }
        if self.pending.is_empty() {
            self.window_started_ms = None;
            return None;
        }
        let started = *self.window_started_ms.get_or_insert(now_ms);
        let window_ready = now_ms.saturating_sub(started) >= self.merge_window_ms;
        let gap_ready = self
            .last_emit_ms
            .map(|last| now_ms.saturating_sub(last) >= self.min_interval_ms)
            .unwrap_or(true);
        if window_ready && gap_ready {
            let batch = std::mem::take(&mut self.pending);
            self.window_started_ms = None;
            self.last_emit_ms = Some(now_ms);
            Some(build_notification(&batch))
        } else {
            None
        }
    }
}

/// 展示用名称清洗：只保留文件名（去掉目录分隔符之前的路径），控制字符压成空格，
/// 折叠空白并限制长度。绝不把完整路径或 URL 直链带进通知正文。
pub fn sanitize_display_name(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let mut collapsed = String::new();
    let mut last_space = false;
    for ch in base.chars() {
        if ch.is_control() || ch.is_whitespace() {
            if !last_space && !collapsed.is_empty() {
                collapsed.push(' ');
            }
            last_space = true;
        } else {
            collapsed.push(ch);
            last_space = false;
        }
    }
    let trimmed = collapsed.trim();
    let count = trimmed.chars().count();
    let mut name: String = trimmed.chars().take(MAX_NAME_CHARS).collect();
    if count > MAX_NAME_CHARS {
        name.push('…');
    }
    if name.is_empty() {
        "未命名任务".to_string()
    } else {
        name
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutcomeCounts {
    pub upload_completed: usize,
    pub upload_failed: usize,
    pub download_completed: usize,
    pub download_failed: usize,
}

impl OutcomeCounts {
    pub fn total(&self) -> usize {
        self.upload_completed + self.upload_failed + self.download_completed + self.download_failed
    }
    pub fn succeeded(&self) -> usize {
        self.upload_completed + self.download_completed
    }
    pub fn failed(&self) -> usize {
        self.upload_failed + self.download_failed
    }
    pub fn uploads(&self) -> usize {
        self.upload_completed + self.upload_failed
    }
    pub fn downloads(&self) -> usize {
        self.download_completed + self.download_failed
    }
}

pub fn count_outcomes(candidates: &[NotificationCandidate]) -> OutcomeCounts {
    let mut counts = OutcomeCounts::default();
    for c in candidates {
        match (c.kind, c.outcome) {
            (NotifyKind::Upload, NotifyOutcome::Completed) => counts.upload_completed += 1,
            (NotifyKind::Upload, NotifyOutcome::Failed) => counts.upload_failed += 1,
            (NotifyKind::Download, NotifyOutcome::Completed) => counts.download_completed += 1,
            (NotifyKind::Download, NotifyOutcome::Failed) => counts.download_failed += 1,
        }
    }
    counts
}

fn kind_word(kind: NotifyKind) -> &'static str {
    match kind {
        NotifyKind::Upload => "上传",
        NotifyKind::Download => "下载",
    }
}

fn join_names<'a>(
    items: impl Iterator<Item = &'a NotificationCandidate>,
    annotate_kind: bool,
) -> String {
    let all: Vec<&NotificationCandidate> = items.collect();
    let shown: Vec<String> = all
        .iter()
        .take(MAX_NAMES_PER_GROUP)
        .map(|c| {
            let name = sanitize_display_name(&c.name);
            if annotate_kind {
                format!("{} {}", kind_word(c.kind), name)
            } else {
                name
            }
        })
        .collect();
    let mut out = shown.join("、");
    if all.len() > MAX_NAMES_PER_GROUP {
        out.push_str(&format!(" 等 {} 项", all.len()));
    }
    out
}

/// 把一批终态事件合并成一条通知的标题与正文（纯函数）。
pub fn build_notification(candidates: &[NotificationCandidate]) -> NotificationContent {
    let counts = count_outcomes(candidates);
    let total = counts.total();
    let success = counts.succeeded();
    let failure = counts.failed();
    if total == 0 {
        // 调用方不应在空批次上调用；保持防御性返回，避免 panic。
        return NotificationContent {
            title: "传输任务结束".to_string(),
            body: String::new(),
        };
    }

    let single_word = |c: &NotificationCandidate| match (c.kind, c.outcome) {
        (NotifyKind::Upload, NotifyOutcome::Completed) => "上传完成",
        (NotifyKind::Upload, NotifyOutcome::Failed) => "上传失败",
        (NotifyKind::Download, NotifyOutcome::Completed) => "下载完成",
        (NotifyKind::Download, NotifyOutcome::Failed) => "下载失败",
    };
    let title = if total == 1 {
        single_word(&candidates[0]).to_string()
    } else if counts.uploads() == total {
        match (success, failure) {
            (_, 0) => format!("上传完成（{total} 个任务）"),
            (0, _) => format!("上传失败（{total} 个任务）"),
            _ => format!("上传任务：{success} 个完成，{failure} 个失败"),
        }
    } else if counts.downloads() == total {
        match (success, failure) {
            (_, 0) => format!("下载完成（{total} 个任务）"),
            (0, _) => format!("下载失败（{total} 个任务）"),
            _ => format!("下载任务：{success} 个完成，{failure} 个失败"),
        }
    } else {
        match (success, failure) {
            (_, 0) => format!("传输完成（{total} 个任务）"),
            (0, _) => format!("传输失败（{total} 个任务）"),
            _ => format!("传输任务已结束：{success} 个完成，{failure} 个失败"),
        }
    };

    let body = if total == 1 {
        let c = &candidates[0];
        let name = sanitize_display_name(&c.name);
        match (c.kind, c.outcome) {
            (NotifyKind::Upload, NotifyOutcome::Completed) => format!("{name} 上传完成"),
            (NotifyKind::Download, NotifyOutcome::Completed) => format!("{name} 下载完成"),
            (NotifyKind::Upload, NotifyOutcome::Failed) => format!("{name} 上传失败，可在传输列表中重试"),
            (NotifyKind::Download, NotifyOutcome::Failed) => format!("{name} 下载失败，可在下载管理中重试"),
        }
    } else {
        let both_kinds = counts.uploads() > 0 && counts.downloads() > 0;
        let mut groups: Vec<String> = Vec::new();
        if success > 0 {
            let names = join_names(
                candidates.iter().filter(|c| c.outcome == NotifyOutcome::Completed),
                both_kinds,
            );
            groups.push(format!("已完成 {success} 项：{names}"));
        }
        if failure > 0 {
            let names = join_names(
                candidates.iter().filter(|c| c.outcome == NotifyOutcome::Failed),
                both_kinds,
            );
            let hint = if both_kinds {
                "（可在传输或下载管理中重试）"
            } else if counts.uploads() > 0 {
                "（可在传输列表中重试）"
            } else {
                "（可在下载管理中重试）"
            };
            groups.push(format!("失败 {failure} 项：{names}{hint}"));
        }
        groups.join("；")
    };

    NotificationContent { title, body }
}

/// 实际调用 tauri-plugin-notification 的发送层。任何失败（权限被拒、插件错误）
/// 都只记录日志并返回 false，绝不 panic、不向上传播、不影响传输与轮询。
pub fn show_system_notification<R: Runtime>(app: &AppHandle<R>, content: &NotificationContent) -> bool {
    use tauri_plugin_notification::NotificationExt;
    let result = app
        .notification()
        .builder()
        .title(content.title.clone())
        .body(content.body.clone())
        .show();
    match result {
        Ok(()) => true,
        Err(err) => {
            eprintln!("[notify] 发送系统通知失败（已忽略，不影响传输）：{err}");
            false
        }
    }
}

/// 常驻服务：把纯状态机与真实发送层绑在一起，挂在 `AppState` 上由 1 秒循环驱动。
#[derive(Debug, Default)]
pub struct NotificationService {
    tracker: parking_lot::Mutex<NotificationTracker>,
}

impl NotificationService {
    pub fn new() -> Self {
        Self::default()
    }

    /// 仅推进状态机并返回应发送的通知内容（不做 IO，供测试与命令使用）。
    pub fn observe(
        &self,
        uploads: &[TransferTask],
        downloads: &[DownloadTask],
        enabled: bool,
        now_ms: i64,
    ) -> Option<NotificationContent> {
        self.tracker.lock().observe(uploads, downloads, enabled, now_ms)
    }

    /// 推进状态机；若产生通知则通过真实 Tauri 插件发送，失败只记日志。
    pub fn tick<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        uploads: &[TransferTask],
        downloads: &[DownloadTask],
        enabled: bool,
        now_ms: i64,
    ) -> Option<NotificationContent> {
        let content = self.observe(uploads, downloads, enabled, now_ms)?;
        let _ = show_system_notification(app, &content);
        Some(content)
    }

    pub fn reset(&self) {
        self.tracker.lock().reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::DownloadSourceKind;

    fn up(id: &str, name: &str, status: TransferStatus) -> TransferTask {
        TransferTask {
            id: id.to_string(),
            kind: "file".to_string(),
            name: name.to_string(),
            local_path: format!("C:\\Users\\someone\\secret\\{name}"),
            remote_path: format!("/secret/{name}"),
            total_bytes: 100,
            transferred_bytes: 0,
            status,
            error: None,
            speed_bps: 0,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn dl(gid: &str, name: &str, status: DownloadStatus) -> DownloadTask {
        DownloadTask {
            gid: gid.to_string(),
            name: name.to_string(),
            status,
            progress: 0.0,
            total_bytes: 100,
            completed_bytes: 0,
            speed_bps: 0,
            error_code: None,
            error_message: Some("https://example.invalid/secret?token=abc".to_string()),
            dir: "C:\\Users\\someone\\Downloads".to_string(),
            out: name.to_string(),
            source_kind: DownloadSourceKind::Url,
            remote_path: None,
            created_at: 0,
        }
    }

    #[test]
    fn upload_running_to_completed_triggers_once() {
        let mut t = NotificationTracker::new(0, 0);
        assert_eq!(t.observe(&[up("u1", "报告.pdf", TransferStatus::Running)], &[], true, 1_000), None);
        let n = t.observe(&[up("u1", "报告.pdf", TransferStatus::Completed)], &[], true, 2_000).expect("notify");
        assert_eq!(n.title, "上传完成");
        assert_eq!(n.body, "报告.pdf 上传完成");
        // 终态保持不变时轮询不重复通知
        assert_eq!(t.observe(&[up("u1", "报告.pdf", TransferStatus::Completed)], &[], true, 3_000), None);
        assert_eq!(t.observe(&[up("u1", "报告.pdf", TransferStatus::Completed)], &[], true, 10_000), None);
    }

    #[test]
    fn download_active_to_complete_triggers() {
        let mut t = NotificationTracker::new(0, 0);
        assert_eq!(t.observe(&[], &[dl("g1", "视频.mp4", DownloadStatus::Active)], true, 1_000), None);
        let n = t.observe(&[], &[dl("g1", "视频.mp4", DownloadStatus::Complete)], true, 2_000).expect("notify");
        assert_eq!(n.title, "下载完成");
        assert_eq!(n.body, "视频.mp4 下载完成");
        assert_eq!(t.observe(&[], &[dl("g1", "视频.mp4", DownloadStatus::Complete)], true, 3_000), None);
    }

    #[test]
    fn first_seen_terminal_tasks_are_silent_baseline() {
        // 历史旧终态 / 启动时的恢复结果：首次观察即为终态，绝不通知
        let mut t = NotificationTracker::new(0, 0);
        let uploads = vec![
            up("u1", "a.pdf", TransferStatus::Completed),
            up("u2", "b.pdf", TransferStatus::Failed),
            up("u3", "c.pdf", TransferStatus::Canceled),
        ];
        let downloads = vec![
            dl("g1", "d.mp4", DownloadStatus::Complete),
            dl("g2", "e.mp4", DownloadStatus::Error),
            dl("g3", "f.mp4", DownloadStatus::Removed),
        ];
        for now in [0, 1_000, 5_000, 60_000] {
            assert_eq!(t.observe(&uploads, &downloads, true, now), None);
        }
    }

    #[test]
    fn restored_queue_tasks_only_notify_on_real_completion() {
        // 应用启动恢复出的排队任务：先用 Queued/Waiting 作为基线，真正完成时才通知一次
        let mut t = NotificationTracker::new(0, 0);
        assert_eq!(
            t.observe(
                &[up("u1", "恢复上传.pdf", TransferStatus::Queued)],
                &[dl("g1", "恢复下载.mp4", DownloadStatus::Waiting)],
                true,
                0
            ),
            None
        );
        assert_eq!(
            t.observe(
                &[up("u1", "恢复上传.pdf", TransferStatus::Running)],
                &[dl("g1", "恢复下载.mp4", DownloadStatus::Paused)],
                true,
                1_000
            ),
            None
        );
        let n = t
            .observe(
                &[up("u1", "恢复上传.pdf", TransferStatus::Completed)],
                &[dl("g1", "恢复下载.mp4", DownloadStatus::Paused)],
                true,
                2_000,
            )
            .expect("completed upload notifies");
        assert_eq!(n.body, "恢复上传.pdf 上传完成");
        let n = t
            .observe(
                &[up("u1", "恢复上传.pdf", TransferStatus::Completed)],
                &[dl("g1", "恢复下载.mp4", DownloadStatus::Complete)],
                true,
                10_000,
            )
            .expect("resumed download completion notifies");
        assert_eq!(n.body, "恢复下载.mp4 下载完成");
    }

    #[test]
    fn fast_task_queued_to_completed_notifies() {
        let mut t = NotificationTracker::new(0, 0);
        assert_eq!(t.observe(&[up("u1", "小文件.txt", TransferStatus::Queued)], &[], true, 0), None);
        let n = t.observe(&[up("u1", "小文件.txt", TransferStatus::Completed)], &[], true, 1_000).expect("notify");
        assert_eq!(n.title, "上传完成");
    }

    #[test]
    fn failure_notifies_with_retry_hint_without_leaking_error() {
        let mut t = NotificationTracker::new(0, 0);
        t.observe(&[], &[dl("g1", "大文件.mkv", DownloadStatus::Active)], true, 0);
        let failed = dl("g1", "大文件.mkv", DownloadStatus::Error);
        let n = t.observe(&[], &[failed.clone()], true, 1_000).expect("notify");
        assert_eq!(n.title, "下载失败");
        assert_eq!(n.body, "大文件.mkv 下载失败，可在下载管理中重试");
        assert!(!n.body.contains("token"));
        assert!(!n.body.contains("http"));
        // 继续轮询失败任务不会重复通知
        assert_eq!(t.observe(&[], &[failed], true, 2_000), None);
    }

    #[test]
    fn canceled_or_removed_tasks_do_not_notify() {
        let mut t = NotificationTracker::new(0, 0);
        t.observe(&[up("u1", "a.pdf", TransferStatus::Running)], &[], true, 0);
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Canceled)], &[], true, 1_000), None);
        assert_eq!(t.observe(&[], &[dl("g1", "b.mp4", DownloadStatus::Removed)], true, 2_000), None);
        // 取消的任务之后若被重新运行并完成，仍属于合法的新终态
        let n = t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], true, 3_000);
        // 前一个状态是 Canceled（非活动态），不通知；重试路径应先回到 Queued/Running
        assert_eq!(n, None);
    }

    #[test]
    fn retry_then_terminal_notifies_again() {
        let mut t = NotificationTracker::new(0, 0);
        t.observe(&[up("u1", "a.pdf", TransferStatus::Running)], &[], true, 0);
        assert!(t.observe(&[up("u1", "a.pdf", TransferStatus::Failed)], &[], true, 1_000).is_some());
        // 重试 → Queued → Running → Completed：新的终态应再次通知
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Queued)], &[], true, 4_000), None);
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Running)], &[], true, 5_000), None);
        let n = t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], true, 6_000).expect("notify again");
        assert_eq!(n.title, "上传完成");
        assert_eq!(n.body, "a.pdf 上传完成");
    }

    #[test]
    fn same_tick_batch_is_merged_into_one_notification() {
        let mut t = NotificationTracker::new(1000, 3000);
        t.observe(
            &[
                up("u1", "a.pdf", TransferStatus::Running),
                up("u2", "b.pdf", TransferStatus::Running),
                up("u3", "c.pdf", TransferStatus::Running),
            ],
            &[],
            true,
            0,
        );
        let done = [
            up("u1", "a.pdf", TransferStatus::Completed),
            up("u2", "b.pdf", TransferStatus::Completed),
            up("u3", "c.pdf", TransferStatus::Completed),
        ];
        // 第一次看到终态：进入合并窗口，不立即发
        assert_eq!(t.observe(&done, &[], true, 1_000), None);
        assert_eq!(t.pending_count(), 3);
        // 窗口未满仍不发
        assert_eq!(t.observe(&done, &[], true, 1_500), None);
        let n = t.observe(&done, &[], true, 2_000).expect("merged notify");
        assert_eq!(n.title, "上传完成（3 个任务）");
        assert_eq!(n.body, "已完成 3 项：a.pdf、b.pdf、c.pdf");
        assert_eq!(t.pending_count(), 0);
    }

    #[test]
    fn events_across_ticks_in_window_are_merged() {
        let mut t = NotificationTracker::new(1000, 0);
        t.observe(
            &[up("u1", "a.pdf", TransferStatus::Running), up("u2", "b.pdf", TransferStatus::Running)],
            &[dl("g1", "c.mp4", DownloadStatus::Active)],
            true,
            0,
        );
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Completed), up("u2", "b.pdf", TransferStatus::Running)], &[dl("g1", "c.mp4", DownloadStatus::Active)], true, 1_000), None);
        let early = t.observe(
            &[up("u1", "a.pdf", TransferStatus::Completed), up("u2", "b.pdf", TransferStatus::Completed)],
            &[dl("g1", "c.mp4", DownloadStatus::Complete)],
            true,
            1_900,
        );
        assert!(early.is_none(), "合并窗口（自 1000ms 起 1000ms）未满前不应发送");
        assert_eq!(t.pending_count(), 3);
        let n = t
            .observe(
                &[up("u1", "a.pdf", TransferStatus::Completed), up("u2", "b.pdf", TransferStatus::Completed)],
                &[dl("g1", "c.mp4", DownloadStatus::Complete)],
                true,
                2_000,
            )
            .expect("combined merge window");
        assert_eq!(n.title, "传输完成（3 个任务）");
        assert_eq!(n.body, "已完成 3 项：上传 a.pdf、上传 b.pdf、下载 c.mp4");
    }

    #[test]
    fn throttle_keeps_min_interval_and_coalesces_backlog() {
        let mut t = NotificationTracker::new(1000, 3000);
        let uploads = vec![
            up("u1", "a.pdf", TransferStatus::Running),
            up("u2", "b.pdf", TransferStatus::Running),
            up("u3", "c.pdf", TransferStatus::Running),
            up("u4", "d.pdf", TransferStatus::Running),
        ];
        t.observe(&uploads, &[], true, 0);
        let s1 = vec![
            up("u1", "a.pdf", TransferStatus::Completed),
            up("u2", "b.pdf", TransferStatus::Running),
            up("u3", "c.pdf", TransferStatus::Running),
            up("u4", "d.pdf", TransferStatus::Running),
        ];
        assert_eq!(t.observe(&s1, &[], true, 1_000), None);
        let first = t.observe(&s1, &[], true, 2_000).expect("first notify at 2000");
        assert_eq!(first.body, "a.pdf 上传完成");

        // 间隙内又有任务完成：窗口在 3000 已满，但距上一条仅 1000ms，不发
        let s2 = vec![
            up("u1", "a.pdf", TransferStatus::Completed),
            up("u2", "b.pdf", TransferStatus::Completed),
            up("u3", "c.pdf", TransferStatus::Running),
            up("u4", "d.pdf", TransferStatus::Running),
        ];
        assert_eq!(t.observe(&s2, &[], true, 3_000), None);
        assert_eq!(t.observe(&s2, &[], true, 4_900), None);
        assert_eq!(t.pending_count(), 1);
        // 6000ms 时既满足窗口也满足最小间隔 → 发出；同时到来另一个完成也一起合并
        let s3 = vec![
            up("u1", "a.pdf", TransferStatus::Completed),
            up("u2", "b.pdf", TransferStatus::Completed),
            up("u3", "c.pdf", TransferStatus::Completed),
            up("u4", "d.pdf", TransferStatus::Running),
        ];
        let second = t.observe(&s3, &[], true, 6_000).expect("second notify at 6000");
        assert_eq!(second.title, "上传完成（2 个任务）");
        assert_eq!(second.body, "已完成 2 项：b.pdf、c.pdf");
        // 窗口内继续到达的事件被积压，不立即再发
        let s4 = vec![
            up("u1", "a.pdf", TransferStatus::Completed),
            up("u2", "b.pdf", TransferStatus::Completed),
            up("u3", "c.pdf", TransferStatus::Completed),
            up("u4", "d.pdf", TransferStatus::Completed),
        ];
        assert_eq!(t.observe(&s4, &[], true, 7_000), None);
        assert_eq!(t.observe(&s4, &[], true, 8_999), None);
        let third = t.observe(&s4, &[], true, 9_000).expect("third notify at 9000");
        assert_eq!(third.body, "d.pdf 上传完成");
    }

    #[test]
    fn large_batch_truncates_names_and_counts() {
        let mut t = NotificationTracker::new(0, 0);
        let names = ["一.pdf", "二.pdf", "三.pdf", "四.pdf", "五.pdf"];
        let running: Vec<TransferTask> = names.iter().enumerate().map(|(i, n)| up(&format!("u{i}"), n, TransferStatus::Running)).collect();
        t.observe(&running, &[], true, 0);
        let done: Vec<TransferTask> = names.iter().enumerate().map(|(i, n)| up(&format!("u{i}"), n, TransferStatus::Completed)).collect();
        let n = t.observe(&done, &[], true, 1_000).expect("batch notify");
        assert_eq!(n.title, "上传完成（5 个任务）");
        assert_eq!(n.body, "已完成 5 项：一.pdf、二.pdf、三.pdf 等 5 项");
    }

    #[test]
    fn mixed_success_and_failure_batch() {
        let mut t = NotificationTracker::new(0, 0);
        t.observe(
            &[up("u1", "a.pdf", TransferStatus::Running), up("u2", "b.pdf", TransferStatus::Running)],
            &[dl("g1", "c.mp4", DownloadStatus::Active), dl("g2", "d.mp4", DownloadStatus::Active)],
            true,
            0,
        );
        let n = t
            .observe(
                &[up("u1", "a.pdf", TransferStatus::Completed), up("u2", "b.pdf", TransferStatus::Failed)],
                &[dl("g1", "c.mp4", DownloadStatus::Complete), dl("g2", "d.mp4", DownloadStatus::Error)],
                true,
                1_000,
            )
            .expect("mixed notify");
        assert_eq!(n.title, "传输任务已结束：2 个完成，2 个失败");
        assert_eq!(
            n.body,
            "已完成 2 项：上传 a.pdf、下载 c.mp4；失败 2 项：上传 b.pdf、下载 d.mp4（可在传输或下载管理中重试）"
        );
    }

    #[test]
    fn disabled_tracks_state_but_never_notifies_or_backfills() {
        let mut t = NotificationTracker::new(0, 0);
        // 关闭期间任务从运行到完成
        t.observe(&[up("u1", "a.pdf", TransferStatus::Running)], &[], false, 0);
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], false, 1_000), None);
        assert_eq!(t.pending_count(), 0);
        // 重新开启：已结束的旧任务不补发
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], true, 2_000), None);
        // 新任务仍能正常通知
        t.observe(&[up("u1", "a.pdf", TransferStatus::Completed), up("u2", "b.pdf", TransferStatus::Running)], &[], true, 3_000);
        let n = t
            .observe(&[up("u1", "a.pdf", TransferStatus::Completed), up("u2", "b.pdf", TransferStatus::Completed)], &[], true, 4_000)
            .expect("new completion notifies");
        assert_eq!(n.body, "b.pdf 上传完成");
    }

    #[test]
    fn disabling_clears_pending_batch() {
        let mut t = NotificationTracker::new(1000, 0);
        t.observe(&[up("u1", "a.pdf", TransferStatus::Running)], &[], true, 0);
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], true, 1_000), None);
        assert_eq!(t.pending_count(), 1);
        // 合并窗口未结束前关闭开关：待发批次必须丢弃
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], false, 1_500), None);
        assert_eq!(t.pending_count(), 0);
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], true, 3_000), None);
    }

    #[test]
    fn retried_task_within_merge_window_withdraws_pending_notification() {
        let mut t = NotificationTracker::new(1000, 0);
        t.observe(&[up("u1", "a.pdf", TransferStatus::Running)], &[], true, 0);
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Failed)], &[], true, 1_000), None);
        assert_eq!(t.pending_count(), 1);
        // 发出前用户点了重试
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Queued)], &[], true, 1_500), None);
        assert_eq!(t.pending_count(), 0);
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Queued)], &[], true, 5_000), None);
    }

    #[test]
    fn vanished_task_is_pruned_and_not_notified_later() {
        let mut t = NotificationTracker::new(0, 0);
        t.observe(&[up("u1", "a.pdf", TransferStatus::Running)], &[], true, 0);
        // 任务被清除/移除，快照为空
        assert_eq!(t.observe(&[], &[], true, 1_000), None);
        // 之后同 id 首次出现已是终态：按基线处理，不补发
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], true, 2_000), None);
    }

    #[test]
    fn sanitize_display_name_strips_paths_and_control_chars() {
        assert_eq!(sanitize_display_name("C:\\Users\\alice\\Desktop\\季度报告.pdf"), "季度报告.pdf");
        assert_eq!(sanitize_display_name("/home/alice/secret/a.txt"), "a.txt");
        assert_eq!(sanitize_display_name("a\nb\tc\r.pdf"), "a b c .pdf");
        assert_eq!(sanitize_display_name("   "), "未命名任务");
        assert_eq!(sanitize_display_name("C:\\Users\\alice\\"), "未命名任务");
        assert_eq!(sanitize_display_name(""), "未命名任务");
        let long = "长".repeat(80);
        let cleaned = sanitize_display_name(&long);
        assert_eq!(cleaned.chars().count(), MAX_NAME_CHARS + 1);
        assert!(cleaned.ends_with('…'));
    }

    #[test]
    fn notification_body_never_contains_paths_or_urls() {
        let mut t = NotificationTracker::new(0, 0);
        t.observe(&[up("u1", "C:\\Users\\alice\\secret\\report.pdf", TransferStatus::Running)], &[], true, 0);
        let n = t
            .observe(&[up("u1", "C:\\Users\\alice\\secret\\report.pdf", TransferStatus::Completed)], &[], true, 1_000)
            .expect("notify");
        assert_eq!(n.body, "report.pdf 上传完成");
        assert!(!n.body.contains("alice"));
        assert!(!n.body.contains("secret"));
    }

    #[test]
    fn multiple_failures_merge_with_hints() {
        let mut t = NotificationTracker::new(0, 0);
        t.observe(&[], &[dl("g1", "a.mp4", DownloadStatus::Active), dl("g2", "b.mp4", DownloadStatus::Active)], true, 0);
        let n = t
            .observe(&[], &[dl("g1", "a.mp4", DownloadStatus::Error), dl("g2", "b.mp4", DownloadStatus::Error)], true, 1_000)
            .expect("notify");
        assert_eq!(n.title, "下载失败（2 个任务）");
        assert_eq!(n.body, "失败 2 项：a.mp4、b.mp4（可在下载管理中重试）");
    }

    #[test]
    fn empty_batch_build_is_defensive() {
        let n = build_notification(&[]);
        assert_eq!(n.title, "传输任务结束");
        assert!(n.body.is_empty());
    }

    #[test]
    fn reset_returns_to_baseline_semantics() {
        let mut t = NotificationTracker::new(0, 0);
        t.observe(&[up("u1", "a.pdf", TransferStatus::Running)], &[], true, 0);
        t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], true, 1_000);
        t.reset();
        // reset 后同一任务的终态被当成启动时旧终态，不再补发
        assert_eq!(t.observe(&[up("u1", "a.pdf", TransferStatus::Completed)], &[], true, 2_000), None);
    }
}
