//! F02：上传/下载队列跨进程持久化与恢复的回归测试。
//!
//! 覆盖：
//! - QueueStore round-trip、原子写、损坏/截断/缺版本/未知版本备份重建、坏条目跳过、读/写失败容错、节流合并、多实例合并；
//! - 脱敏（日志与持久化错误不泄露 token / Cookie / 签名 URL / 密码）；
//! - 上传状态恢复矩阵与 UploadManager 交互（enqueue/pause/cancel/retry/clear_completed/restore）；
//! - 下载恢复映射与 Aria2Manager 元数据持久化、归档、历史上限；
//! - 真实 aria2 进程重启后按持久化元数据恢复（续传、保持暂停、不复活历史/已移除任务）。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pannext_lib::aria2::{Aria2Manager, DownloadMeta};
use pannext_lib::features::queue_recovery::{
    is_valid_persisted_upload, plan_download_recovery, recover_upload_task, DownloadRecoveryPlan,
};
use pannext_lib::features::queue_store::{
    prune_downloads, prune_uploads, redact_sensitive, PersistedDownload, PersistedUpload, PersistUrgency, QueueLoadStatus,
    QueueStore, QueueStoreOptions, DEFAULT_MAX_HISTORY, QUEUE_FILE_NAME, QUEUE_SCHEMA_VERSION,
};
use pannext_lib::protocol::client::{CmccClient, HttpClients, SessionData};
use pannext_lib::transfer::UploadManager;
use pannext_lib::types::{
    DownloadSourceKind, DownloadStatus, DownloadTask, FileItem, TransferSettings, TransferStatus,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let unique = format!("pannext-f02-{}-{}-{}", tag, std::process::id(), DIR_SEQ.fetch_add(1, Ordering::SeqCst));
    let dir = std::env::temp_dir().join(&unique);
    match fs::create_dir_all(&dir) {
        Ok(()) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let fallback = std::env::current_dir().unwrap().join(unique);
            fs::create_dir_all(&fallback).expect("create fallback temp dir");
            fallback
        }
        Err(e) => panic!("create temp dir: {e}"),
    }
}

fn cleanup(dir: &Path) {
    let name = dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    assert!(name.starts_with("pannext-f02-"), "refuse to delete non-test dir {}", dir.display());
    // Windows 只读文件会阻止删除：先清掉只读属性。
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Ok(meta) = fs::metadata(&p) {
                    let mut perms = meta.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    perms.set_readonly(false);
                    let _ = fs::set_permissions(&p, perms);
                }
            }
        }
    }
    let _ = fs::remove_dir_all(dir);
}

fn set_readonly(path: &Path, readonly: bool) {
    let meta = fs::metadata(path).expect("metadata for readonly toggle");
    let mut perms = meta.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(readonly);
    fs::set_permissions(path, perms).expect("set permissions");
}

fn backup_files(dir: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().starts_with(prefix))
                .unwrap_or(false)
        })
        .collect();
    out.sort();
    out
}

fn upload(id: &str, status: TransferStatus) -> PersistedUpload {
    PersistedUpload {
        id: id.to_string(),
        kind: "upload".to_string(),
        name: format!("{id}.bin"),
        local_path: format!("C:/data/{id}.bin"),
        remote_path: format!("/docs/{id}.bin"),
        total_bytes: 1000,
        transferred_bytes: 0,
        status,
        error: None,
        created_at: 100,
        updated_at: 200,
        account_key: String::new(),
    }
}

fn download(gid: &str, status: DownloadStatus, paused: bool) -> PersistedDownload {
    PersistedDownload {
        gid: gid.to_string(),
        source_kind: DownloadSourceKind::Url,
        url: format!("https://cdn.example.com/{gid}?sign=abc"),
        dir: "C:/dl".to_string(),
        out: format!("{gid}.bin"),
        created_at: 500,
        status,
        paused,
        ..Default::default()
    }
}

fn test_client() -> CmccClient {
    CmccClient::new(SessionData::default(), Arc::new(HttpClients::new()))
}

fn test_settings(dir: &Path) -> TransferSettings {
    TransferSettings {
        download_concurrency: 2,
        upload_concurrency: 1,
        default_download_dir: dir.to_string_lossy().to_string(),
        max_upload_bps: 0,
        max_download_bps: 0,
        notify_on_complete: false,
    }
}

// ---------------------------------------------------------------------------
// QueueStore：基础持久化 / 容错 / 并发
// ---------------------------------------------------------------------------

#[test]
fn store_round_trip_persists_uploads_and_downloads() {
    let dir = temp_dir("roundtrip");
    let path = dir.join(QUEUE_FILE_NAME);
    let (store, report) = QueueStore::open(path.clone());
    assert_eq!(report.status, QueueLoadStatus::Fresh);
    assert_eq!(report.revision, 1, "fresh store writes an empty schema-v1 file");
    assert_eq!(store.snapshot().schema_version, QUEUE_SCHEMA_VERSION);

    let mut u1 = upload("u1", TransferStatus::Queued);
    u1.remote_path = "/文档/报告.bin".to_string();
    let mut u2 = upload("u2", TransferStatus::Completed);
    u2.transferred_bytes = 1000;
    let d1 = PersistedDownload {
        gid: "g1".into(),
        source_kind: DownloadSourceKind::Cloud,
        remote_path: Some("/videos/movie.mkv".into()),
        cloud_item: Some(FileItem {
            id: "f-1".into(),
            name: "movie.mkv".into(),
            size: 4096,
            is_dir: false,
            created: "c".into(),
            updated: "u".into(),
            thumb: "".into(),
            path: Some("/videos/movie.mkv".into()),
            md5: Some("abc".into()),
            starred: false,
            starred_at: None,
            user_tags: Vec::new(),
        }),
        cloud_domain: Some("https://yun.example.com".into()),
        url: "https://yun.example.com/file?sign=abc&token=xyz".into(),
        dir: "C:/dl".into(),
        out: "movie.mkv".into(),
        created_at: 111,
        status: DownloadStatus::Paused,
        paused: true,
        completed_bytes: 1024,
        total_bytes: 4096,
        error_code: None,
        error_message: None,
        updated_at: 222,
        account_key: String::new(),
    };
    let d2 = download("g2", DownloadStatus::Active, false);

    assert_eq!(store.replace_uploads(vec![u1.clone(), u2.clone()], PersistUrgency::Now).unwrap(), true);
    assert_eq!(store.replace_downloads(vec![d1.clone(), d2.clone()], PersistUrgency::Now).unwrap(), true);
    let rev_before = store.revision();
    assert_eq!(rev_before, 3);
    drop(store);

    // 落盘内容为可读 JSON，带 schemaVersion/revision 顶层字段。
    let raw: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["schemaVersion"], serde_json::json!(QUEUE_SCHEMA_VERSION));
    assert_eq!(raw["revision"], serde_json::json!(rev_before));
    assert_eq!(raw["uploads"].as_array().unwrap().len(), 2);
    assert_eq!(raw["downloads"].as_array().unwrap().len(), 2);
    assert!(raw["updatedAt"].as_i64().unwrap() > 0);
    // 恢复所需的业务元数据（含可能过期的签名 URL）必须原样可读。
    assert_eq!(raw["downloads"][0]["url"], serde_json::json!(d1.url));
    assert_eq!(raw["downloads"][0]["cloudItem"]["id"], serde_json::json!("f-1"));
    // 不落盘运行时字段。
    assert!(raw["uploads"][0].get("speedBps").is_none());
    assert!(raw["uploads"][0].get("partDone").is_none());
    // 不留下临时文件。
    assert!(backup_files(&dir, ".transfer_queue.json.tmp-").is_empty());

    // 重新打开后 round-trip 一致。
    let (store2, report2) = QueueStore::open(path.clone());
    assert_eq!(report2.status, QueueLoadStatus::Loaded);
    assert_eq!(report2.revision, rev_before);
    let snap = store2.snapshot();
    assert_eq!(snap.uploads, vec![u1, u2]);
    assert_eq!(snap.downloads, vec![d1, d2]);
    assert_eq!(snap.revision, rev_before);
    drop(store2);
    cleanup(&dir);
}

