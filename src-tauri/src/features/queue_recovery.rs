//! F02：队列恢复映射（纯函数，无 I/O，便于单测覆盖状态矩阵）。
//!
//! 语义约定：
//! - 上传任务在进程退出后不可能保持 Running；分片 session 与 part_done 都是内存态，
//!   远端 upload session 也已失效，所以 Running/Queued 一律重置为 Queued 并清零进度，
//!   由调度器重新走完整上传流程；Paused 保持暂停语义；Completed/Canceled/Failed 终态不复活。
//! - 下载任务在 aria2 进程重启后旧 GID 全部失效：未完成（Active/Waiting/Paused）按持久化
//!   元数据重新 addUri（携带 out/dir/paused 与 control 文件续传）；Complete/Error 仅作为
//!   历史归档保留，不再重新下载；Removed 丢弃。

use super::queue_store::{redact_sensitive, PersistedDownload, PersistedUpload};
use crate::types::{DownloadSourceKind, DownloadStatus, TransferStatus};

/// 上传持久化记录的语义有效性（空 id / 空路径的记录不参与恢复）。
pub fn is_valid_persisted_upload(p: &PersistedUpload) -> bool {
    !p.id.trim().is_empty() && !p.local_path.trim().is_empty() && !p.remote_path.trim().is_empty()
}

/// 把持久化上传记录映射为运行时 `TransferTask`（安全重置所有瞬时状态）。
pub fn recover_upload_task(p: PersistedUpload, now_ms: i64) -> crate::types::TransferTask {
    let status = match p.status {
        TransferStatus::Running | TransferStatus::Queued => TransferStatus::Queued,
        other => other,
    };
    let completed = status == TransferStatus::Completed;
    let total = p.total_bytes;
    let transferred = if completed {
        total.max(p.transferred_bytes)
    } else {
        0
    };
    let error = if status == TransferStatus::Failed {
        p.error
            .as_deref()
            .map(redact_sensitive)
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let updated_at = match status {
        TransferStatus::Queued | TransferStatus::Paused => now_ms,
        _ => p.updated_at,
    };
    crate::types::TransferTask {
        id: p.id,
        kind: if p.kind.is_empty() { "upload".to_string() } else { p.kind },
        name: p.name,
        local_path: p.local_path,
        remote_path: p.remote_path,
        total_bytes: total,
        transferred_bytes: transferred,
        status,
        error,
        speed_bps: 0,
        created_at: p.created_at,
        updated_at,
    }
}

/// 下载恢复动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadRecoveryPlan {
    /// 终态：只保留历史展示（Complete 保持完成、Error 保持失败），绝不重新 addUri。
    Archive { status: DownloadStatus },
    /// 未完成：用持久化元数据重新 addUri；`paused` 为 true 时以暂停态添加（保留暂停语义）。
    Readd { paused: bool },
    /// 已移除：直接丢弃。
    Drop,
}

/// 下载持久化状态 → 恢复动作映射。
pub fn plan_download_recovery(p: &PersistedDownload) -> DownloadRecoveryPlan {
    match p.status {
        DownloadStatus::Complete => DownloadRecoveryPlan::Archive { status: DownloadStatus::Complete },
        DownloadStatus::Error => DownloadRecoveryPlan::Archive { status: DownloadStatus::Error },
        DownloadStatus::Removed => DownloadRecoveryPlan::Drop,
        DownloadStatus::Paused => DownloadRecoveryPlan::Readd { paused: true },
        DownloadStatus::Active | DownloadStatus::Waiting => DownloadRecoveryPlan::Readd { paused: p.paused },
    }
}

