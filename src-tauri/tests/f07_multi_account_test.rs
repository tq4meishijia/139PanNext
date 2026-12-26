//! F07 多账号管理与切换的集成测试（全部使用临时目录 / 合成账号，不接触真实用户数据与网络）。
//!
//! 覆盖：
//! - 每账号独立 DPAPI 密文文件 + 非敏感索引；密文与索引均不含明文授权/完整手机号；
//! - 旧版单账号 credential.bin 首次启动自动迁移、保留旧登录态、重启后仍生效；
//! - 并发保存多个账号不丢账号、不产生重复索引；
//! - 切换账号重建客户端：dir_cache / quota_cache / hosts / route_url / quota_url 全部复位，会话字段与域覆盖跟随账号；
//! - 活动/暂停/失败待清理的上传与下载阻止切换、阻止移除当前账号，错误为 ERR_ACCOUNT_TASKS_ACTIVE；
//! - 队列记录带 account_key；异账号的暂停下载/失败上传不能复用当前账号凭据继续或重试；
//! - 移除非当前账号不影响当前；移除当前账号回退到其他已保存账号，无其他账号时回退到未登录；
//! - 登出只清除当前账号，其他已保存账号保留并可再次切换恢复。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use pannext_lib::accounts::{
    self, account_key_for, AccountCredential, AccountOverrides, ACCOUNTS_DIR_NAME, ACCOUNT_INDEX_FILENAME,
};
use pannext_lib::aria2::DownloadMeta;
use pannext_lib::credential::{credential_path_in, save_credential_to, StoredCredential};
use pannext_lib::features::queue_store::{PersistedDownload, PersistedUpload};
use pannext_lib::protocol::client::{CmccClient, HttpClients, SessionData};
use pannext_lib::protocol::{QUOTA_URL, ROUTE_URL};
use pannext_lib::state::AppState;
use pannext_lib::types::{DownloadSourceKind, DownloadStatus, DownloadTask, Quota, TransferStatus};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let unique = format!("pannext-f07-{}-{}-{}", tag, std::process::id(), DIR_SEQ.fetch_add(1, Ordering::SeqCst));
    let dir = std::env::temp_dir().join(&unique);
    match fs::create_dir_all(&dir) {
        Ok(()) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            // 受限环境下系统临时目录可能不可写：退回测试工作目录（仍为 pannext-f07- 前缀，cleanup 会清理）。
            let fallback = std::env::current_dir().unwrap().join(unique);
            fs::create_dir_all(&fallback).expect("create fallback temp dir");
            fallback
        }
        Err(e) => panic!("create temp dir: {e}"),
    }
}

fn remove_tree(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                remove_tree(&p);
            } else if let Ok(meta) = fs::metadata(&p) {
                let mut perms = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                perms.set_readonly(false);
                let _ = fs::set_permissions(&p, perms);
            }
        }
    }
    let _ = fs::remove_dir_all(dir);
}

fn cleanup(dir: &Path) {
    // 仅允许删除本测试创建的 pannext-f07-* 顶层目录（递归内部的 accounts 等子目录不受此前缀限制）。
    let name = dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    assert!(name.starts_with("pannext-f07-"), "refuse to delete non-test dir {}", dir.display());
    remove_tree(dir);
}

fn cred(account: &str, token: &str) -> AccountCredential {
    AccountCredential {
        authorization: format!("Basic {token}"),
        mail_cookies: format!("cookies-{token}"),
        user_domain_id: format!("ud-{token}"),
        account: account.to_string(),
        domain_type: "personal_new".to_string(),
        cloud_id: format!("cloud-{token}"),
        link_id: format!("link-{token}"),
        client_type: "pc".to_string(),
        provider_root: format!("/root-{token}"),
    }
}

fn client_for(c: &AccountCredential) -> CmccClient {
    CmccClient::new(
        SessionData {
            authorization: c.authorization.clone(),
            account: c.account.clone(),
            user_domain_id: c.user_domain_id.clone(),
            mail_cookies: c.mail_cookies.clone(),
            domain_type: c.domain_type.clone(),
            cloud_id: c.cloud_id.clone(),
            client_type: c.client_type.clone(),
            link_id: c.link_id.clone(),
            provider_root: c.provider_root.clone(),
            username: c.account.clone(),
            ..SessionData::default()
        },
        Arc::new(HttpClients::new()),
    )
}

fn put_account(state: &AppState, c: &AccountCredential) {
    state.install_client(client_for(c)).expect("install account");
}

