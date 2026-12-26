//! F07 多账号凭据存储。
//!
//! 布局（位于 app_data_dir 下，全部可注入临时目录用于测试）：
//! - `accounts/index.json`：非敏感索引（稳定 account_key、脱敏标识、时间戳、当前账号 key）；
//! - `accounts/<account_key>.bin`：每个账号一个文件，内容为 DPAPI 加密的 JSON
//!   （授权、mail cookies、user_domain_id、账号标识以及该账号的域/会话覆盖）；
//! - `accounts/.lock`：跨进程互斥锁文件（进程内另有全局线程锁）。
//!
//! 旧的单账号 `credential.bin` 不在这里直接删除，而由 [`migrate_legacy_credential`]
//! 在持有存储锁的前提下导入并安全移除。任何明文授权/token 都不会写入索引或日志。

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use crate::credential::StoredCredential;
use crate::protocol::sign::auth_account;
use crate::state::mask_account;

pub const ACCOUNTS_DIR_NAME: &str = "accounts";
pub const ACCOUNT_INDEX_FILENAME: &str = "index.json";
pub const ACCOUNT_KEY_PREFIX: &str = "acct_";
/// `acct_` + 16 位小写十六进制。
pub const ACCOUNT_KEY_HEX_LEN: usize = 16;
const LOCK_FILENAME: &str = ".lock";
const LOCK_STALE_MS: u64 = 15_000;
const LOCK_TIMEOUT_MS: u64 = 5_000;

/// 进程内串行化账号存储的所有读改写（跨目录也只允许一个临界区，避免测试并发下抖动）。
static STORE_THREAD_GUARD: Mutex<()> = Mutex::new(());

/// 单个账号的完整凭据 + 会话覆盖。仅以 DPAPI 密文落盘。
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountCredential {
    pub authorization: String,
    pub mail_cookies: String,
    pub user_domain_id: String,
    pub account: String,
    // —— 该账号的会话/设置覆盖（切换时写回全局 PersistedSettings 与 CmccClient）——
    pub domain_type: String,
    pub cloud_id: String,
    pub link_id: String,
    pub client_type: String,
    pub provider_root: String,
}

impl AccountCredential {
    /// 由旧版单账号凭据构建，并附带当前会话的域覆盖。
    pub fn from_stored(old: &StoredCredential, overrides: &AccountOverrides) -> Self {
        Self {
            authorization: old.authorization.clone(),
            mail_cookies: old.mail_cookies.clone(),
            user_domain_id: old.user_domain_id.clone(),
            account: old.account.clone(),
            domain_type: overrides.domain_type.clone(),
            cloud_id: overrides.cloud_id.clone(),
            link_id: overrides.link_id.clone(),
            client_type: overrides.client_type.clone(),
            provider_root: overrides.provider_root.clone(),
        }
    }

    /// 有效账号标识：优先显式 account，其次从授权推导；去空白。
    pub fn effective_account(&self) -> String {
        let a = self.account.trim();
        if !a.is_empty() {
            return a.to_string();
        }
        let from_auth = auth_account(&self.authorization);
        let from_auth = from_auth.trim();
        if !from_auth.is_empty() {
            return from_auth.to_string();
        }
        String::new()
    }

    pub fn has_authorization(&self) -> bool {
        !self.authorization.trim().is_empty()
    }

    /// 脱敏后的展示标识（永不展示完整手机号/邮箱/授权）。
    pub fn masked(&self) -> String {
        mask_account(&self.effective_account())
    }

    pub fn overrides(&self) -> AccountOverrides {
        AccountOverrides {
            domain_type: self.domain_type.clone(),
            cloud_id: self.cloud_id.clone(),
            link_id: self.link_id.clone(),
            client_type: self.client_type.clone(),
            provider_root: self.provider_root.clone(),
        }
    }

    pub fn clear_secrets(&mut self) {
        self.authorization.zeroize();
        self.mail_cookies.zeroize();
        self.authorization.clear();
        self.mail_cookies.clear();
    }
}

/// 账号级会话覆盖（域类型 / 云盘 ID / 链接 ID / 客户端类型 / provider root）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountOverrides {
    pub domain_type: String,
    pub cloud_id: String,
    pub link_id: String,
    pub client_type: String,
    pub provider_root: String,
}

impl AccountOverrides {
    pub fn normalized(mut self) -> Self {
        if self.domain_type.trim().is_empty() {
            self.domain_type = "personal_new".into();
        }
        if self.client_type.trim().is_empty() {
            self.client_type = "web".into();
        }
        self
    }
}