#[test]
fn store_corrupt_truncated_and_missing_version_files_are_backed_up_and_rebuilt() {
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("truncated", br#"{"schemaVersion":1,"revision":7,"uploads":[{"id":"u1","localPath":"https://secret.example/x?token=SECRET_RAWLOG"#.to_vec()),
        ("garbage", b"this is not json at all {{".to_vec()),
        ("missing-version", br#"{"uploads":[],"downloads":[]}"#.to_vec()),
        ("string-version", br#"{"schemaVersion":"1","uploads":[]}"#.to_vec()),
        ("top-level-array", br#"[1,2,3]"#.to_vec()),
        ("empty-file", Vec::new()),
    ];
    for (tag, bytes) in cases {
        let dir = temp_dir(&format!("corrupt-{tag}"));
        let path = dir.join(QUEUE_FILE_NAME);
        fs::write(&path, &bytes).unwrap();
        let (store, report) = QueueStore::open(path.clone());
        assert!(
            matches!(report.status, QueueLoadStatus::CorruptRebuilt { backup: Some(_) }),
            "[{tag}] expected corrupt rebuild, got {:?}",
            report.status
        );
        assert!(!report.warnings.is_empty(), "[{tag}] warnings should be recorded");
        let backups = backup_files(&dir, "transfer_queue.json.corrupt-");
        assert_eq!(backups.len(), 1, "[{tag}] original file should be kept as backup");
        assert_eq!(fs::read(&backups[0]).unwrap(), bytes, "[{tag}] backup bytes must equal original");
        // 原路径已重建为合法空队列。
        assert!(store.snapshot().uploads.is_empty() && store.snapshot().downloads.is_empty());
        let rebuilt: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(rebuilt["schemaVersion"], serde_json::json!(QUEUE_SCHEMA_VERSION));
        assert_eq!(rebuilt["revision"], serde_json::json!(1));
        // 可读日志且不泄露损坏文件里的秘密。
        let log = fs::read_to_string(store.log_path()).unwrap_or_default();
        assert!(log.contains("损坏"), "[{tag}] log should explain the corruption: {log}");
        assert!(!log.contains("SECRET_RAWLOG"), "[{tag}] log leaked content: {log}");
        assert!(!log.contains("https://secret.example"), "[{tag}] log leaked url: {log}");
        // 重建后可以继续正常写入。
        assert!(store.replace_uploads(vec![upload("after", TransferStatus::Queued)], PersistUrgency::Now).is_ok());
        drop(store);
        cleanup(&dir);
    }
}

#[test]
fn store_unknown_version_is_backed_up_never_overwritten() {
    let dir = temp_dir("unsupported");
    let path = dir.join(QUEUE_FILE_NAME);
    let original = br#"{"schemaVersion":7,"revision":42,"updatedAt":1,"uploads":[{"id":"future","localPath":"C:/a","remotePath":"/a","status":"queued"}],"downloads":[{"gid":"new-schema","status":"active"}]}"#.to_vec();
    fs::write(&path, &original).unwrap();
    let (store, report) = QueueStore::open(path.clone());
    match &report.status {
        QueueLoadStatus::UnsupportedVersion { found, backup } => {
            assert_eq!(*found, 7);
            assert!(backup.is_some());
        }
        other => panic!("expected UnsupportedVersion, got {other:?}"),
    }
    let backups = backup_files(&dir, "transfer_queue.json.unsupported-v7-");
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(&backups[0]).unwrap(), original, "future-version file preserved verbatim");
    // 空队列重建，schema 当前版本。
    let snap = store.snapshot();
    assert!(snap.uploads.is_empty() && snap.downloads.is_empty());
    assert_eq!(snap.schema_version, QUEUE_SCHEMA_VERSION);
    let log = fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(log.contains("版本"), "log should mention version: {log}");
    drop(store);
    cleanup(&dir);
}

#[test]
fn store_skips_malformed_and_duplicate_entries_but_keeps_valid_ones() {
    let dir = temp_dir("bad-entries");
    let path = dir.join(QUEUE_FILE_NAME);
    let json = serde_json::json!({
        "schemaVersion": 1,
        "revision": 9,
        "updatedAt": 123,
        "uploads": [
            upload("u1", TransferStatus::Queued),
            {"id": 5},
            upload("u1", TransferStatus::Paused),
            upload("u2", TransferStatus::Paused),
            17
        ],
        "downloads": [
            download("d1", DownloadStatus::Active, false),
            {"gid": "bad-status", "status": "nonsense"},
            {"gid": "", "status": "active"},
            download("d1", DownloadStatus::Paused, true)
        ]
    });
    fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    let (store, report) = QueueStore::open(path.clone());
    assert_eq!(report.status, QueueLoadStatus::Loaded);
    assert_eq!(report.skipped_uploads, 3, "id:5, duplicate u1 and non-object entry");
    assert_eq!(report.skipped_downloads, 3, "bad status, empty gid, duplicate d1");
    assert_eq!(report.warnings.len(), 1);
    let snap = store.snapshot();
    assert_eq!(snap.revision, 9);
    assert_eq!(snap.uploads.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), vec!["u1", "u2"]);
    assert_eq!(snap.uploads[0].status, TransferStatus::Queued, "first occurrence wins");
    assert_eq!(snap.downloads.iter().map(|d| d.gid.as_str()).collect::<Vec<_>>(), vec!["d1"]);
    assert_eq!(snap.downloads[0].status, DownloadStatus::Active);
    let log = fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(log.contains("跳过"), "log should mention skipped entries: {log}");
    drop(store);
    cleanup(&dir);
}

#[test]
fn store_read_failure_is_tolerated_and_recovers_when_path_becomes_readable() {
    let dir = temp_dir("read-fail");
    let path = dir.join(QUEUE_FILE_NAME);
    // 路径被一个目录占用：读取必然失败（非 NotFound）。
    fs::create_dir_all(&path).unwrap();
    let (store, report) = QueueStore::open(path.clone());
    assert_eq!(report.status, QueueLoadStatus::ReadFailed, "report={:?}", report);
    assert!(!report.warnings.is_empty());
    assert!(store.snapshot().uploads.is_empty());
    // 不崩溃、原路径保持不动；写入失败返回 Err 但不 panic。
    let err = store.replace_uploads(vec![upload("u1", TransferStatus::Queued)], PersistUrgency::Now);
    assert!(err.is_err(), "writing over a directory must fail gracefully");
    assert!(path.is_dir(), "existing path must not be destroyed by a failed write");
    // 写失败日志可读且带 ERR_ 前缀/错误说明。
    let log = fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(log.contains("ERROR"), "write failure should be logged: {log}");
    // 路径恢复可用后，未落盘的脏区可以成功刷盘。
    fs::remove_dir(&path).unwrap();
    let flushed = store.flush_pending().expect("flush after path becomes writable");
    assert!(flushed, "dirty section must still be pending after failed write");
    let (store2, report2) = QueueStore::open(path.clone());
    assert_eq!(report2.status, QueueLoadStatus::Loaded);
    assert_eq!(store2.snapshot().uploads.len(), 1);
    assert_eq!(store2.snapshot().uploads[0].id, "u1");
    drop(store);
    drop(store2);
    cleanup(&dir);
}

#[test]
fn store_write_failure_keeps_old_file_intact_and_retries() {
    let dir = temp_dir("write-fail");
    let path = dir.join(QUEUE_FILE_NAME);
    let (store, _) = QueueStore::open(path.clone());
    store.replace_uploads(vec![upload("v1", TransferStatus::Queued)], PersistUrgency::Now).unwrap();
    let old_bytes = fs::read(&path).unwrap();

    // 目标文件只读：Windows 上 rename 覆盖只读文件失败，旧文件必须保持完整。
    set_readonly(&path, true);
    let res = store.replace_uploads(vec![upload("v2", TransferStatus::Queued), upload("v3", TransferStatus::Paused)], PersistUrgency::Now);
    assert!(res.is_err(), "write over a readonly queue file should fail");
    assert_eq!(fs::read(&path).unwrap(), old_bytes, "old queue file must stay intact after failed replace");
    assert!(backup_files(&dir, ".transfer_queue.json.tmp-").is_empty(), "failed write must clean its temp file");
    // 内存里保留最新意图并标记脏区。
    assert!(store.has_pending());
    assert_eq!(store.snapshot().uploads.len(), 2);
    let log = fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(log.contains("ERROR"), "failure should be logged: {log}");

    // 恢复可写后重试成功。
    set_readonly(&path, false);
    let flushed = store.flush_pending().expect("flush retry after permissions restored");
    assert!(flushed);
    assert!(!store.has_pending());
    let disk: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let ids: Vec<&str> = disk["uploads"].as_array().unwrap().iter().map(|u| u["id"].as_str().unwrap()).collect();
    assert_eq!(ids, vec!["v2", "v3"]);
    assert!(disk["revision"].as_u64().unwrap() > 1);
    drop(store);
    cleanup(&dir);
}

#[test]
fn store_concurrent_updates_are_serialized_and_none_are_lost() {
    let dir = temp_dir("concurrent");
    let path = dir.join(QUEUE_FILE_NAME);
    let (store, _) = QueueStore::open(path.clone());
    let threads = 8usize;
    let per_thread = 25usize;
    let mut handles = Vec::new();
    for t in 0..threads {
        let s = store.clone();
        handles.push(std::thread::spawn(move || {
            for i in 0..per_thread {
                s.update_all(
                    |st| {
                        st.uploads.push(upload(&format!("u-{t}-{i}"), TransferStatus::Queued));
                        if i % 5 == 0 {
                            st.downloads.push(download(&format!("d-{t}-{i}"), DownloadStatus::Waiting, false));
                        }
                    },
                    PersistUrgency::Now,
                )
                .expect("concurrent update should succeed");
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let snap = store.snapshot();
    assert_eq!(snap.uploads.len(), threads * per_thread, "no upload update lost");
    assert_eq!(snap.downloads.len(), threads * (per_thread / 5), "no download update lost");
    let mut unique: Vec<&str> = snap.uploads.iter().map(|u| u.id.as_str()).collect();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), threads * per_thread, "all uploads unique");
    assert_eq!(store.writes_total(), (threads * per_thread) as u64);
    assert_eq!(snap.revision, 1 + (threads * per_thread) as u64);
    // 磁盘与内存一致，无残留临时文件。
    let (reopened, report) = QueueStore::open(path.clone());
    assert_eq!(report.status, QueueLoadStatus::Loaded);
    assert_eq!(reopened.snapshot().uploads.len(), threads * per_thread);
    assert_eq!(reopened.snapshot().downloads.len(), threads * (per_thread / 5));
    assert!(backup_files(&dir, ".transfer_queue.json.tmp-").is_empty());
    drop(store);
    drop(reopened);
    cleanup(&dir);
}

#[test]
fn store_throttled_progress_writes_are_coalesced() {
    let dir = temp_dir("throttle");
    let path = dir.join(QUEUE_FILE_NAME);
    let options = QueueStoreOptions { min_progress_interval_ms: 300, lock_timeout_ms: 2000, max_history: 50 };
    let (store, _) = QueueStore::open_with_options(path.clone(), options);
    let mut u = upload("u1", TransferStatus::Running);
    u.transferred_bytes = 0;
    store.replace_uploads(vec![u.clone()], PersistUrgency::Now).unwrap();
    assert_eq!(store.writes_total(), 1);

    // 高频进度（模拟每 100ms 一次）在窗口内被合并：不落盘、只更新内存。
    for i in 1..=40u64 {
        u.transferred_bytes = i * 10;
        store.replace_uploads(vec![u.clone()], PersistUrgency::Throttled).unwrap();
    }
    assert_eq!(store.writes_total(), 1, "throttled progress must not hit disk every time");
    assert!(store.throttled_skips() >= 39, "skips={}", store.throttled_skips());
    assert!(store.has_pending());
    assert_eq!(store.snapshot().uploads[0].transferred_bytes, 400);
    let disk: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(disk["uploads"][0]["transferredBytes"], serde_json::json!(0), "disk still has the last flushed value");

    // 超过窗口后，下一次 Throttled 或 flush_pending 落盘最新值。
    std::thread::sleep(Duration::from_millis(320));
    u.transferred_bytes = 410;
    store.replace_uploads(vec![u.clone()], PersistUrgency::Throttled).unwrap();
    assert_eq!(store.writes_total(), 2);
    assert!(!store.has_pending());
    let disk: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(disk["uploads"][0]["transferredBytes"], serde_json::json!(410));

    // 关键状态迁移 Now 立即落盘，不受节流窗口影响。
    u.status = TransferStatus::Paused;
    store.replace_uploads(vec![u.clone()], PersistUrgency::Now).unwrap();
    assert_eq!(store.writes_total(), 3);
    let disk: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(disk["uploads"][0]["status"], serde_json::json!("paused"));
    drop(store);
    cleanup(&dir);
}

#[test]
fn store_merges_with_other_instance_updates_per_section() {
    let dir = temp_dir("merge");
    let path = dir.join(QUEUE_FILE_NAME);
    let options = QueueStoreOptions { min_progress_interval_ms: 2000, lock_timeout_ms: 2000, max_history: 50 };
    let (a, _) = QueueStore::open_with_options(path.clone(), options.clone());
    let (b, _) = QueueStore::open_with_options(path.clone(), options);
    assert_eq!(a.revision(), 1);
    assert_eq!(b.revision(), 1);

    // A 写上传分区。
    a.replace_uploads(vec![upload("u1", TransferStatus::Queued)], PersistUrgency::Now).unwrap();
    assert_eq!(a.revision(), 2);
    // B 的缓存已过期，但写下载分区时以磁盘为基线合并，不覆盖 A 的上传分区。
    b.replace_downloads(vec![download("d1", DownloadStatus::Active, false)], PersistUrgency::Now).unwrap();
    assert_eq!(b.revision(), 3);
    let snap_b = b.snapshot();
    assert_eq!(snap_b.uploads.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), vec!["u1"]);
    assert_eq!(snap_b.downloads.iter().map(|d| d.gid.as_str()).collect::<Vec<_>>(), vec!["d1"]);
    let disk: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(disk["revision"], serde_json::json!(3));
    assert_eq!(disk["uploads"].as_array().unwrap().len(), 1);
    assert_eq!(disk["downloads"].as_array().unwrap().len(), 1);

    // A 的缓存也过期：再写上传分区时保留 B 写入的下载分区。
    a.replace_uploads(vec![upload("u2", TransferStatus::Queued), upload("u3", TransferStatus::Paused)], PersistUrgency::Now).unwrap();
    assert_eq!(a.revision(), 4);
    let snap_a = a.snapshot();
    assert_eq!(snap_a.uploads.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), vec!["u2", "u3"]);
    assert_eq!(snap_a.downloads.iter().map(|d| d.gid.as_str()).collect::<Vec<_>>(), vec!["d1"]);

    // B 通过 refresh_from_disk 感知最新状态。
    let refreshed = b.refresh_from_disk().unwrap().expect("b should observe newer revision");
    assert_eq!(refreshed.revision, 4);
    assert_eq!(b.revision(), 4);
    assert_eq!(b.snapshot().uploads.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), vec!["u2", "u3"]);
    // 没有更新时返回 None。
    assert!(b.refresh_from_disk().unwrap().is_none());
    // 有脏区时 refresh 不用磁盘覆盖内存。
    b.replace_uploads(vec![upload("local-dirty", TransferStatus::Queued)], PersistUrgency::Throttled).unwrap();
    assert!(b.has_pending());
    assert!(b.refresh_from_disk().unwrap().is_none());
    assert_eq!(b.snapshot().uploads[0].id, "local-dirty");
    drop(a);
    drop(b);
    cleanup(&dir);
}

#[test]
fn store_refuses_to_overwrite_newer_schema_on_disk() {
    let dir = temp_dir("future-write");
    let path = dir.join(QUEUE_FILE_NAME);
    let (store, _) = QueueStore::open(path.clone());
    let future = br#"{"schemaVersion":99,"revision":5,"updatedAt":1,"uploads":[],"downloads":[]}"#.to_vec();
    fs::write(&path, &future).unwrap();
    let err = store.replace_uploads(vec![upload("u1", TransferStatus::Queued)], PersistUrgency::Now).unwrap_err();
    assert!(err.starts_with("ERR_QUEUE_STORE:"), "err={err}");
    assert_eq!(fs::read(&path).unwrap(), future, "newer-version file must never be overwritten");
    assert!(store.has_pending(), "intent stays dirty for a later compatible retry");
    drop(store);
    cleanup(&dir);
}

#[test]
fn store_redacts_secrets_in_persisted_records_and_logs() {
    let dir = temp_dir("redact");
    let path = dir.join(QUEUE_FILE_NAME);
    let (store, _) = QueueStore::open(path.clone());

    let raw = "ERR_API:上传失败 url=https://upload.example.com/part?sign=SECRET_SIG&token=SECRET_TOKEN Authorization: Bearer SECRET_BEARER Cookie: sid=SECRET_COOKIE password=SECRET_PASS uploadUrl=https://x.example/y";
    let out = redact_sensitive(raw);
    for leaked in ["SECRET_SIG", "SECRET_TOKEN", "SECRET_BEARER", "SECRET_COOKIE", "SECRET_PASS", "https://"] {
        assert!(!out.contains(leaked), "leaked {leaked}: {out}");
    }
    assert!(out.contains("上传失败"), "plain error text kept: {out}");

    // 即便调用方把敏感错误写进存储，落盘值也会被脱敏；下载 URL 作为恢复必需字段原样保留但不进入日志。
    let mut u = upload("u1", TransferStatus::Failed);
    u.error = Some(redact_sensitive(raw));
    let mut d = download("g1", DownloadStatus::Error, false);
    d.error_message = Some(redact_sensitive("下载失败 https://cdn.example.com/f?sign=SECRET_DL Cookie: sid=SECRET_DLC"));
    d.url = "https://cdn.example.com/f?sign=SECRET_URL_MUST_STAY".into();
    store.replace_uploads(vec![u], PersistUrgency::Now).unwrap();
    store.replace_downloads(vec![d], PersistUrgency::Now).unwrap();
    let disk_text = fs::read_to_string(&path).unwrap();
    for leaked in ["SECRET_SIG", "SECRET_TOKEN", "SECRET_BEARER", "SECRET_COOKIE", "SECRET_PASS", "SECRET_DL"] {
        assert!(!disk_text.contains(leaked), "persisted queue leaked {leaked}");
    }
    assert!(disk_text.contains("SECRET_URL_MUST_STAY"), "download url must remain restorable");
    let log = fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(!log.contains("SECRET_"), "log must not contain secrets: {log}");
    assert!(!log.contains("https://cdn.example.com"), "log must not contain signed urls: {log}");
    drop(store);
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// 历史裁剪
// ---------------------------------------------------------------------------

#[test]
fn prune_keeps_unfinished_and_bounds_terminal_history() {
    let mk_u = |id: &str, status: TransferStatus, updated: i64| PersistedUpload {
        updated_at: updated,
        ..upload(id, status)
    };
    let mut uploads = vec![
        mk_u("q", TransferStatus::Queued, 1),
        mk_u("p", TransferStatus::Paused, 2),
        mk_u("c1", TransferStatus::Completed, 10),
        mk_u("c2", TransferStatus::Canceled, 30),
        mk_u("c3", TransferStatus::Failed, 20),
        mk_u("c4", TransferStatus::Completed, 40),
    ];
    prune_uploads(&mut uploads, 2);
    let ids: Vec<&str> = uploads.iter().map(|u| u.id.as_str()).collect();
    assert_eq!(ids, vec!["q", "p", "c2", "c4"], "active kept, newest 2 terminal kept, original order preserved");

    let mk_d = |gid: &str, status: DownloadStatus, updated: i64| PersistedDownload {
        updated_at: updated,
        ..download(gid, status, false)
    };
    let mut downloads = vec![
        mk_d("a", DownloadStatus::Active, 1),
        mk_d("w", DownloadStatus::Waiting, 2),
        mk_d("p", DownloadStatus::Paused, 3),
        mk_d("c1", DownloadStatus::Complete, 10),
        mk_d("e1", DownloadStatus::Error, 30),
        mk_d("c2", DownloadStatus::Complete, 20),
        mk_d("c3", DownloadStatus::Complete, 40),
    ];
    prune_downloads(&mut downloads, 2);
    let ids: Vec<&str> = downloads.iter().map(|d| d.gid.as_str()).collect();
    assert_eq!(ids, vec!["a", "w", "p", "e1", "c3"]);

    // 0 上限：只保留未完成项。
    let mut downloads2 = downloads.clone();
    prune_downloads(&mut downloads2, 0);
    assert_eq!(downloads2.iter().map(|d| d.gid.as_str()).collect::<Vec<_>>(), vec!["a", "w", "p"]);
    assert_eq!(DEFAULT_MAX_HISTORY, 200);
}

// ---------------------------------------------------------------------------
// 上传恢复映射 + UploadManager 交互
// ---------------------------------------------------------------------------

#[test]
fn upload_recovery_maps_every_status_safely() {
    let now = 9_999;
    let base = |status: TransferStatus, transferred: u64| {
        let mut u = upload("u", status);
        u.transferred_bytes = transferred;
        u.error = Some("ERR_API:旧错误".into());
        u.updated_at = 50;
        u
    };

    // Running → Queued，清零进度/speed/error，更新时间。
    let running = recover_upload_task(base(TransferStatus::Running, 4096), now);
    assert_eq!(running.status, TransferStatus::Queued);
    assert_eq!(running.transferred_bytes, 0);
    assert_eq!(running.speed_bps, 0);
    assert_eq!(running.error, None);
    assert_eq!(running.updated_at, now);
    assert_eq!(running.created_at, 100);
    assert_eq!(running.remote_path, "/docs/u.bin");
    assert_eq!(running.local_path, "C:/data/u.bin");

    // Queued → Queued（清零残留进度）。
    let queued = recover_upload_task(base(TransferStatus::Queued, 512), now);
    assert_eq!(queued.status, TransferStatus::Queued);
    assert_eq!(queued.transferred_bytes, 0);
    assert_eq!(queued.error, None);

    // Paused → 保持 Paused，同样清零瞬时进度（远端 session 已失效）。
    let paused = recover_upload_task(base(TransferStatus::Paused, 1024), now);
    assert_eq!(paused.status, TransferStatus::Paused);
    assert_eq!(paused.transferred_bytes, 0);
    assert_eq!(paused.speed_bps, 0);
    assert_eq!(paused.error, None);
    assert_eq!(paused.updated_at, now);

    // Completed → 保持 Completed，进度补满。
    let completed = recover_upload_task(base(TransferStatus::Completed, 400), now);
    assert_eq!(completed.status, TransferStatus::Completed);
    assert_eq!(completed.transferred_bytes, 1000);
    assert_eq!(completed.error, None);
    assert_eq!(completed.updated_at, 50, "terminal history keeps its timestamps");

    // Failed → 保持 Failed，保留脱敏后的错误。
    let mut failed_in = base(TransferStatus::Failed, 700);
    failed_in.error = Some("ERR_API:上传失败 https://x.example/p?sign=SECRET Cookie: sid=SECRET2".into());
    let failed = recover_upload_task(failed_in, now);
    assert_eq!(failed.status, TransferStatus::Failed);
    assert_eq!(failed.transferred_bytes, 0);
    let err = failed.error.unwrap_or_default();
    assert!(err.contains("上传失败"), "err={err}");
    assert!(!err.contains("SECRET"), "err={err}");
    assert!(!err.contains("https://"), "err={err}");

    // Canceled → 保持 Canceled，不复活，清掉陈旧错误。
    let canceled = recover_upload_task(base(TransferStatus::Canceled, 600), now);
    assert_eq!(canceled.status, TransferStatus::Canceled);
    assert_eq!(canceled.transferred_bytes, 0);
    assert_eq!(canceled.error, None);
    assert_eq!(canceled.updated_at, 50);

    // 有效性校验。
    let mut invalid = upload("u", TransferStatus::Queued);
    invalid.id = "  ".into();
    assert!(!is_valid_persisted_upload(&invalid));
    let mut invalid2 = upload("u", TransferStatus::Queued);
    invalid2.local_path = "".into();
    assert!(!is_valid_persisted_upload(&invalid2));
    let mut invalid3 = upload("u", TransferStatus::Queued);
    invalid3.remote_path = "".into();
    assert!(!is_valid_persisted_upload(&invalid3));
    assert!(is_valid_persisted_upload(&upload("u", TransferStatus::Queued)));
}

#[test]
fn upload_manager_persists_enqueue_pause_cancel_retry_and_restores() {
    let dir = temp_dir("upload-mgr");
    let inbox = dir.join("in");
    fs::create_dir_all(&inbox).unwrap();
    let a_path = inbox.join("a.bin");
    let b_path = inbox.join("b.bin");
    fs::write(&a_path, vec![1u8; 1024]).unwrap();
    fs::write(&b_path, vec![2u8; 2048]).unwrap();
    let a_str = a_path.to_string_lossy().to_string();
    let b_str = b_path.to_string_lossy().to_string();
    let queue_path = dir.join(QUEUE_FILE_NAME);

    let (store, report) = QueueStore::open(queue_path.clone());
    assert_eq!(report.status, QueueLoadStatus::Fresh);
    let mgr1 = UploadManager::new(test_client(), test_settings(&dir));
    mgr1.attach_queue_store(store.clone());
    let ids = mgr1.enqueue(vec![a_str.clone(), b_str.clone()], "/docs/子目录/".into()).unwrap();
    assert_eq!(ids.len(), 2);
    let (id_a, id_b) = (ids[0].clone(), ids[1].clone());

    // enqueue 立即落盘：文件、remote_path、状态。
    let snap = store.snapshot().uploads;
    assert_eq!(snap.len(), 2);
    assert_eq!(snap[0].id, id_a);
    assert_eq!(snap[0].name, "a.bin");
    assert_eq!(snap[0].local_path, a_str);
    assert_eq!(snap[0].remote_path, "/docs/子目录/a.bin");
    assert_eq!(snap[0].total_bytes, 1024);
    assert_eq!(snap[0].status, TransferStatus::Queued);
    assert_eq!(snap[1].remote_path, "/docs/子目录/b.bin");
    assert_eq!(snap[1].status, TransferStatus::Queued);

    // 暂停/取消立即落盘。
    mgr1.pause(&id_a).unwrap();
    mgr1.cancel(&id_b).unwrap();
    let snap = store.snapshot().uploads;
    assert_eq!(snap[0].status, TransferStatus::Paused);
    assert_eq!(snap[1].status, TransferStatus::Canceled);
    drop(mgr1);

    // 重新打开磁盘队列并恢复。
    let (store2, report2) = QueueStore::open(queue_path.clone());
    assert_eq!(report2.status, QueueLoadStatus::Loaded);
    let mgr2 = UploadManager::new(test_client(), test_settings(&dir));
    mgr2.attach_queue_store(store2.clone());
    assert_eq!(mgr2.restore_from_queue_store(), 2);
    let tasks = mgr2.list();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].id, id_a);
    assert_eq!(tasks[0].status, TransferStatus::Paused, "paused task stays paused after restart");
    assert_eq!(tasks[0].transferred_bytes, 0);
    assert_eq!(tasks[0].remote_path, "/docs/子目录/a.bin");
    assert_eq!(tasks[0].local_path, a_str);
    assert_eq!(tasks[1].id, id_b);
    assert_eq!(tasks[1].status, TransferStatus::Canceled, "canceled task must not be revived");
    assert_eq!(mgr2.restore_from_queue_store(), 0, "restore is idempotent");
    assert_eq!(mgr2.list().len(), 2);

    // 用户显式恢复暂停任务 → Queued 并落盘；用户显式重试已取消任务 → Queued（只有手动重试才复活）。
    mgr2.resume(&id_a).unwrap();
    mgr2.retry(&id_b).unwrap();
    let snap = store2.snapshot().uploads;
    assert_eq!(snap.iter().find(|u| u.id == id_a).unwrap().status, TransferStatus::Queued);
    assert_eq!(snap.iter().find(|u| u.id == id_b).unwrap().status, TransferStatus::Queued);
    assert_eq!(snap.iter().find(|u| u.id == id_b).unwrap().error, None);

    // clear_completed 只移除终态，并同步落盘。
    mgr2.pause(&id_a).unwrap();
    mgr2.cancel(&id_b).unwrap();
    assert_eq!(store2.snapshot().uploads.len(), 2);
    mgr2.clear_completed();
    // 只清终态：Paused 仍是非终态，必须保留并保持暂停语义。
    let left = mgr2.list();
    assert_eq!(left.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec![id_a.as_str()]);
    assert_eq!(left[0].status, TransferStatus::Paused);
    assert_eq!(store2.snapshot().uploads.iter().map(|u| u.id.as_str()).collect::<Vec<_>>(), vec![id_a.as_str()]);
    // 取消剩余任务后再清空：持久层也清空，重启不回来。
    mgr2.cancel(&id_a).unwrap();
    mgr2.clear_completed();
    assert!(mgr2.list().is_empty());
    assert!(store2.snapshot().uploads.is_empty(), "cleared history must not come back after restart");
    let (store3, _) = QueueStore::open(queue_path.clone());
    assert!(store3.snapshot().uploads.is_empty());
    drop(store);
    drop(store2);
    drop(store3);
    drop(mgr2);
    cleanup(&dir);
}