fn download_task(gid: &str, status: DownloadStatus) -> DownloadTask {
    DownloadTask {
        gid: gid.to_string(),
        name: "a.bin".to_string(),
        status,
        progress: 0.0,
        total_bytes: 100,
        completed_bytes: 10,
        speed_bps: 0,
        error_code: None,
        error_message: None,
        dir: "C:/tmp".to_string(),
        out: "a.bin".to_string(),
        source_kind: DownloadSourceKind::Cloud,
        remote_path: Some("/dir/a.bin".to_string()),
        created_at: 1,
    }
}

fn download_meta(key: &str) -> DownloadMeta {
    DownloadMeta {
        source_kind: DownloadSourceKind::Cloud,
        remote_path: Some("/dir/a.bin".to_string()),
        cloud_item: None,
        cloud_domain: Some("personal_new".to_string()),
        url: "https://download.invalid/a.bin?sign=x".to_string(),
        dir: "C:/tmp".to_string(),
        out: "a.bin".to_string(),
        created_at_ms: 1,
        archive: None,
        account_key: key.to_string(),
    }
}

fn settings_json(dir: &Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap()
}

#[test]
fn accounts_store_roundtrip_encrypts_and_never_writes_plaintext_secrets() {
    let dir = temp_dir("store");
    let a = cred("13800138000", "tokA-9f8e7d6c5b4a");
    let b = cred("13900139000", "tokB-1a2b3c4d5e6f");
    let c = cred("user@example.com", "tokC-deadbeefcafe");

    let ka = accounts::store_account(&dir, &a, true).unwrap();
    let kb = accounts::store_account(&dir, &b, true).unwrap();
    let kc = accounts::store_account(&dir, &c, true).unwrap();
    assert_eq!(ka, account_key_for(" 13800138000 "), "key 必须由规范化账号稳定派生");
    assert_ne!(ka, kb);
    assert_eq!(accounts::current_account_key(&dir).unwrap().as_deref(), Some(kc.as_str()));

    // 每个账号一个独立文件 + 一个非敏感索引。
    let adir = dir.join(ACCOUNTS_DIR_NAME);
    for k in [&ka, &kb, &kc] {
        assert!(adir.join(format!("{k}.bin")).is_file(), "missing credential file for {k}");
        let raw = fs::read(adir.join(format!("{k}.bin"))).unwrap();
        assert!(!raw.is_empty());
        #[cfg(windows)]
        {
            assert!(!raw.windows(3).any(|w| w == b"tok"), "DPAPI 密文中不应出现明文 token 片段");
            assert!(!raw.windows(6).any(|w| w == b"138001"), "DPAPI 密文中不应出现完整账号");
        }
    }
    let index_raw = fs::read_to_string(adir.join(ACCOUNT_INDEX_FILENAME)).unwrap();
    let index_json: serde_json::Value = serde_json::from_str(&index_raw).unwrap();
    for secret in ["tokA", "tokB", "tokC", "cookies-", "13800138000", "13900139000", "user@example.com"] {
        assert!(!index_raw.contains(secret), "索引不得包含敏感信息: {secret}");
    }
    assert!(index_json.get("accounts").is_some());

    // 读取各账号：互不串扰，字段完整。
    for (k, orig) in [(&ka, &a), (&kb, &b), (&kc, &c)] {
        let loaded = accounts::load_account(&dir, k).unwrap().expect("account must exist");
        assert_eq!(loaded.effective_account(), orig.effective_account());
        assert_eq!(loaded.authorization, orig.authorization);
        assert_eq!(loaded.mail_cookies, orig.mail_cookies);
        assert_eq!(loaded.user_domain_id, orig.user_domain_id);
        assert_eq!(loaded.domain_type, orig.domain_type);
        assert_eq!(loaded.cloud_id, orig.cloud_id);
        assert_eq!(loaded.link_id, orig.link_id);
        assert_eq!(loaded.client_type, orig.client_type);
        assert_eq!(loaded.provider_root, orig.provider_root);
    }

    // 列表只暴露脱敏摘要：当前账号优先，其余按最近使用倒序。
    let listed = accounts::list_accounts(&dir).unwrap();
    assert_eq!(listed.len(), 3);
    assert_eq!(listed[0].key, kc);
    assert!(listed[0].is_current);
    assert_eq!(listed[0].masked, "us***@example.com");
    assert_eq!(listed.iter().filter(|e| e.is_current).count(), 1);
    let kb_entry = listed.iter().find(|e| e.key == kb).unwrap();
    assert_eq!(kb_entry.masked, "139****9000");
    assert!(kb_entry.has_mail_cookies);
    let summary = serde_json::to_string(&listed).unwrap();
    assert!(!summary.contains("tokA") && !summary.contains("tokB") && !summary.contains("13800138000"));

    // 非法 key 一律拒绝（路径穿越 / 非十六进制 / 长度不符）。
    for bad in ["../credential", "acct_../../x", "acct_0123456789abcdef0", "acct_0123456789ABCDEF", "acct_0123456789abcde", "credential.bin", ""] {
        assert!(accounts::load_account(&dir, bad).is_err(), "bad key accepted: {bad}");
    }
    assert!(accounts::delete_account(&dir, "../x").is_err());

    // 删除非当前账号不影响当前；再插入同账号会更新而不是重复。
    accounts::delete_account(&dir, &ka).unwrap();
    assert!(!adir.join(format!("{ka}.bin")).exists());
    assert_eq!(accounts::current_account_key(&dir).unwrap().as_deref(), Some(kc.as_str()));
    accounts::store_account(&dir, &cred("13800138000", "tokA-newer"), false).unwrap();
    let listed2 = accounts::list_accounts(&dir).unwrap();
    assert_eq!(listed2.len(), 3);
    let a_reloaded = accounts::load_account(&dir, &ka).unwrap().unwrap();
    assert_eq!(a_reloaded.authorization, "Basic tokA-newer");
    cleanup(&dir);
}