/// 索引中单个账号的非敏感条目。
#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountIndexEntry {
    pub key: String,
    pub masked: String,
    pub has_mail_cookies: bool,
    pub updated_at_ms: i64,
    pub last_used_at_ms: i64,
}

/// `accounts/index.json` 的结构（不含任何凭据）。
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountIndex {
    pub version: u32,
    pub current: Option<String>,
    pub accounts: Vec<AccountIndexEntry>,
}

impl AccountIndex {
    fn entry(&self, key: &str) -> Option<&AccountIndexEntry> {
        self.accounts.iter().find(|e| e.key == key)
    }
}

/// 返回给前端的账号摘要（仅脱敏信息）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub key: String,
    pub masked: String,
    pub has_mail_cookies: bool,
    pub updated_at_ms: i64,
    pub last_used_at_ms: i64,
    pub is_current: bool,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn accounts_dir_in(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(ACCOUNTS_DIR_NAME)
}

pub fn index_path_in(app_data_dir: &Path) -> PathBuf {
    accounts_dir_in(app_data_dir).join(ACCOUNT_INDEX_FILENAME)
}

/// 规范化账号标识后推导稳定本地 key：`acct_` + sha256(normalized)[..16]。
/// 同一账号（忽略首尾空白与大小写）总是得到同一个 key；key 不含手机号/邮箱明文。
pub fn account_key_for(account: &str) -> String {
    let normalized = account.trim().to_lowercase();
    let digest = Sha256::digest(normalized.as_bytes());
    let hex = hex::encode(digest);
    format!("{ACCOUNT_KEY_PREFIX}{}", &hex[..ACCOUNT_KEY_HEX_LEN])
}

/// 校验 key 形态，防止从命令参数传入路径穿越（key 允许被前端原样回传）。
pub fn validate_account_key(key: &str) -> Result<(), String> {
    let Some(rest) = key.strip_prefix(ACCOUNT_KEY_PREFIX) else {
        return Err("ERR_ACCOUNT_KEY:无效的账号标识".into());
    };
    if rest.len() != ACCOUNT_KEY_HEX_LEN
        || !rest.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("ERR_ACCOUNT_KEY:无效的账号标识".into());
    }
    Ok(())
}

fn account_file_path(app_data_dir: &Path, key: &str) -> Result<PathBuf, String> {
    validate_account_key(key)?;
    Ok(accounts_dir_in(app_data_dir).join(format!("{key}.bin")))
}

struct StoreLock {
    path: PathBuf,
    _thread_guard: parking_lot::MutexGuard<'static, ()>,
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// 进程内线程锁 + 跨进程锁文件；超过 LOCK_TIMEOUT_MS 返回 ERR_ACCOUNT_BUSY，不无限阻塞。
fn lock_store(app_data_dir: &Path) -> Result<StoreLock, String> {
    let dir = accounts_dir_in(app_data_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("ERR_ACCOUNT_STORE:创建账号存储目录失败：{e}"))?;
    let thread_guard = STORE_THREAD_GUARD.lock();
    let path = dir.join(LOCK_FILENAME);
    let deadline = Instant::now() + Duration::from_millis(LOCK_TIMEOUT_MS);
    loop {
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                let _ = write!(f, "{}", std::process::id());
                return Ok(StoreLock { path, _thread_guard: thread_guard });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                // 清理明显陈旧的锁（持锁进程崩溃遗留）；正常临界区只做几次毫秒级文件操作。
                let stale = std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .map(|d| d.as_millis() as u64 > LOCK_STALE_MS)
                    .unwrap_or(false);
                if stale {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                if Instant::now() >= deadline {
                    return Err("ERR_ACCOUNT_BUSY:账号存储正被其他操作占用，请稍后重试".into());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("ERR_ACCOUNT_BUSY:锁定账号存储失败：{e}")),
        }
    }
}

fn read_index_raw(app_data_dir: &Path) -> Result<AccountIndex, String> {
    let path = index_path_in(app_data_dir);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AccountIndex { version: 1, current: None, accounts: Vec::new() });
        }
        Err(e) => return Err(format!("ERR_ACCOUNT_STORE:读取账号索引失败：{e}")),
    };
    match serde_json::from_slice::<AccountIndex>(&bytes) {
        Ok(mut idx) => {
            if idx.version == 0 {
                idx.version = 1;
            }
            Ok(idx)
        }
        Err(_) => Err("ERR_ACCOUNT_INDEX_CORRUPT:账号索引损坏".into()),
    }
}