#[test]
fn upload_restore_resets_running_and_filters_invalid_records() {
    let dir = temp_dir("upload-restore");
    let queue_path = dir.join(QUEUE_FILE_NAME);
    let (store, _) = QueueStore::open(queue_path.clone());

    let mut run = upload("run", TransferStatus::Running);
    run.transferred_bytes = 4096;
    run.total_bytes = 8192;
    run.error = Some("ERR_API:https://secret.example/p?token=SECRET_LEAK".into());
    run.updated_at = 50;
    let mut queued = upload("queued", TransferStatus::Queued);
    queued.transferred_bytes = 512;
    let mut paused = upload("paused", TransferStatus::Paused);
    paused.transferred_bytes = 1024;
    let mut completed = upload("completed", TransferStatus::Completed);
    completed.total_bytes = 1000;
    completed.transferred_bytes = 400;
    let mut failed = upload("failed", TransferStatus::Failed);
    failed.transferred_bytes = 700;
    failed.error = Some("ERR_API:上传失败 https://x.example/p?sign=leak Cookie: sid=SECRET_LEAK2".into());
    let mut canceled = upload("canceled", TransferStatus::Canceled);
    canceled.transferred_bytes = 600;
    canceled.error = Some("stale".into());
    let mut invalid = upload("", TransferStatus::Queued);
    invalid.local_path = "C:/data/x.bin".into();
    let mut invalid2 = upload("nopath", TransferStatus::Queued);
    invalid2.local_path = "".into();

    store
        .replace_uploads(
            vec![run, queued, paused, completed, failed, canceled, invalid, invalid2],
            PersistUrgency::Now,
        )
        .unwrap();
    drop(store);

    let (store2, _) = QueueStore::open(queue_path.clone());
    let mgr = UploadManager::new(test_client(), test_settings(&dir));
    mgr.attach_queue_store(store2.clone());
    assert_eq!(mgr.restore_from_queue_store(), 6, "invalid records are skipped");
    let tasks = mgr.list();
    let order: Vec<&str> = tasks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(order, vec!["run", "queued", "paused", "completed", "failed", "canceled"]);

    let get = |id: &str| tasks.iter().find(|t| t.id == id).cloned().unwrap();
    let t_run = get("run");
    assert_eq!(t_run.status, TransferStatus::Queued, "Running must not survive a restart");
    assert_eq!(t_run.transferred_bytes, 0, "partial upload progress is reset, never claimed as done");
    assert_eq!(t_run.speed_bps, 0);
    assert_eq!(t_run.error, None);
    assert_eq!(t_run.total_bytes, 8192);
    assert!(t_run.updated_at >= 50);
    let t_q = get("queued");
    assert_eq!(t_q.status, TransferStatus::Queued);
    assert_eq!(t_q.transferred_bytes, 0);
    let t_p = get("paused");
    assert_eq!(t_p.status, TransferStatus::Paused);
    assert_eq!(t_p.transferred_bytes, 0);
    assert_eq!(t_p.error, None);
    let t_c = get("completed");
    assert_eq!(t_c.status, TransferStatus::Completed);
    assert_eq!(t_c.transferred_bytes, 1000);
    let t_f = get("failed");
    assert_eq!(t_f.status, TransferStatus::Failed);
    assert_eq!(t_f.transferred_bytes, 0);
    let f_err = t_f.error.clone().unwrap_or_default();
    assert!(f_err.contains("上传失败"), "f_err={f_err}");
    assert!(!f_err.contains("SECRET_LEAK2") && !f_err.contains("https://"), "f_err={f_err}");
    let t_x = get("canceled");
    assert_eq!(t_x.status, TransferStatus::Canceled);
    assert_eq!(t_x.transferred_bytes, 0);
    assert_eq!(t_x.error, None);

    // 归一化结果立即写回：Running→Queued 且进度清零，终态保持。
    let persisted = store2.snapshot().uploads;
    let p_run = persisted.iter().find(|u| u.id == "run").unwrap();
    assert_eq!(p_run.status, TransferStatus::Queued);
    assert_eq!(p_run.transferred_bytes, 0);
    assert_eq!(p_run.error, None);
    assert_eq!(persisted.iter().find(|u| u.id == "paused").unwrap().status, TransferStatus::Paused);
    assert_eq!(persisted.iter().find(|u| u.id == "completed").unwrap().status, TransferStatus::Completed);
    assert_eq!(persisted.iter().find(|u| u.id == "canceled").unwrap().status, TransferStatus::Canceled);
    assert!(!persisted.iter().any(|u| u.id.is_empty() || u.id == "nopath"));

    // 第二次重启（新的 Manager）仍保持同样语义：Queued 自动续传由调度器负责，Completed/Canceled 不复活。
    drop(mgr);
    let mgr_b = UploadManager::new(test_client(), test_settings(&dir));
    mgr_b.attach_queue_store(store2.clone());
    assert_eq!(mgr_b.restore_from_queue_store(), 6);
    let again = mgr_b.list();
    assert_eq!(again.iter().find(|t| t.id == "run").unwrap().status, TransferStatus::Queued);
    assert_eq!(again.iter().find(|t| t.id == "paused").unwrap().status, TransferStatus::Paused);
    assert_eq!(again.iter().find(|t| t.id == "canceled").unwrap().status, TransferStatus::Canceled);
    assert_eq!(again.iter().find(|t| t.id == "completed").unwrap().status, TransferStatus::Completed);
    drop(mgr_b);
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// 下载恢复映射 + Aria2Manager 元数据持久化（不启动 aria2）
// ---------------------------------------------------------------------------

#[test]
fn download_recovery_plan_maps_every_status() {
    let plan = |status: DownloadStatus, paused: bool| plan_download_recovery(&download("g", status, paused));
    assert_eq!(plan(DownloadStatus::Complete, false), DownloadRecoveryPlan::Archive { status: DownloadStatus::Complete });
    assert_eq!(plan(DownloadStatus::Error, false), DownloadRecoveryPlan::Archive { status: DownloadStatus::Error });
    assert_eq!(plan(DownloadStatus::Removed, false), DownloadRecoveryPlan::Drop);
    assert_eq!(plan(DownloadStatus::Paused, true), DownloadRecoveryPlan::Readd { paused: true });
    assert_eq!(plan(DownloadStatus::Paused, false), DownloadRecoveryPlan::Readd { paused: true }, "Paused status wins over stale flag");
    assert_eq!(plan(DownloadStatus::Active, false), DownloadRecoveryPlan::Readd { paused: false });
    assert_eq!(plan(DownloadStatus::Waiting, false), DownloadRecoveryPlan::Readd { paused: false });
    assert_eq!(plan(DownloadStatus::Active, true), DownloadRecoveryPlan::Readd { paused: true });
    assert_eq!(plan(DownloadStatus::Waiting, true), DownloadRecoveryPlan::Readd { paused: true });
}

fn dl_task(gid: &str, status: DownloadStatus, completed: u64, total: u64) -> DownloadTask {
    DownloadTask {
        gid: gid.into(),
        name: format!("{gid}.bin"),
        status,
        progress: if total > 0 { completed as f64 / total as f64 } else { 0.0 },
        total_bytes: total,
        completed_bytes: completed,
        speed_bps: 0,
        error_code: None,
        error_message: None,
        dir: "C:/dl".into(),
        out: format!("{gid}.bin"),
        source_kind: DownloadSourceKind::Url,
        remote_path: None,
        created_at: 100,
    }
}

#[test]
fn download_manager_persists_metadata_redacts_errors_and_prunes_history() {
    let dir = temp_dir("dl-meta");
    let store_path = dir.join("data").join(QUEUE_FILE_NAME);
    let options = QueueStoreOptions { min_progress_interval_ms: 0, lock_timeout_ms: 2000, max_history: 2 };
    let (store, _) = QueueStore::open_with_options(store_path, options);
    let mgr = Arc::new(Aria2Manager::new());
    mgr.attach_queue_store(store.clone());

    let cloud_item = FileItem {
        id: "f-1".into(),
        name: "movie.mkv".into(),
        size: 4096,
        is_dir: false,
        created: "c".into(),
        updated: "u".into(),
        thumb: "".into(),
        path: Some("/videos/movie.mkv".into()),
        md5: None,
        starred: false,
        starred_at: None,
        user_tags: Vec::new(),
    };
    let cloud_url = "https://yun.example.com/file?sign=SECRET_SIG&token=TOK".to_string();
    let mut metas = std::collections::HashMap::new();
    metas.insert(
        "g1".to_string(),
        DownloadMeta {
            source_kind: DownloadSourceKind::Url,
            remote_path: None,
            cloud_item: None,
            cloud_domain: None,
            url: "https://cdn.example.com/g1?sign=abc".into(),
            dir: "C:/dl".into(),
            out: "g1.bin".into(),
            created_at_ms: 1000,
            archive: None,
            account_key: String::new(),
        },
    );
    metas.insert(
        "g2".to_string(),
        DownloadMeta {
            source_kind: DownloadSourceKind::Cloud,
            remote_path: Some("/videos/movie.mkv".into()),
            cloud_item: Some(cloud_item.clone()),
            cloud_domain: Some("https://yun.example.com".into()),
            url: cloud_url.clone(),
            dir: "D:/downloads".into(),
            out: "movie.mkv".into(),
            created_at_ms: 2000,
            archive: None,
            account_key: String::new(),
        },
    );
    for (gid, created) in [("c1", 3000i64), ("c2", 5000), ("e1", 4000), ("r1", 6000)] {
        metas.insert(
            gid.to_string(),
            DownloadMeta {
                source_kind: DownloadSourceKind::Url,
                remote_path: None,
                cloud_item: None,
                cloud_domain: None,
                url: format!("https://cdn.example.com/{gid}?sign=abc"),
                dir: "C:/dl".into(),
                out: format!("{gid}.bin"),
                created_at_ms: created,
                archive: None,
                account_key: String::new(),
            },
        );
    }
    *mgr.metas.lock() = metas;

    let mut tasks = vec![
        dl_task("g1", DownloadStatus::Active, 100, 1000),
        dl_task("g2", DownloadStatus::Paused, 2048, 4096),
        dl_task("c1", DownloadStatus::Complete, 500, 500),
        dl_task("c2", DownloadStatus::Complete, 800, 800),
        dl_task("e1", DownloadStatus::Error, 300, 900),
        dl_task("r1", DownloadStatus::Removed, 0, 0),
    ];
    tasks[1].source_kind = DownloadSourceKind::Cloud;
    tasks[1].remote_path = Some("/videos/movie.mkv".into());
    tasks[1].dir = "D:/downloads".into();
    tasks[1].out = "movie.mkv".into();
    tasks[1].name = "movie.mkv".into();
    tasks[4].error_code = Some("1".into());
    tasks[4].error_message = Some(redact_sensitive(
        "下载失败 https://cdn.example.com/e1?sign=SECRET_DL Cookie: sid=SECRET_COOKIE",
    ));
    *mgr.tasks.lock() = tasks;

    // 历史裁剪：终态上限 2 → 保留 created_at 最新的 c2(5000) 与 e1(4000)；未完成的 g1/g2 全部保留；Removed 不落盘。
    let snap = mgr.persisted_downloads_snapshot();
    let gids: Vec<&str> = snap.iter().map(|d| d.gid.as_str()).collect();
    assert_eq!(gids, vec!["g1", "g2", "c2", "e1"], "unfinished kept, newest terminal kept (original order preserved), Removed dropped");

    let p_g1 = snap.iter().find(|d| d.gid == "g1").unwrap();
    assert_eq!(p_g1.source_kind, DownloadSourceKind::Url);
    assert_eq!(p_g1.url, "https://cdn.example.com/g1?sign=abc");
    assert_eq!(p_g1.dir, "C:/dl");
    assert_eq!(p_g1.out, "g1.bin");
    assert_eq!(p_g1.created_at, 1000, "business created_at from meta, not poll time");
    assert_eq!(p_g1.status, DownloadStatus::Active);
    assert!(!p_g1.paused);
    assert_eq!(p_g1.completed_bytes, 100);
    assert_eq!(p_g1.total_bytes, 1000);

    let p_g2 = snap.iter().find(|d| d.gid == "g2").unwrap();
    assert_eq!(p_g2.source_kind, DownloadSourceKind::Cloud);
    assert_eq!(p_g2.remote_path.as_deref(), Some("/videos/movie.mkv"));
    assert_eq!(p_g2.cloud_item.as_ref().map(|i| i.id.as_str()), Some("f-1"));
    assert_eq!(p_g2.cloud_domain.as_deref(), Some("https://yun.example.com"));
    assert_eq!(p_g2.url, cloud_url, "signed url is preserved for recovery");
    assert_eq!(p_g2.dir, "D:/downloads");
    assert_eq!(p_g2.out, "movie.mkv");
    assert_eq!(p_g2.status, DownloadStatus::Paused);
    assert!(p_g2.paused, "paused state is persisted");
    assert_eq!(p_g2.completed_bytes, 2048);

    let p_e1 = snap.iter().find(|d| d.gid == "e1").unwrap();
    assert_eq!(p_e1.status, DownloadStatus::Error);
    assert_eq!(p_e1.error_code.as_deref(), Some("1"));
    let em = p_e1.error_message.clone().unwrap_or_default();
    assert!(em.contains("下载失败"), "em={em}");
    assert!(!em.contains("SECRET_DL") && !em.contains("SECRET_COOKIE") && !em.contains("https://"), "em={em}");

    // 落盘并验证。
    assert!(mgr.persist_downloads(PersistUrgency::Now));
    let on_disk = store.snapshot().downloads;
    assert_eq!(on_disk.iter().map(|d| d.gid.as_str()).collect::<Vec<_>>(), vec!["g1", "g2", "c2", "e1"]);
    let raw = fs::read_to_string(store.path()).unwrap();
    assert!(!raw.contains("SECRET_DL") && !raw.contains("SECRET_COOKIE"), "persisted errors must be redacted");
    assert!(raw.contains("SECRET_SIG"), "signed url stays restorable");
    let log = fs::read_to_string(store.log_path()).unwrap_or_default();
    assert!(!log.contains("SECRET_"), "log must not leak: {log}");
    assert!(!log.contains("https://cdn.example.com"), "log must not contain urls: {log}");
    drop(mgr);
    cleanup(&dir);
}

// ---------------------------------------------------------------------------
// 真实 aria2：进程重启后按持久队列恢复（续传 / 保持暂停 / 不复活历史）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn shutdown_before_first_recovery_does_not_wipe_persisted_downloads() {
    let dir = temp_dir("dl-exit-guard");
    let store_path = dir.join(QUEUE_FILE_NAME);
    let (store, _) = QueueStore::open(store_path);
    let persisted = vec![download("g1", DownloadStatus::Active, false), download("g2", DownloadStatus::Paused, true)];
    assert!(store.replace_downloads(persisted.clone(), PersistUrgency::Now).unwrap());

    // 模拟：本次启动 aria2 尚未成功拉起（或仍在恢复前）就触发了退出钩子。
    let mgr = Arc::new(Aria2Manager::new());
    mgr.attach_queue_store(store.clone());
    assert!(!mgr.persist_downloads(PersistUrgency::Now), "empty, not-yet-recovered view must not be persisted");
    mgr.shutdown_clean().await;
    assert_eq!(store.snapshot().downloads, persisted, "active/paused downloads survive an exit before recovery");
    drop(mgr);
    cleanup(&dir);
}