#[test]
fn legacy_single_account_credential_is_migrated_once_and_survives_restart() {
    let dir = temp_dir("legacy");
    // 模拟旧版本：只有全局 credential.bin，没有 accounts/。
    let legacy = StoredCredential {
        authorization: "Basic legacy-token-77aa".to_string(),
        mail_cookies: "legacy-cookies".to_string(),
        user_domain_id: "legacy-ud".to_string(),
        account: "13800138000".to_string(),
    };
    save_credential_to(&dir, &legacy).unwrap();
    assert!(credential_path_in(&dir).is_file());
    assert!(!dir.join(ACCOUNTS_DIR_NAME).exists());

    let state = AppState::init(dir.clone());
    let st = state.status();
    assert!(st.logged_in, "旧单账号登录态必须无缝保留");
    assert_eq!(st.account, "13800138000");
    assert_eq!(st.account_masked, "138****8000");
    let expected_key = account_key_for("13800138000");
    assert_eq!(st.current_account_key.as_deref(), Some(expected_key.as_str()));
    assert_eq!(st.accounts.len(), 1);
    assert_eq!(st.accounts[0].key, expected_key);
    assert_eq!(st.accounts[0].masked, "138****8000");
    assert!(st.accounts[0].is_current);
    assert_eq!(st.client_type, "web");
    // 内存会话迁移正确。
    {
        let c = state.client();
        let d = c.data.read();
        assert_eq!(d.authorization, legacy.authorization);
        assert_eq!(d.mail_cookies, legacy.mail_cookies);
        assert_eq!(d.user_domain_id, legacy.user_domain_id);
        assert_eq!(d.account, "13800138000");
    }
    // 旧文件被替换为 accounts/<key>.bin；旧路径不再存在，重启不会重复迁移。
    assert!(!credential_path_in(&dir).exists(), "legacy credential.bin should be removed after successful migration");
    assert!(dir.join(ACCOUNTS_DIR_NAME).join(format!("{expected_key}.bin")).is_file());

    // 模拟重启：current 持久化在索引里，仍能恢复同一账号。
    drop(state);
    let state2 = AppState::init(dir.clone());
    let st2 = state2.status();
    assert!(st2.logged_in);
    assert_eq!(st2.account, "13800138000");
    assert_eq!(st2.current_account_key.as_deref(), Some(expected_key.as_str()));
    assert_eq!(state2.client().data.read().authorization, "Basic legacy-token-77aa");
    assert_eq!(st2.accounts.len(), 1);
    cleanup(&dir);
}

#[test]
fn legacy_credential_keeps_existing_accounts_and_corrupt_legacy_is_not_deleted() {
    // 已有新格式账号时，旧凭据作为额外账号导入，不覆盖已有 current。
    let dir = temp_dir("legacy-extra");
    let b = cred("13900139000", "tokB-existing");
    let kb = accounts::store_account(&dir, &b, true).unwrap();
    save_credential_to(
        &dir,
        &StoredCredential {
            authorization: "Basic legacy-token-A".to_string(),
            mail_cookies: String::new(),
            user_domain_id: String::new(),
            account: "13800138000".to_string(),
        },
    )
    .unwrap();
    let state = AppState::init(dir.clone());
    let st = state.status();
    assert_eq!(st.current_account_key.as_deref(), Some(kb.as_str()));
    assert_eq!(st.account, "13900139000");
    assert_eq!(st.accounts.len(), 2);
    assert!(st.accounts.iter().any(|a| a.key == account_key_for("13800138000") && !a.is_current));
    assert!(!credential_path_in(&dir).exists());
    drop(state);

    // 损坏的旧 credential.bin：不迁移、不删除原文件，应用以未登录状态启动而不是崩溃。
    let dir2 = temp_dir("legacy-corrupt");
    fs::write(credential_path_in(&dir2), b"not-a-valid-dpapi-blob").unwrap();
    let state2 = AppState::init(dir2.clone());
    assert!(!state2.status().logged_in);
    assert!(state2.status().accounts.is_empty());
    assert!(credential_path_in(&dir2).is_file(), "corrupt legacy file must be kept for manual recovery");
    cleanup(&dir);
    cleanup(&dir2);
}

