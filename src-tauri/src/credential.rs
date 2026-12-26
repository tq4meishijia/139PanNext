use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use crate::protocol::sign::make_auth;

const ENTROPY: &[u8] = b"139PanNext.v1.dpapi";
pub const CREDENTIAL_FILENAME: &str = "credential.bin";

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct StoredCredential {
    #[serde(default)]
    pub authorization: String,
    #[serde(default)]
    pub mail_cookies: String,
    #[serde(default)]
    pub user_domain_id: String,
    #[serde(default)]
    pub account: String,
}

impl StoredCredential {
    pub fn clear_secrets(&mut self) {
        self.authorization.zeroize();
        self.mail_cookies.zeroize();
        self.authorization.clear();
        self.mail_cookies.clear();
    }
}

#[cfg(target_os = "windows")]
mod win_dpapi {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB,
    };

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        unsafe {
            let mut input = CRYPT_INTEGER_BLOB {
                cbData: plain.len() as u32,
                pbData: plain.as_ptr() as *mut u8,
            };
            let mut entropy = CRYPT_INTEGER_BLOB {
                cbData: ENTROPY.len() as u32,
                pbData: ENTROPY.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
            let ok = CryptProtectData(
                &mut input,
                std::ptr::null(),
                &mut entropy,
                null_mut(),
                null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            );
            if ok == 0 {
                return Err(format!("DPAPI 加密失败（错误码 {}）", windows_sys::Win32::Foundation::GetLastError()));
            }
            let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(output.pbData as HLOCAL);
            Ok(slice)
        }
    }

    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
        unsafe {
            let mut input = CRYPT_INTEGER_BLOB {
                cbData: cipher.len() as u32,
                pbData: cipher.as_ptr() as *mut u8,
            };
            let mut entropy = CRYPT_INTEGER_BLOB {
                cbData: ENTROPY.len() as u32,
                pbData: ENTROPY.as_ptr() as *mut u8,
            };
            let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
            let ok = CryptUnprotectData(
                &mut input,
                std::ptr::null_mut(),
                &mut entropy,
                null_mut(),
                null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            );
            if ok == 0 {
                return Err(format!("DPAPI 解密失败（错误码 {}），凭据可能已损坏或不属于当前用户", windows_sys::Win32::Foundation::GetLastError()));
            }
            let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(output.pbData as HLOCAL);
            Ok(slice)
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win_dpapi {
    pub fn protect(plain: &[u8]) -> Result<Vec<u8>, String> { Ok(plain.to_vec()) }
    pub fn unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> { Ok(cipher.to_vec()) }
}

/// F07：供多账号存储复用的 DPAPI 封装原语（同一机器用户、同一 entropy）。
pub(crate) fn seal_bytes(plain: &[u8]) -> Result<Vec<u8>, String> {
    win_dpapi::protect(plain)
}

pub(crate) fn open_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    win_dpapi::unprotect(cipher)
}

pub fn credential_path_in(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(CREDENTIAL_FILENAME)
}

pub fn save_credential_to(app_data_dir: &Path, cred: &StoredCredential) -> Result<PathBuf, String> {
    std::fs::create_dir_all(app_data_dir).map_err(|e| format!("创建应用数据目录失败：{e}"))?;
    let mut plain = serde_json::to_vec(cred).map_err(|e| format!("序列化凭据失败：{e}"))?;
    let encrypted = win_dpapi::protect(&plain);
    plain.zeroize();
    let encrypted = encrypted?;
    let path = credential_path_in(app_data_dir);
    atomic_write_bytes(&path, &encrypted)?;
    Ok(path)
}

pub fn load_credential_from(app_data_dir: &Path) -> Result<Option<StoredCredential>, String> {
    let path = credential_path_in(app_data_dir);
    if !path.exists() {
        return Ok(None);
    }
    let encrypted = std::fs::read(&path).map_err(|e| format!("读取凭据文件失败：{e}"))?;
    let mut plain = win_dpapi::unprotect(&encrypted)?;
    let parsed = serde_json::from_slice::<StoredCredential>(&plain);
    plain.zeroize();
    match parsed {
        Ok(c) => Ok(Some(c)),
        Err(_) => Err("凭据文件内容损坏，请重新登录".into()),
    }
}

pub fn delete_credential_at(app_data_dir: &Path) -> Result<(), String> {
    let path = credential_path_in(app_data_dir);
    if path.exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除凭据文件失败：{e}"))?;
    }
    Ok(())
}

pub fn atomic_write_bytes(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    // 唯一临时文件名 + create_new，避免凭据与设置并发写入同一 tmp-<pid> 互相截断。
    let mut tmp = path.with_extension(format!("tmp-{}-{}", std::process::id(), crate::protocol::sign::rand_str(12)));
    let mut attempt = 0u32;
    let mut f = loop {
        let create = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp);
        match create {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 8 => {
                attempt += 1;
                tmp = path.with_extension(format!("tmp-{}-{}-{}", std::process::id(), crate::protocol::sign::rand_str(12), attempt));
            }
            Err(e) => return Err(format!("创建临时文件失败：{e}")),
        }
    };
    {
        use std::io::Write;
        f.write_all(data).map_err(|e| format!("写入临时文件失败：{e}"))?;
        f.sync_all().ok();
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("替换文件失败：{e}")
    })
}

pub fn legacy_config_path() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
        .join(".cmcc139.json")
}

pub fn read_legacy_config_at(path: &Path) -> Result<serde_json::Value, String> {
    if !path.exists() {
        return Err("ERR_NOT_FOUND:未找到旧版配置文件 ~/.cmcc139.json".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("ERR_CONFIG:读取旧版配置失败：{e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("ERR_CONFIG:旧版配置 JSON 解析失败：{e}"))
}

pub fn build_authorization(account: &str, token: &str) -> String {
    make_auth(account, token)
}