struct SlowServer {
    base: String,
    served: Arc<AtomicU64>,
    handle: tokio::task::JoinHandle<()>,
}

async fn start_slow_http(payload: Vec<u8>) -> SlowServer {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = Arc::new(AtomicU64::new(0));
    let served_in = served.clone();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { break };
            let data = payload.clone();
            let served = served_in.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let mut read_total = 0usize;
                loop {
                    let n = match stream.read(&mut buf[read_total..]).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    read_total += n;
                    if buf[..read_total].windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                    if read_total >= 4090 {
                        return;
                    }
                }
                let req_text = String::from_utf8_lossy(&buf[..read_total]).to_lowercase();
                let is_slow = req_text.contains("/slow/");
                let mut start = 0usize;
                let mut end = data.len();
                let mut status_line = "HTTP/1.1 200 OK\r\n";
                if let Some(pos) = req_text.find("range: bytes=") {
                    let spec = &req_text[pos + 13..];
                    let spec = spec.split_whitespace().next().unwrap_or("");
                    if let Some((a, b)) = spec.split_once('-') {
                        if let Ok(s) = a.parse::<usize>() {
                            start = s.min(data.len());
                            if let Ok(e) = b.parse::<usize>() {
                                end = (e + 1).min(data.len());
                            }
                            if start > 0 || end < data.len() {
                                status_line = "HTTP/1.1 206 Partial Content\r\n";
                            }
                        }
                    }
                }
                let slice = if start <= end { &data[start..end] } else { &data[0..0] };
                let content_range = format!("Content-Range: bytes {}-{}/{}\r\n", start, end.saturating_sub(1), data.len());
                let header = format!(
                    "{status_line}Content-Length: {}\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\n{content_range}Connection: close\r\n\r\n",
                    slice.len()
                );
                if stream.write_all(header.as_bytes()).await.is_err() {
                    return;
                }
                if is_slow {
                    for chunk in slice.chunks(16 * 1024) {
                        if stream.write_all(chunk).await.is_err() {
                            return;
                        }
                        served.fetch_add(chunk.len() as u64, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    let _ = stream.shutdown().await;
                } else {
                    if stream.write_all(slice).await.is_ok() {
                        served.fetch_add(slice.len() as u64, Ordering::SeqCst);
                    }
                    let _ = stream.shutdown().await;
                }
            });
        }
    });
    SlowServer { base: format!("http://127.0.0.1:{}", addr.port()), served, handle }
}