#[test]
fn concurrent_saves_do_not_lose_accounts_or_corrupt_index() {
    let dir = temp_dir("concurrent");
    let mut handles = Vec::new();
    for i in 0..8 {
        let d = dir.clone();
        handles.push(std::thread::spawn(move || {
            let c = cred(&format!("138001380{:02}", i), &format!("tok-concurrent-{i}"));
            accounts::store_account(&d, &c, i == 0).unwrap()
        }));
    }
    let mut keys: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 8, "8 个不同账号必须全部保留");

    // 并发更新同一账号的不同字段：不得产生重复条目，读取结果必须是某次完整写入。
    let mut upd = Vec::new();
    for i in 0..8 {
        let d = dir.clone();
        let k = account_key_for("13800138000");
        upd.push(std::thread::spawn(move || {
            let c = cred("13800138000", &format!("tok-round2-{i}"));
            accounts::update_account(&d, &c).unwrap();
            k
        }));
    }
    for h in upd {
        h.join().unwrap();
    }
    let listed = accounts::list_accounts(&dir).unwrap();
    assert_eq!(listed.len(), 8);
    let entry_key = account_key_for("13800138000");
    assert_eq!(listed.iter().filter(|e| e.key == entry_key).count(), 1, "同一账号不得重复入索引");
    let loaded = accounts::load_account(&dir, &entry_key).unwrap().unwrap();
    assert!(loaded.authorization.starts_with("Basic tok-round2-"), "final value should be one complete update: {}", loaded.authorization);
    // 其他账号未受影响。
    let stored_zero = accounts::load_account(&dir, &account_key_for("13800138000")).unwrap();
    assert!(stored_zero.is_some());
    let other = accounts::list_accounts(&dir).unwrap();
    for e in &other {
        let c = accounts::load_account(&dir, &e.key).unwrap();
        assert!(c.is_some(), "index entry {} must have a readable credential file", e.key);
    }
    cleanup(&dir);
}