fn write_index(app_data_dir: &Path, idx: &AccountIndex) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(idx).map_err(|e| format!("ERR_ACCOUNT_STORE:序列化账号索引失败：{e}"))?;
    crate::credential::atomic_write_bytes(&index_path_in(app_data_dir), &bytes)
}

/// 读取索引；不存在返回空索引。索引损坏时把它改名隔离，并仅从可解密的账号文件
/// 重建索引（`current` 无法从文件恢复，会安全退回未登录态，用户可手动切换）。
fn load_index_locked(app_data_dir: &Path) -> Result<AccountIndex, String> {
    match read_index_raw(app_data_dir) {
        Ok(idx) => Ok(idx),
        Err(e) if e.starts_with("ERR_ACCOUNT_INDEX_CORRUPT") => {
            let path = index_path_in(app_data_dir);
            let backup = path.with_extension(format!("corrupt-{}.json", now_ms()));
            let _ = std::fs::rename(&path, &backup);
            let mut idx = AccountIndex { version: 1, current: None, accounts: Vec::new() };
            if let Ok(entries) = std::fs::read_dir(accounts_dir_in(app_data_dir)) {
                for ent in entries.flatten() {
                    let name = ent.file_name().to_string_lossy().to_string();
                    let Some(key) = name.strip_suffix(".bin") else { continue };
                    if validate_account_key(key).is_err() {
                        continue;
                    }
                    if let Ok(Some(cred)) = load_account_file(app_data_dir, key) {
                        idx.accounts.push(AccountIndexEntry {
                            key: key.to_string(),
                            masked: cred.masked(),
                            has_mail_cookies: !cred.mail_cookies.trim().is_empty(),
                            updated_at_ms: 0,
                            last_used_at_ms: 0,
                        });
                    }
                }
            }
            idx.accounts.sort_by(|a, b| a.key.cmp(&b.key));
            let _ = write_index(app_data_dir, &idx);
            Ok(idx)
        }
        Err(e) => Err(e),
    }
}

fn seal_account(cred: &AccountCredential) -> Result<Vec<u8>, String> {
    let mut plain = serde_json::to_vec(cred).map_err(|e| format!("ERR_ACCOUNT_STORE:序列化账号凭据失败：{e}"))?;
    let encrypted = crate::credential::seal_bytes(&plain);
    plain.zeroize();
    encrypted
}

fn load_account_file(app_data_dir: &Path, key: &str) -> Result<Option<AccountCredential>, String> {
    let path = account_file_path(app_data_dir, key)?;
    let encrypted = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("ERR_ACCOUNT_STORE:读取账号凭据失败：{e}")),
    };
    let mut plain = crate::credential::open_bytes(&encrypted).map_err(|e| format!("ERR_ACCOUNT_DECRYPT:{e}"))?;
    let parsed = serde_json::from_slice::<AccountCredential>(&plain)
        .map_err(|_| "ERR_ACCOUNT_DECRYPT:账号凭据内容损坏，请重新登录该账号".to_string());
    plain.zeroize();
    Ok(Some(parsed?))
}

/// 写入账号密文文件并就地更新索引（不落盘索引，由调用方在锁内统一 write_index）。
fn write_account_file_locked(
    app_data_dir: &Path,
    cred: &AccountCredential,
    idx: &mut AccountIndex,
    make_current: bool,
) -> Result<String, String> {
    let effective = cred.effective_account();
    if !cred.has_authorization() || effective.is_empty() {
        return Err("ERR_ACCOUNT_EMPTY:缺少授权或账号标识，无法保存账号".into());
    }
    let key = account_key_for(&effective);
    let mut full = cred.clone();
    full.account = effective;
    if full.client_type.trim().is_empty() {
        full.client_type = "web".into();
    }
    if full.domain_type.trim().is_empty() {
        full.domain_type = "personal_new".into();
    }
    let encrypted = seal_account(&full)?;
    let path = account_file_path(app_data_dir, &key)?;
    crate::credential::atomic_write_bytes(&path, &encrypted)?;
    full.clear_secrets();

    let now = now_ms();
    let prev_last_used = idx.entry(&key).map(|e| e.last_used_at_ms).unwrap_or(0);
    let entry = AccountIndexEntry {
        key: key.clone(),
        masked: cred.masked(),
        has_mail_cookies: !cred.mail_cookies.trim().is_empty(),
        updated_at_ms: now,
        last_used_at_ms: if make_current { now } else { prev_last_used },
    };
    if let Some(slot) = idx.accounts.iter_mut().find(|e| e.key == key) {
        *slot = entry;
    } else {
        idx.accounts.push(entry);
    }
    if make_current {
        idx.current = Some(key.clone());
    }
    idx.version = 1;
    Ok(key)
}