/// 恢复时是否需要从云端重新获取下载直链（带签名的 URL 可能已过期）。
pub fn needs_signed_url_refresh(p: &PersistedDownload) -> bool {
    p.source_kind == DownloadSourceKind::Cloud
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::FileItem;

    fn upload(id: &str, status: TransferStatus, transferred: u64) -> PersistedUpload {
        PersistedUpload {
            id: id.to_string(),
            kind: "upload".to_string(),
            name: "a.txt".to_string(),
            local_path: "C:/tmp/a.txt".to_string(),
            remote_path: "/docs".to_string(),
            total_bytes: 100,
            transferred_bytes: transferred,
            status,
            error: None,
            created_at: 10,
            updated_at: 20,
            account_key: String::new(),
        }
    }

    #[test]
    fn upload_recovery_matrix() {
        let now = 999;

        let running = recover_upload_task(upload("r", TransferStatus::Running, 60), now);
        assert_eq!(running.status, TransferStatus::Queued);
        assert_eq!(running.transferred_bytes, 0);
        assert_eq!(running.speed_bps, 0);
        assert!(running.error.is_none());
        assert_eq!(running.updated_at, now);
        assert_eq!(running.created_at, 10);
        assert_eq!(running.local_path, "C:/tmp/a.txt");

        let queued = recover_upload_task(upload("q", TransferStatus::Queued, 30), now);
        assert_eq!(queued.status, TransferStatus::Queued);
        assert_eq!(queued.transferred_bytes, 0);

        let mut paused_p = upload("p", TransferStatus::Paused, 40);
        paused_p.error = Some("ERR_API:旧错误".to_string());
        let paused = recover_upload_task(paused_p, now);
        assert_eq!(paused.status, TransferStatus::Paused);
        assert_eq!(paused.transferred_bytes, 0);
        assert!(paused.error.is_none());
        assert_eq!(paused.updated_at, now);

        let completed = recover_upload_task(upload("c", TransferStatus::Completed, 100), now);
        assert_eq!(completed.status, TransferStatus::Completed);
        assert_eq!(completed.transferred_bytes, 100);
        assert_eq!(completed.total_bytes, 100);
        assert_eq!(completed.updated_at, 20);

        let mut failed_p = upload("f", TransferStatus::Failed, 55);
        failed_p.error = Some("ERR_API:上传失败 https://signed.example.com/x?sign=abc".to_string());
        let failed = recover_upload_task(failed_p, now);
        assert_eq!(failed.status, TransferStatus::Failed);
        assert_eq!(failed.transferred_bytes, 0);
        let err = failed.error.expect("failed keeps sanitized error");
        assert!(err.starts_with("ERR_API:上传失败"));
        assert!(!err.contains("https://"));
        assert!(!err.contains("abc"));

        let mut canceled_p = upload("x", TransferStatus::Canceled, 10);
        canceled_p.error = Some("stale".to_string());
        let canceled = recover_upload_task(canceled_p, now);
        assert_eq!(canceled.status, TransferStatus::Canceled);
        assert_eq!(canceled.transferred_bytes, 0);
        assert!(canceled.error.is_none());

        let mut empty_kind = upload("k", TransferStatus::Queued, 0);
        empty_kind.kind = String::new();
        assert_eq!(recover_upload_task(empty_kind, now).kind, "upload");
    }

    #[test]
    fn valid_persisted_upload_requires_id_and_paths() {
        assert!(is_valid_persisted_upload(&upload("a", TransferStatus::Queued, 0)));
        let mut p = upload("", TransferStatus::Queued, 0);
        assert!(!is_valid_persisted_upload(&p));
        p = upload("a", TransferStatus::Queued, 0);
        p.local_path = " ".to_string();
        assert!(!is_valid_persisted_upload(&p));
        p = upload("a", TransferStatus::Queued, 0);
        p.remote_path = String::new();
        assert!(!is_valid_persisted_upload(&p));
    }

    fn download(status: DownloadStatus, paused: bool) -> PersistedDownload {
        PersistedDownload {
            gid: "g1".to_string(),
            source_kind: DownloadSourceKind::Cloud,
            remote_path: Some("/dir".to_string()),
            cloud_item: Some(FileItem {
                id: "i1".to_string(),
                name: "a.bin".to_string(),
                size: 100,
                is_dir: false,
                created: Default::default(),
                updated: Default::default(),
                thumb: Default::default(),
                path: Some("/dir/a.bin".to_string()),
                md5: None,
                starred: false,
                starred_at: None,
                user_tags: Vec::new(),
            }),
            cloud_domain: Some("personal".to_string()),
            url: "https://d.example.com/a.bin?sign=x".to_string(),
            dir: "C:/Downloads".to_string(),
            out: "a.bin".to_string(),
            created_at: 1,
            status,
            paused,
            completed_bytes: 10,
            total_bytes: 100,
            error_code: None,
            error_message: None,
            updated_at: 2,
            account_key: String::new(),
        }
    }

    #[test]
    fn download_recovery_matrix() {
        assert_eq!(
            plan_download_recovery(&download(DownloadStatus::Active, false)),
            DownloadRecoveryPlan::Readd { paused: false }
        );
        assert_eq!(
            plan_download_recovery(&download(DownloadStatus::Waiting, false)),
            DownloadRecoveryPlan::Readd { paused: false }
        );
        assert_eq!(
            plan_download_recovery(&download(DownloadStatus::Active, true)),
            DownloadRecoveryPlan::Readd { paused: true }
        );
        assert_eq!(
            plan_download_recovery(&download(DownloadStatus::Paused, false)),
            DownloadRecoveryPlan::Readd { paused: true }
        );
        assert_eq!(
            plan_download_recovery(&download(DownloadStatus::Paused, true)),
            DownloadRecoveryPlan::Readd { paused: true }
        );
        assert_eq!(
            plan_download_recovery(&download(DownloadStatus::Complete, false)),
            DownloadRecoveryPlan::Archive { status: DownloadStatus::Complete }
        );
        assert_eq!(
            plan_download_recovery(&download(DownloadStatus::Error, false)),
            DownloadRecoveryPlan::Archive { status: DownloadStatus::Error }
        );
        assert_eq!(
            plan_download_recovery(&download(DownloadStatus::Removed, false)),
            DownloadRecoveryPlan::Drop
        );
    }

    #[test]
    fn only_cloud_downloads_need_signed_url_refresh() {
        assert!(needs_signed_url_refresh(&download(DownloadStatus::Paused, true)));
        let mut p = download(DownloadStatus::Paused, true);
        p.source_kind = DownloadSourceKind::Url;
        assert!(!needs_signed_url_refresh(&p));
    }
}