#[test]
fn switch_account_rebuilds_client_and_clears_previous_account_caches() {
    let dir = temp_dir("switch");
    let state = AppState::init(dir.clone());
    let a = cred("13800138000", "tokA-switch");
    let b = cred("13900139000", "tokB-switch");
    put_account(&state, &a);
    let ka = state.current_account_key().unwrap();

    // 在 A 账号上制造各种缓存/路由残留。
    {
        let c = state.client();
        {
            let mut d = c.data.write();
            d.dir_cache.insert("/".to_string(), (1, Vec::new()));
            d.quota_cache = Some(Quota { total: 100, free: 10, used: 90 });
            d.personal_host = "a-host.example".to_string();
            d.family_host = "a-family.example".to_string();
            d.group_host = "a-group.example".to_string();
        }
        *c.route_url.write() = "https://stale-a-route.example".to_string();
        *c.quota_url.write() = "https://stale-a-quota.example".to_string();
    }

    // 登录/新增 B 账号（同一路径也验证：候选客户端不会把 A 的路由缓存带给 B）。
    let b_client = client_for(&b);
    *b_client.route_url.write() = "https://stale-a-route.example".to_string();
    *b_client.quota_url.write() = "https://stale-a-quota.example".to_string();
    state.install_client(b_client).unwrap();
    let kb = state.current_account_key().unwrap();
    assert_ne!(ka, kb);
    {
        let c = state.client();
        assert_eq!(c.account(), "13900139000");
        assert_eq!(c.route_url.read().as_str(), ROUTE_URL);
        assert_eq!(c.quota_url.read().as_str(), QUOTA_URL);
        let d = c.data.read();
        assert!(d.dir_cache.is_empty());
        assert!(d.quota_cache.is_none());
        assert!(d.personal_host.is_empty());
    }

    // B 账号上也写入缓存，然后切回 A。
    {
        let c = state.client();
        let mut d = c.data.write();
        d.dir_cache.insert("/x".to_string(), (2, Vec::new()));
        d.quota_cache = Some(Quota { total: 5, free: 1, used: 4 });
        d.personal_host = "b-host.example".to_string();
    }
    *state.client().route_url.write() = "https://stale-b-route.example".to_string();
    *state.client().quota_url.write() = "https://stale-b-quota.example".to_string();

    let st = state.switch_account(&ka).expect("switch back to A");
    assert!(st.logged_in);
    assert_eq!(st.account, "13800138000");
    assert_eq!(st.account_masked, "138****8000");
    assert_eq!(st.current_account_key.as_deref(), Some(ka.as_str()));
    assert_eq!(st.domain_type, "personal_new");
    assert_eq!(st.cloud_id, "cloud-tokA-switch");
    assert!(st.has_mail_cookies);
    assert_eq!(st.accounts.len(), 2);
    assert_eq!(st.accounts.iter().filter(|e| e.is_current).count(), 1);
    assert!(st.accounts.iter().any(|e| e.key == ka && e.is_current));
    assert!(st.accounts.iter().any(|e| e.key == kb && !e.is_current));

    {
        let c = state.client();
        let d = c.data.read();
        assert_eq!(d.authorization, "Basic tokA-switch");
        assert_eq!(d.account, "13800138000");
        assert_eq!(d.user_domain_id, "ud-tokA-switch");
        assert_eq!(d.mail_cookies, "cookies-tokA-switch");
        assert_eq!(d.domain_type, "personal_new");
        assert_eq!(d.cloud_id, "cloud-tokA-switch");
        assert_eq!(d.client_type, "pc");
        assert_eq!(d.link_id, "link-tokA-switch");
        assert_eq!(d.provider_root, "/root-tokA-switch");
        assert!(d.dir_cache.is_empty(), "目录缓存必须清空");
        assert!(d.quota_cache.is_none(), "额度缓存必须清空");
        assert!(d.personal_host.is_empty() && d.family_host.is_empty() && d.group_host.is_empty());
        assert!(d.share_session.is_none());
        assert_eq!(c.route_url.read().as_str(), ROUTE_URL, "路由缓存必须复位");
        assert_eq!(c.quota_url.read().as_str(), QUOTA_URL, "额度地址必须复位");
        assert_eq!(c.domain_type(), "personal_new");
    }
    // 设置也跟随切回 A 的覆盖。
    let sj = settings_json(&dir);
    assert_eq!(sj["last_account"], "13800138000");
    // settings.json 的历史键名：域类型序列化为 "type"（见 settings.rs 的 rename）。
    assert_eq!(sj["type"], "personal_new");
    assert_eq!(sj["cloud_id"], "cloud-tokA-switch");
    assert_eq!(sj["link_id"], "link-tokA-switch");
    assert_eq!(sj["client_type"], "pc");
    assert_eq!(sj["provider_root"], "/root-tokA-switch");

    // 幂等：切到当前账号直接返回，不报错也不改变会话。
    let again = state.switch_account(&ka).unwrap();
    assert_eq!(again.current_account_key.as_deref(), Some(ka.as_str()));
    // 不存在/非法 key 明确报错，当前账号不变。
    let e1 = state.switch_account(&account_key_for("13700137000")).unwrap_err();
    assert!(e1.starts_with("ERR_ACCOUNT_NOT_FOUND:"), "{e1}");
    let e2 = state.switch_account("../evil").unwrap_err();
    assert!(e2.starts_with("ERR_ACCOUNT_KEY:"), "{e2}");
    assert_eq!(state.current_account_key().as_deref(), Some(ka.as_str()));
    cleanup(&dir);
}

#[test]
fn pending_paused_and_failed_uploads_block_switching() {
    let dir = temp_dir("upload-guard");
    let state = AppState::init(dir.clone());
    let a = cred("13800138000", "tokA-upload");
    let b = cred("13900139000", "tokB-upload");
    put_account(&state, &a);
    put_account(&state, &b);
    let kb = state.current_account_key().unwrap();
    // 回到 A 账号。
    let ka = account_key_for("13800138000");
    state.switch_account(&ka).unwrap();

    // 造一个真实本地文件并异步入队（不启动 scheduler，因此任务停留在 Queued）。
    let local = dir.join("upload-sample.txt");
    fs::write(&local, b"hello f07").unwrap();
    let ids = state.uploads.enqueue(vec![local.to_string_lossy().to_string()], "/docs".into()).unwrap();
    assert_eq!(ids.len(), 1);
    let tid = ids[0].clone();
    let task = state.uploads.get_task(&tid).unwrap();
    assert_eq!(task.status, TransferStatus::Queued);
    // 队列记录带当前账号 key（内存 + 持久化快照）。
    let snapshot = state.queue_store.snapshot().uploads;
    let rec = snapshot.iter().find(|u| u.id == tid).expect("persisted upload record");
    assert_eq!(rec.account_key, ka, "任务记录必须带 account_key");

    // Queued：拒绝切换，错误可操作，当前客户端与会话保持不变。
    let err = state.switch_account(&kb).unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_TASKS_ACTIVE:"), "{err}");
    assert!(err.contains("上传"), "{err}");
    assert!(err.contains("清空"), "error should tell the user how to proceed: {err}");
    assert_eq!(state.current_account_key().as_deref(), Some(ka.as_str()));
    assert_eq!(state.client().data.read().authorization, "Basic tokA-upload");
    assert_eq!(accounts::current_account_key(&dir).unwrap().as_deref(), Some(ka.as_str()));

    // Paused：仍拒绝（已暂停任务也需用户明确处置）。
    state.uploads.pause(&tid).unwrap();
    assert_eq!(state.uploads.get_task(&tid).unwrap().status, TransferStatus::Paused);
    let err = state.switch_account(&kb).unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_TASKS_ACTIVE:"), "{err}");
    assert!(err.contains("已暂停") || err.contains("未完成的上传"), "{err}");
    assert_eq!(state.current_account_key().as_deref(), Some(ka.as_str()));

    // Canceled（待清理）：保守策略下仍阻止，直到用户清空记录。
    state.uploads.cancel(&tid).unwrap();
    assert_eq!(state.uploads.get_task(&tid).unwrap().status, TransferStatus::Canceled);
    let err = state.switch_account(&kb).unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_TASKS_ACTIVE:"), "{err}");
    assert_eq!(state.current_account_key().as_deref(), Some(ka.as_str()));

    // 只有在记录被清空后才能切换。
    state.uploads.clear_completed();
    state.switch_account(&kb).expect("switch must succeed after queue records are cleared");
    assert_eq!(state.client().data.read().authorization, "Basic tokB-upload");
    cleanup(&dir);
}