/// 保存（或覆盖）一个账号的凭据。`make_current=true` 时同时设为当前账号。
/// 返回稳定 `account_key`。
pub fn store_account(app_data_dir: &Path, cred: &AccountCredential, make_current: bool) -> Result<String, String> {
    let _lock = lock_store(app_data_dir)?;
    let mut idx = load_index_locked(app_data_dir)?;
    let key = write_account_file_locked(app_data_dir, cred, &mut idx, make_current)?;
    write_index(app_data_dir, &idx)?;
    Ok(key)
}

/// 仅更新当前账号的密文（不改变 current）。账号不存在时返回 ERR_ACCOUNT_NOT_FOUND。
pub fn update_account(app_data_dir: &Path, cred: &AccountCredential) -> Result<String, String> {
    let _lock = lock_store(app_data_dir)?;
    let mut idx = load_index_locked(app_data_dir)?;
    let effective = cred.effective_account();
    let key = account_key_for(&effective);
    if idx.entry(&key).is_none() {
        return Err("ERR_ACCOUNT_NOT_FOUND:账号不存在或已被移除".into());
    }
    let is_current = idx.current.as_deref() == Some(key.as_str());
    let key = write_account_file_locked(app_data_dir, cred, &mut idx, is_current)?;
    write_index(app_data_dir, &idx)?;
    Ok(key)
}

/// 读取某账号的完整凭据（含授权，调用方不得记录/回传）。
pub fn load_account(app_data_dir: &Path, key: &str) -> Result<Option<AccountCredential>, String> {
    validate_account_key(key)?;
    let _lock = lock_store(app_data_dir)?;
    load_account_file(app_data_dir, key)
}

/// 将索引中的 current 指向 `key`（或 None 清空），并刷新 last_used_at。
pub fn set_current_account(app_data_dir: &Path, key: Option<&str>) -> Result<(), String> {
    let _lock = lock_store(app_data_dir)?;
    let mut idx = load_index_locked(app_data_dir)?;
    match key {
        Some(k) => {
            validate_account_key(k)?;
            if idx.entry(k).is_none() {
                return Err("ERR_ACCOUNT_NOT_FOUND:账号不存在或已被移除".into());
            }
            idx.current = Some(k.to_string());
            let now = now_ms();
            if let Some(slot) = idx.accounts.iter_mut().find(|e| e.key == k) {
                slot.last_used_at_ms = now;
            }
        }
        None => idx.current = None,
    }
    idx.version = 1;
    write_index(app_data_dir, &idx)
}

/// 删除一个已保存账号的密文与索引条目；若它正是当前账号，同时清空 current。
/// 不触碰其他账号，也不触碰旧版 credential.bin。
pub fn delete_account(app_data_dir: &Path, key: &str) -> Result<(), String> {
    validate_account_key(key)?;
    let _lock = lock_store(app_data_dir)?;
    delete_account_locked(app_data_dir, key)
}

fn delete_account_locked(app_data_dir: &Path, key: &str) -> Result<(), String> {
    let path = account_file_path(app_data_dir, key)?;
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("ERR_ACCOUNT_STORE:删除账号凭据失败：{e}")),
    }
    let mut idx = load_index_locked(app_data_dir)?;
    idx.accounts.retain(|e| e.key != key);
    if idx.current.as_deref() == Some(key) {
        idx.current = None;
    }
    write_index(app_data_dir, &idx)
}

/// 列出脱敏账号摘要：当前账号排最前，其余按最近使用/更新时间倒序。
pub fn list_accounts(app_data_dir: &Path) -> Result<Vec<AccountSummary>, String> {
    let _lock = lock_store(app_data_dir)?;
    let idx = load_index_locked(app_data_dir)?;
    let mut out: Vec<AccountSummary> = idx
        .accounts
        .iter()
        .map(|e| AccountSummary {
            key: e.key.clone(),
            masked: e.masked.clone(),
            has_mail_cookies: e.has_mail_cookies,
            updated_at_ms: e.updated_at_ms,
            last_used_at_ms: e.last_used_at_ms,
            is_current: idx.current.as_deref() == Some(e.key.as_str()),
        })
        .collect();
    out.sort_by(|a, b| {
        b.is_current
            .cmp(&a.is_current)
            .then(b.last_used_at_ms.cmp(&a.last_used_at_ms))
            .then(b.updated_at_ms.cmp(&a.updated_at_ms))
            .then(a.key.cmp(&b.key))
    });
    Ok(out)
}