fn tasks_with_out(tasks: &[DownloadTask], out: &str) -> Vec<DownloadTask> {
    tasks.iter().filter(|t| t.out == out).cloned().collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn aria2_restart_restores_downloads_from_persisted_queue() {
    let dir = temp_dir("aria2-restart");
    let payload: Vec<u8> = (0..768 * 1024).map(|i| ((i * 31 + 7) % 251) as u8).collect();
    let server = start_slow_http(payload.clone()).await;
    let dl_dir = dir.join("downloads");
    fs::create_dir_all(&dl_dir).unwrap();
    let store_path = dir.join("data").join(QUEUE_FILE_NAME);
    let options = QueueStoreOptions { min_progress_interval_ms: 100, lock_timeout_ms: 3000, max_history: 50 };
    let (store, _) = QueueStore::open_with_options(store_path.clone(), options);
    let settings = TransferSettings {
        download_concurrency: 3,
        upload_concurrency: 1,
        default_download_dir: dl_dir.to_string_lossy().to_string(),
        max_upload_bps: 0,
        max_download_bps: 0,
        notify_on_complete: false,
    };
    let dl = settings.default_download_dir.clone();

    // ---------- 第一次启动 ----------
    let mgr1 = Arc::new(Aria2Manager::new());
    mgr1.attach_queue_store(store.clone());
    mgr1.start(&settings).await.expect("start aria2 #1");

    // 1) 快速任务：下载完成 → 终态历史。
    let gid_done = mgr1
        .add_download(&format!("{}/fast/done.bin", server.base), &dl, "done.bin", DownloadSourceKind::Url, None, None, None, 1000)
        .await
        .expect("add fast download");
    // 2) 慢速直链任务：稍后暂停。
    let gid_paused = mgr1
        .add_download(&format!("{}/slow/a.bin", server.base), &dl, "a.bin", DownloadSourceKind::Url, None, None, None, 2000)
        .await
        .expect("add slow download a");
    // 3) 云盘来源的慢速任务：带云盘条目/远端路径/域，稍后暂停。
    let cloud_item = FileItem {
        id: "cloud-1".into(),
        name: "c.bin".into(),
        size: payload.len() as u64,
        is_dir: false,
        created: "".into(),
        updated: "".into(),
        thumb: "".into(),
        path: Some("/videos/c.bin".into()),
        md5: None,
        starred: false,
        starred_at: None,
        user_tags: Vec::new(),
    };
    let gid_cloud = mgr1
        .add_download(
            &format!("{}/slow/c.bin", server.base),
            &dl,
            "c.bin",
            DownloadSourceKind::Cloud,
            Some("/videos/c.bin".into()),
            Some(cloud_item.clone()),
            Some("https://yun.example.com".into()),
            3000,
        )
        .await
        .expect("add slow download c");

    let mut done_complete = false;
    for _ in 0..150 {
        mgr1.refresh_now().await;
        if mgr1.cached_task(&gid_done).map(|t| t.status == DownloadStatus::Complete).unwrap_or(false) {
            done_complete = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(done_complete, "fast download should complete before restart");

    // 等两个慢任务都拿到一部分数据（并让 aria2 有机会把已完成分片刷入 .aria2 控制文件）。
    for _ in 0..200 {
        if server.served.load(Ordering::SeqCst) >= 384 * 1024 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(server.served.load(Ordering::SeqCst) >= 384 * 1024, "slow downloads should have made progress");
    mgr1.refresh_now().await;
    assert!(
        mgr1.cached_task(&gid_paused).map(|t| matches!(t.status, DownloadStatus::Active | DownloadStatus::Waiting)).unwrap_or(false),
        "slow task a should still be running before pause"
    );

    mgr1.pause_gid(&gid_paused).await.expect("pause a");
    mgr1.pause_gid(&gid_cloud).await.expect("pause c");
    mgr1.refresh_now().await;
    assert_eq!(mgr1.cached_task(&gid_paused).unwrap().status, DownloadStatus::Paused);
    assert_eq!(mgr1.cached_task(&gid_cloud).unwrap().status, DownloadStatus::Paused);
    mgr1.shutdown_clean().await;
    // 等测试 HTTP 服务端把旧进程遗留的在途连接收尾，再取基线，避免把旧连接的缓冲写入误算成重启后的下载。
    tokio::time::sleep(Duration::from_millis(400)).await;

    let served_before = server.served.load(Ordering::SeqCst);
    let snap1 = store.snapshot().downloads;
    assert_eq!(snap1.len(), 3, "persisted entries: {:?}", snap1.iter().map(|d| d.out.clone()).collect::<Vec<_>>());
    let p_done = snap1.iter().find(|d| d.out == "done.bin").expect("done persisted");
    assert_eq!(p_done.gid, gid_done);
    assert_eq!(p_done.status, DownloadStatus::Complete);
    assert_eq!(p_done.total_bytes, payload.len() as u64);
    let p_a = snap1.iter().find(|d| d.out == "a.bin").expect("a persisted");
    assert_eq!(p_a.gid, gid_paused);
    assert_eq!(p_a.status, DownloadStatus::Paused);
    assert!(p_a.paused);
    assert_eq!(p_a.url, format!("{}/slow/a.bin", server.base));
    assert_eq!(p_a.dir, dl);
    assert_eq!(p_a.out, "a.bin");
    assert_eq!(p_a.source_kind, DownloadSourceKind::Url);
    assert!(p_a.completed_bytes > 0, "partial progress recorded");
    let p_c = snap1.iter().find(|d| d.out == "c.bin").expect("c persisted");
    assert_eq!(p_c.gid, gid_cloud);
    assert_eq!(p_c.status, DownloadStatus::Paused);
    assert!(p_c.paused);
    assert_eq!(p_c.source_kind, DownloadSourceKind::Cloud);
    assert_eq!(p_c.remote_path.as_deref(), Some("/videos/c.bin"));
    assert_eq!(p_c.cloud_item.as_ref().map(|i| i.id.as_str()), Some("cloud-1"));
    assert_eq!(p_c.cloud_domain.as_deref(), Some("https://yun.example.com"));
    assert_eq!(p_c.url, format!("{}/slow/c.bin", server.base));

    // ---------- 第二次启动：aria2 新进程，旧 GID 全部失效 ----------
    let mgr2 = Arc::new(Aria2Manager::new());
    mgr2.attach_queue_store(store.clone());
    mgr2.start(&settings).await.expect("start aria2 #2");
    tokio::time::sleep(Duration::from_millis(300)).await;
    mgr2.refresh_now().await;
    let tasks2 = mgr2.tasks.lock().clone();

    // 已完成历史：保留展示、不重新 addUri。
    let done_tasks = tasks_with_out(&tasks2, "done.bin");
    assert_eq!(done_tasks.len(), 1, "done.bin should appear exactly once: {done_tasks:?}");
    assert_eq!(done_tasks[0].gid, gid_done);
    assert_eq!(done_tasks[0].status, DownloadStatus::Complete);
    assert_eq!(done_tasks[0].completed_bytes, payload.len() as u64);
    let rpc2 = mgr2.rpc().await.expect("aria2 #2 rpc");
    assert!(
        rpc2.call("aria2.tellStatus", vec![serde_json::json!(gid_done)]).await.is_err(),
        "completed history must not be re-added into aria2"
    );

    // 暂停的直链任务：新 GID、仍暂停、out/dir/url 保留。
    let a_tasks = tasks_with_out(&tasks2, "a.bin");
    assert_eq!(a_tasks.len(), 1, "a.bin should appear exactly once (no duplicate re-add): {a_tasks:?}");
    let a2 = a_tasks[0].clone();
    assert_ne!(a2.gid, gid_paused, "old aria2 GID must be replaced by the new generation");
    assert_eq!(a2.status, DownloadStatus::Paused, "paused state survives restart");
    assert_eq!(a2.source_kind, DownloadSourceKind::Url);
    assert_eq!(a2.dir, dl);
    assert_eq!(a2.out, "a.bin");
    let keys = serde_json::json!(["status", "dir", "files", "options", "completedLength", "totalLength", "connections"]);
    let st_a = rpc2
        .call("aria2.tellStatus", vec![serde_json::json!(a2.gid), keys.clone()])
        .await
        .expect("new gid exists in aria2");
    assert_eq!(st_a["status"].as_str(), Some("paused"), "aria2 confirms paused state: {st_a}");
    assert_eq!(st_a["dir"].as_str(), Some(dl.as_str()));
    assert_eq!(st_a["files"][0]["path"].as_str().map(|p| p.ends_with("a.bin")), Some(true));
    let meta_a = mgr2.meta_of(&a2.gid).expect("meta for recovered a");
    assert_eq!(meta_a.url, format!("{}/slow/a.bin", server.base));
    assert_eq!(meta_a.dir, dl);
    assert_eq!(meta_a.out, "a.bin");
    assert_eq!(meta_a.created_at_ms, 2000);

    // 云盘来源任务（无已登录客户端）：回退到持久化 URL，保留云盘元数据与暂停态。
    let c_tasks = tasks_with_out(&tasks2, "c.bin");
    assert_eq!(c_tasks.len(), 1, "c.bin should appear exactly once: {c_tasks:?}");
    let c2 = c_tasks[0].clone();
    assert_ne!(c2.gid, gid_cloud);
    assert_eq!(c2.status, DownloadStatus::Paused);
    assert_eq!(c2.source_kind, DownloadSourceKind::Cloud);
    assert_eq!(c2.remote_path.as_deref(), Some("/videos/c.bin"));
    assert_eq!(c2.dir, dl);
    let meta_c = mgr2.meta_of(&c2.gid).expect("meta for recovered c");
    assert_eq!(meta_c.cloud_item.as_ref().map(|i| i.id.as_str()), Some("cloud-1"));
    assert_eq!(meta_c.cloud_domain.as_deref(), Some("https://yun.example.com"));
    assert_eq!(meta_c.remote_path.as_deref(), Some("/videos/c.bin"));
    assert_eq!(meta_c.url, format!("{}/slow/c.bin", server.base));
    assert_eq!(meta_c.out, "c.bin");
    let st_c = rpc2
        .call("aria2.tellStatus", vec![serde_json::json!(c2.gid), keys.clone()])
        .await
        .expect("new gid c exists");
    assert_eq!(st_c["status"].as_str(), Some("paused"));

    // 恢复后的持久队列已用新 GID 重写；暂停任务在重启后不会偷偷下载。
    let snap2 = store.snapshot().downloads;
    assert!(snap2.iter().any(|d| d.out == "a.bin" && d.gid == a2.gid && d.status == DownloadStatus::Paused));
    assert!(snap2.iter().any(|d| d.out == "c.bin" && d.gid == c2.gid && d.status == DownloadStatus::Paused && d.paused));
    assert!(!snap2.iter().any(|d| d.gid == gid_paused || d.gid == gid_cloud), "stale gids must be replaced");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        server.served.load(Ordering::SeqCst),
        served_before,
        "paused tasks must not fetch data after restart"
    );

    // 暂停期间 aria2 已把已完成的控制文件信息落盘：重启恢复后这些 .aria2 文件仍在，是续传的依据。
    let ctl_a = dl_dir.join("a.bin.aria2");
    let ctl_c = dl_dir.join("c.bin.aria2");
    assert!(ctl_a.is_file(), "aria2 control file for a.bin should exist after pausing: {}", ctl_a.display());
    assert!(ctl_c.is_file(), "aria2 control file for c.bin should exist after pausing: {}", ctl_c.display());
    let partial_a = fs::metadata(dl_dir.join("a.bin")).map(|m| m.len()).unwrap_or(0);
    assert!(partial_a > 0, "partial file should exist on disk before resume");

    // 恢复 a.bin：从已有进度续传完成，字节一致，且服务端没有重发整份文件。
    mgr2.resume_gid(&a2.gid).await.expect("resume recovered a");
    let mut a_complete = false;
    for _ in 0..200 {
        mgr2.refresh_now().await;
        if mgr2.cached_task(&a2.gid).map(|t| t.status == DownloadStatus::Complete).unwrap_or(false) {
            a_complete = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(a_complete, "resumed download a should complete");
    assert_eq!(fs::read(dl_dir.join("a.bin")).expect("a.bin written"), payload, "resumed file bytes must match the source");
    let served_after = server.served.load(Ordering::SeqCst);
    let refetched = served_after - served_before;
    // 若从零重下，服务端需再发整份 payload；续传时 aria2 只补发控制文件记录之后的部分（进程被杀时未刷盘的在途分片会重下）。
    assert!(
        refetched <= payload.len() as u64 - 16 * 1024,
        "expected aria2 to continue from persisted control data instead of restarting: served_before={served_before}, served_after={served_after}, refetched={refetched}, payload={}",
        payload.len()
    );
    let completed_after_resume = mgr2.cached_task(&a2.gid).map(|t| t.completed_bytes).unwrap_or(0);
    assert_eq!(completed_after_resume, payload.len() as u64);

    // 恢复 c.bin 并完成。
    mgr2.resume_gid(&c2.gid).await.expect("resume recovered c");
    let mut c_complete = false;
    for _ in 0..200 {
        mgr2.refresh_now().await;
        if mgr2.cached_task(&c2.gid).map(|t| t.status == DownloadStatus::Complete).unwrap_or(false) {
            c_complete = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(c_complete, "resumed download c should complete");
    assert_eq!(fs::read(dl_dir.join("c.bin")).expect("c.bin written"), payload);
    let served_after_c = server.served.load(Ordering::SeqCst);
    let refetched_c = served_after_c - served_after;
    assert!(
        refetched_c <= payload.len() as u64 - 16 * 1024,
        "expected cloud-fallback download c to resume from its persisted control file: refetched_c={refetched_c}, payload={}",
        payload.len()
    );

    let tasks2 = mgr2.tasks.lock().clone();
    assert_eq!(tasks_with_out(&tasks2, "done.bin")[0].status, DownloadStatus::Complete);
    assert_eq!(tasks_with_out(&tasks2, "a.bin")[0].status, DownloadStatus::Complete);
    assert_eq!(tasks_with_out(&tasks2, "c.bin")[0].status, DownloadStatus::Complete);
    assert_eq!(tasks2.len(), 3, "no duplicate tasks: {tasks2:?}");

    // 用户移除已完成的 a.bin：从队列与持久层消失，之后不得复活。
    mgr2.remove_gid(&a2.gid).await.expect("remove a");
    let snap3 = store.snapshot().downloads;
    assert!(!snap3.iter().any(|d| d.out == "a.bin"), "removed task must be dropped from the persisted queue");
    assert!(snap3.iter().any(|d| d.out == "done.bin" && d.status == DownloadStatus::Complete));
    assert!(snap3.iter().any(|d| d.out == "c.bin" && d.status == DownloadStatus::Complete));
    mgr2.shutdown_clean().await;

    // ---------- 第三次启动：历史保持完成、已移除任务不复活 ----------
    let mgr3 = Arc::new(Aria2Manager::new());
    mgr3.attach_queue_store(store.clone());
    mgr3.start(&settings).await.expect("start aria2 #3");
    tokio::time::sleep(Duration::from_millis(300)).await;
    mgr3.refresh_now().await;
    let tasks3 = mgr3.tasks.lock().clone();
    assert!(!tasks3.iter().any(|t| t.out == "a.bin"), "removed task must not be resurrected: {tasks3:?}");
    let done3 = tasks_with_out(&tasks3, "done.bin");
    assert_eq!(done3.len(), 1);
    assert_eq!(done3[0].gid, gid_done);
    assert_eq!(done3[0].status, DownloadStatus::Complete);
    let c3 = tasks_with_out(&tasks3, "c.bin");
    assert_eq!(c3.len(), 1);
    assert_eq!(c3[0].gid, c2.gid);
    assert_eq!(c3[0].status, DownloadStatus::Complete);
    assert_eq!(tasks3.len(), 2, "only completed history remains: {tasks3:?}");
    let rpc3 = mgr3.rpc().await.expect("aria2 #3 rpc");
    for old_gid in [gid_done.clone(), a2.gid.clone(), c2.gid.clone()] {
        assert!(
            rpc3.call("aria2.tellStatus", vec![serde_json::json!(old_gid)]).await.is_err(),
            "history/removed gid {old_gid} must not be re-added to aria2"
        );
    }
    mgr3.shutdown_clean().await;

    drop(store);
    server.handle.abort();
    cleanup(&dir);
}