#[test]
fn paused_or_waiting_downloads_block_switching_and_foreign_tasks_reject_resume() {
    let dir = temp_dir("download-guard");
    let state = AppState::init(dir.clone());
    let a = cred("13800138000", "tokA-dl");
    let b = cred("13900139000", "tokB-dl");
    put_account(&state, &a);
    let ka = state.current_account_key().unwrap();
    put_account(&state, &b);
    let kb = state.current_account_key().unwrap();
    state.switch_account(&ka).unwrap();

    // A 账号上有一个已暂停的下载（内存任务 + 元数据打上 A 的 account_key）。
    state.aria2.tasks.lock().push(download_task("g-paused", DownloadStatus::Paused));
    state.aria2.metas.lock().insert("g-paused".to_string(), download_meta(&ka));
    let err = state.switch_account(&kb).unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_TASKS_ACTIVE:"), "{err}");
    assert!(err.contains("下载"), "{err}");
    assert_eq!(state.current_account_key().as_deref(), Some(ka.as_str()));

    // Waiting / Active 同样阻止。
    for status in [DownloadStatus::Waiting, DownloadStatus::Active] {
        state.aria2.tasks.lock()[0].status = status;
        let err = state.switch_account(&kb).unwrap_err();
        assert!(err.starts_with("ERR_ACCOUNT_TASKS_ACTIVE:"), "status {status:?}: {err}");
    }
    assert_eq!(state.current_account_key().as_deref(), Some(ka.as_str()));

    // 任务结束（Complete）后允许切换；但 A 的失败下载记录仍在队列里。
    {
        let mut tasks = state.aria2.tasks.lock();
        tasks[0].status = DownloadStatus::Complete;
        tasks.push(download_task("g-error", DownloadStatus::Error));
    }
    state.aria2.metas.lock().insert("g-error".to_string(), download_meta(&ka));
    let st = state.switch_account(&kb).expect("completed downloads must not block switch");
    assert_eq!(st.current_account_key.as_deref(), Some(kb.as_str()));
    assert_eq!(state.client().data.read().authorization, "Basic tokB-dl");

    // 现在当前是 B：属于 A 的失败下载不能用 B 的凭据重试/恢复。
    let err = state.ensure_download_account("g-error").unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_MISMATCH:"), "{err}");
    // 属于 B（或无 key 的遗留任务）的不受限制。
    state.aria2.metas.lock().insert("g-b".to_string(), download_meta(&kb));
    assert!(state.ensure_download_account("g-b").is_ok());
    state.aria2.metas.lock().insert("g-legacy".to_string(), download_meta(""));
    assert!(state.ensure_download_account("g-legacy").is_ok());
    // 切回 A 后，A 的下载恢复可继续，B 的被拒绝。
    state.switch_account(&ka).unwrap();
    assert!(state.ensure_download_account("g-error").is_ok());
    let err = state.ensure_download_account("g-b").unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_MISMATCH:"), "{err}");
    cleanup(&dir);
}