/// 读取当前账号 key（索引中的 current；不校验文件是否存在）。
pub fn current_account_key(app_data_dir: &Path) -> Result<Option<String>, String> {
    let _lock = lock_store(app_data_dir)?;
    let idx = load_index_locked(app_data_dir)?;
    Ok(idx.current)
}

/// 旧版单账号凭据 → 多账号存储的平滑迁移。
///
/// - 旧 `credential.bin` 不存在：返回 `Ok(None)`（无操作）；
/// - 旧凭据无法解密/损坏：返回 Err，旧文件原样保留，由上层决定是否继续以未登录态启动；
/// - 旧凭据已存在同 key 账号：保留账号存储中的较新版本，仅移除旧文件；
/// - 索引当前为空：导入并设为当前账号（保持“升级后仍是已登录状态”）；
/// - 索引已有其他当前账号（降级又升级等场景）：把旧账号导入为额外的已保存账号，不抢占当前账号。
///
/// 返回值：迁移完成后索引中的当前账号 key。
pub fn migrate_legacy_credential(app_data_dir: &Path, overrides: &AccountOverrides) -> Result<Option<String>, String> {
    let legacy_path = crate::credential::credential_path_in(app_data_dir);
    if !legacy_path.exists() {
        return current_account_key(app_data_dir);
    }
    let _lock = lock_store(app_data_dir)?;
    if !legacy_path.exists() {
        let idx = load_index_locked(app_data_dir)?;
        return Ok(idx.current);
    }
    let mut idx = load_index_locked(app_data_dir)?;
    let old = match crate::credential::load_credential_from(app_data_dir) {
        Ok(Some(old)) => old,
        Ok(None) => return Ok(idx.current),
        Err(e) => return Err(format!("ERR_ACCOUNT_MIGRATE:旧版凭据迁移失败：{e}")),
    };
    if !old.authorization.trim().is_empty() {
        let mut cred = AccountCredential::from_stored(&old, &overrides.clone().normalized());
        let effective = cred.effective_account();
        if !effective.is_empty() {
            let key = account_key_for(&effective);
            let exists = idx.entry(&key).is_some();
            if !exists {
                let make_current = idx.current.is_none();
                write_account_file_locked(app_data_dir, &cred, &mut idx, make_current)?;
                idx.version = 1;
                write_index(app_data_dir, &idx)?;
            }
        }
        cred.clear_secrets();
    } else if idx.accounts.is_empty() {
        // 旧文件没有授权也没有任何已保存账号：没有可迁移内容，保留旧文件交由上层处理。
        return Ok(idx.current);
    }
    // 账号已安全落盘后，才移除旧单账号文件。
    match std::fs::remove_file(&legacy_path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("ERR_ACCOUNT_MIGRATE:移除旧版凭据文件失败：{e}")),
    }
    Ok(idx.current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_stable_and_normalized() {
        let a = account_key_for(" 13800138000 ");
        let b = account_key_for("13800138000");
        assert_eq!(a, b);
        assert!(a.starts_with("acct_"));
        assert_eq!(a.len(), 5 + 16);
        assert!(!a.contains("13800138000"));
        assert_ne!(a, account_key_for("13900139000"));
        // 邮箱大小写不敏感
        assert_eq!(account_key_for("User@Example.com"), account_key_for("user@example.com"));
    }

    #[test]
    fn key_validation_rejects_traversal_and_bad_shapes() {
        for bad in ["", "acct_", "acct_../../credential", "acct_ABCDEF0123456789", "acct_xyz", "13800138000", "acct_0123456789abcde", "acct_0123456789abcdef0"] {
            assert!(validate_account_key(bad).is_err(), "should reject {bad}");
        }
        assert!(validate_account_key(&account_key_for("13800138000")).is_ok());
    }

    #[test]
    fn overrides_defaults_are_normalized() {
        let o = AccountOverrides { domain_type: " ".into(), cloud_id: "c1".into(), ..Default::default() }.normalized();
        assert_eq!(o.domain_type, "personal_new");
        assert_eq!(o.client_type, "web");
        assert_eq!(o.cloud_id, "c1");
    }
}