#[test]
fn uploading_retry_and_scheduler_boundary_respects_account_ownership() {
    let dir = temp_dir("upload-retry");
    let state = AppState::init(dir.clone());
    let a = cred("13800138000", "tokA-retry");
    put_account(&state, &a);
    let ka = state.current_account_key().unwrap();
    let kb = account_key_for("13900139000");
    let local = dir.join("retry-sample.txt");
    fs::write(&local, b"retry").unwrap();
    let ids = state.uploads.enqueue(vec![local.to_string_lossy().to_string()], "/docs".into()).unwrap();
    let tid = ids[0].clone();
    // 上传失败被取消（Canceled 可重试）。
    state.uploads.cancel(&tid).unwrap();
    assert_eq!(state.uploads.get_task(&tid).unwrap().status, TransferStatus::Canceled);
    // 另有账号 B 登录（经正式 install 路径）也必须被活动任务守卫拒绝：不能把 A 的未清理队列甩给 B。
    let err = state.install_client(client_for(&cred("13900139000", "tokB-retry"))).unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_TASKS_ACTIVE:"), "{err}");
    assert_eq!(state.current_account_key().as_deref(), Some(ka.as_str()));
    // 防御纵深：即使上传管理器已按 B 账号运行（例如未来按账号恢复/并发通道），B 的重试也必须被拒绝。
    state.uploads.set_account_key(kb.clone());
    let err = state.uploads.retry(&tid).unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_MISMATCH:"), "{err}");
    let task = state.uploads.get_task(&tid).unwrap();
    assert_eq!(task.status, TransferStatus::Canceled, "被拒绝的重试不得把任务改回 Queued");
    // 恢复 A 为当前账号后，同一记录归属匹配，可以重试（任务回到 Queued）。
    state.uploads.set_account_key(ka.clone());
    state.uploads.retry(&tid).expect("owner account may retry");
    assert_eq!(state.uploads.get_task(&tid).unwrap().status, TransferStatus::Queued);
    // 清空已完成/失败/取消记录后任务列表为空。
    state.uploads.cancel(&tid).unwrap();
    state.uploads.clear_completed();
    assert!(state.uploads.list().is_empty(), "finished upload records should be clearable");
    cleanup(&dir);
}

#[test]
fn remove_account_semantics_fallback_logout_and_active_task_guard() {
    let dir = temp_dir("remove");
    let state = AppState::init(dir.clone());
    let a = cred("13800138000", "tokA-remove");
    let b = cred("13900139000", "tokB-remove");
    let c = cred("13700137000", "tokC-remove");
    put_account(&state, &a);
    let ka = state.current_account_key().unwrap();
    put_account(&state, &b);
    let kb = state.current_account_key().unwrap();
    put_account(&state, &c);
    let kc = state.current_account_key().unwrap();

    // 非法 key / 不存在 key。
    assert!(state.remove_account("../x").unwrap_err().starts_with("ERR_ACCOUNT_KEY:"));
    assert!(state.remove_account(&account_key_for("13600136000")).unwrap_err().starts_with("ERR_ACCOUNT_NOT_FOUND:"));

    // 移除非当前账号 A：当前 C 与原会话完全不受影响。
    let st = state.remove_account(&ka).unwrap();
    assert_eq!(st.current_account_key.as_deref(), Some(kc.as_str()));
    assert_eq!(st.account, "13700137000");
    assert_eq!(state.client().data.read().authorization, "Basic tokC-remove");
    assert_eq!(st.accounts.len(), 2);
    assert!(!dir.join(ACCOUNTS_DIR_NAME).join(format!("{ka}.bin")).exists());

    // 当前账号 C 有活动下载时，拒绝移除当前账号。
    state.aria2.tasks.lock().push(download_task("g-remove-guard", DownloadStatus::Paused));
    let err = state.remove_account(&kc).unwrap_err();
    assert!(err.starts_with("ERR_ACCOUNT_TASKS_ACTIVE:"), "{err}");
    assert!(err.contains("移除当前账号"), "{err}");
    assert_eq!(state.current_account_key().as_deref(), Some(kc.as_str()));
    assert!(dir.join(ACCOUNTS_DIR_NAME).join(format!("{kc}.bin")).is_file(), "rejected removal must not delete credential");
    // 非当前账号 B 仍可被移除（不触碰当前 C 的任务）。
    state.remove_account(&kb).unwrap();
    assert_eq!(state.status().accounts.len(), 1);

    // 结束任务后移除当前账号 C → 无其他账号可回退 → 未登录、凭据删除、设置 lastAccount 清空。
    state.aria2.tasks.lock()[0].status = DownloadStatus::Complete;
    let st = state.remove_account(&kc).unwrap();
    assert!(!st.logged_in);
    assert_eq!(st.account, "");
    assert!(st.current_account_key.is_none());
    assert!(st.accounts.is_empty());
    assert!(!state.client().is_logged_in());
    assert!(state.client().data.read().authorization.is_empty());
    assert!(!dir.join(ACCOUNTS_DIR_NAME).join(format!("{kc}.bin")).exists());
    assert_eq!(settings_json(&dir)["last_account"], "");

    // 回退路径：A、B 两个已保存账号，当前 B，移除 B 应回退到最近使用的 A（无需重新登录）。
    let dir2 = temp_dir("remove-fallback");
    let state2 = AppState::init(dir2.clone());
    put_account(&state2, &a);
    put_account(&state2, &b);
    let kb2 = state2.current_account_key().unwrap();
    let ka2 = account_key_for("13800138000");
    let st = state2.remove_account(&kb2).unwrap();
    assert!(st.logged_in, "fallback to remaining saved account");
    assert_eq!(st.current_account_key.as_deref(), Some(ka2.as_str()));
    assert_eq!(st.account, "13800138000");
    assert_eq!(st.account_masked, "138****8000");
    assert_eq!(state2.client().data.read().authorization, "Basic tokA-remove");
    assert_eq!(st.accounts.len(), 1);
    assert!(st.accounts[0].is_current);
    assert!(!dir2.join(ACCOUNTS_DIR_NAME).join(format!("{kb2}.bin")).exists());
    assert_eq!(settings_json(&dir2)["last_account"], "13800138000");
    cleanup(&dir);
    cleanup(&dir2);
}

#[test]
fn logout_only_removes_current_account_and_other_saved_accounts_remain_switchable() {
    let dir = temp_dir("logout");
    let state = AppState::init(dir.clone());
    let a = cred("13800138000", "tokA-logout");
    let b = cred("13900139000", "tokB-logout");
    put_account(&state, &a);
    let ka = state.current_account_key().unwrap();
    put_account(&state, &b);
    let kb = state.current_account_key().unwrap();

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(state.logout_all()).expect("logout current account");

    let st = state.status();
    assert!(!st.logged_in, "logout must leave no active session");
    assert!(st.current_account_key.is_none());
    assert_eq!(st.accounts.len(), 1, "other saved accounts must survive logout");
    assert_eq!(st.accounts[0].key, ka);
    assert!(!st.accounts[0].is_current);
    assert_eq!(st.accounts[0].masked, "138****8000");
    assert!(!dir.join(ACCOUNTS_DIR_NAME).join(format!("{kb}.bin")).exists(), "current account credential removed");
    assert!(dir.join(ACCOUNTS_DIR_NAME).join(format!("{ka}.bin")).is_file(), "other account credential kept");
    assert!(state.client().data.read().authorization.is_empty());
    assert!(accounts::current_account_key(&dir).unwrap().is_none());

    // 其他已保存账号可直接切换恢复（凭据仍可用，无需重新扫码）。
    let st = state.switch_account(&ka).expect("switch to retained account");
    assert!(st.logged_in);
    assert_eq!(st.account, "13800138000");
    assert_eq!(state.client().data.read().authorization, "Basic tokA-logout");
    assert!(st.accounts[0].is_current);
    cleanup(&dir);
}

#[test]
fn persisted_queue_records_carry_account_key_and_old_records_default_to_empty() {
    // 旧版本 JSON 没有 accountKey → 反序列化为空串（由运行时按当前账号补齐）。
    let mut up = PersistedUpload {
        id: "u1".to_string(),
        kind: "upload".to_string(),
        name: "a.txt".to_string(),
        local_path: "C:/tmp/a.txt".to_string(),
        remote_path: "/docs/a.txt".to_string(),
        total_bytes: 10,
        transferred_bytes: 0,
        status: TransferStatus::Completed,
        error: None,
        created_at: 1,
        updated_at: 2,
        account_key: "acct_0123456789abcdef".to_string(),
    };
    let mut v = serde_json::to_value(&up).unwrap();
    assert_eq!(v["accountKey"], "acct_0123456789abcdef");
    v.as_object_mut().unwrap().remove("accountKey");
    up = serde_json::from_value(v).unwrap();
    assert!(up.account_key.is_empty(), "legacy upload JSON must default account_key to empty");

    let mut dl = PersistedDownload::default();
    dl.account_key = "acct_0123456789abcdef".to_string();
    let mut v = serde_json::to_value(&dl).unwrap();
    assert_eq!(v["accountKey"], "acct_0123456789abcdef");
    v.as_object_mut().unwrap().remove("accountKey");
    dl = serde_json::from_value(v).unwrap();
    assert!(dl.account_key.is_empty(), "legacy download JSON must default account_key to empty");

    // 账号覆盖默认值规范化：空的 client_type/domain_type 回落到 web/personal_new。
    let n = AccountOverrides::default().normalized();
    assert_eq!(n.domain_type, "personal_new");
    assert_eq!(n.client_type, "web");
}
