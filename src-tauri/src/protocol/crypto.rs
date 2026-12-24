use aes::{Aes128, Aes192, Aes256};
use base64::engine::general_purpose::{STANDARD};
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine;
use cipher::generic_array::GenericArray;
use cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use sha2::Digest;

use super::{MAIL_PUBLIC_KEY_B64};

const B64_LENIENT: GeneralPurpose = GeneralPurpose::new(
    &base64::alphabet::STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub fn b64_encode(data: &[u8]) -> String {
    STANDARD.encode(data)
}

/// 等价 Python base64.b64decode(s + "=" * (-len(s)%4), validate=False)。
pub fn b64decode_py(s: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = s
        .chars()
        .filter(|c| matches!(c, 'A'..='Z' | 'a'..='z' | '0'..='9' | '+' | '/' | '='))
        .collect();
    let unpadded_len = cleaned.trim_end_matches('=').len();
    if unpadded_len % 4 == 1 {
        return Err("base64 长度非法".into());
    }
    let mut padded = cleaned.trim_end_matches('=').to_string();
    padded.push_str(&"=".repeat((4 - unpadded_len % 4) % 4));
    B64_LENIENT.decode(padded.as_bytes()).map_err(|e| e.to_string())
}

/// 对齐 browser_login.py 的 `base64.b64decode(s)`（不补 padding，缺填充返回 Err 由调用方捕获，不 panic）。
pub fn b64decode_no_pad_fix(s: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = s
        .chars()
        .filter(|c| matches!(c, 'A'..='Z' | 'a'..='z' | '0'..='9' | '+' | '/' | '='))
        .collect();
    if cleaned.len() % 4 != 0 {
        return Err("Incorrect padding".into());
    }
    B64_LENIENT.decode(cleaned.as_bytes()).map_err(|e| e.to_string())
}

/// 对应 Python `.decode("utf-8", errors="ignore")`：丢弃非法 UTF-8 字节序列。
pub fn utf8_ignore_errors(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                out.push_str(s);
                return out;
            }
            Err(e) => {
                let valid_up_to = e.valid_up_to();
                out.push_str(unsafe { std::str::from_utf8_unchecked(&rest[..valid_up_to]) });
                let skip = e.error_len().unwrap_or(1).max(1);
                let next = (valid_up_to + skip).min(rest.len());
                rest = &rest[next..];
            }
        }
    }
}

pub fn pkcs7_pad(data: &[u8], size: usize) -> Vec<u8> {
    let size = if size == 0 { 16 } else { size };
    let n = size - (data.len() % size);
    let mut out = Vec::with_capacity(data.len() + n);
    out.extend_from_slice(data);
    out.resize(data.len() + n, n as u8);
    out
}

pub fn pkcs7_unpad(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.is_empty() {
        return Err("明文为空，无法去填充".into());
    }
    let n = *data.last().unwrap() as usize;
    if n == 0 || n > 16 || n > data.len() {
        return Err("PKCS7 填充长度非法".into());
    }
    if !data[data.len() - n..].iter().all(|&b| b as usize == n) {
        return Err("PKCS7 填充内容不一致".into());
    }
    Ok(data[..data.len() - n].to_vec())
}

pub fn aes_cbc_encrypt(plain: &[u8], key: &[u8], iv: &[u8]) -> Result<Vec<u8>, String> {
    if iv.len() != 16 {
        return Err("CBC IV 必须为 16 字节".into());
    }
    let padded = pkcs7_pad(plain, 16);
    let mut out = Vec::with_capacity(padded.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    match key.len() {
        16 => {
            let c = Aes128::new(GenericArray::from_slice(key));
            for chunk in padded.chunks_exact(16) {
                let mut block = [0u8; 16];
                for i in 0..16 {
                    block[i] = chunk[i] ^ prev[i];
                }
                let mut b = GenericArray::clone_from_slice(&block);
                c.encrypt_block(&mut b);
                prev.copy_from_slice(&b);
                out.extend_from_slice(&b);
            }
        }
        24 => {
            let c = Aes192::new(GenericArray::from_slice(key));
            for chunk in padded.chunks_exact(16) {
                let mut block = [0u8; 16];
                for i in 0..16 {
                    block[i] = chunk[i] ^ prev[i];
                }
                let mut b = GenericArray::clone_from_slice(&block);
                c.encrypt_block(&mut b);
                prev.copy_from_slice(&b);
                out.extend_from_slice(&b);
            }
        }
        32 => {
            let c = Aes256::new(GenericArray::from_slice(key));
            for chunk in padded.chunks_exact(16) {
                let mut block = [0u8; 16];
                for i in 0..16 {
                    block[i] = chunk[i] ^ prev[i];
                }
                let mut b = GenericArray::clone_from_slice(&block);
                c.encrypt_block(&mut b);
                prev.copy_from_slice(&b);
                out.extend_from_slice(&b);
            }
        }
        _ => return Err("AES 密钥长度须为 16/24/32 字节".into()),
    }
    Ok(out)
}

pub fn aes_cbc_decrypt(cipher: &[u8], key: &[u8], iv: &[u8]) -> Result<Vec<u8>, String> {
    if iv.len() != 16 || cipher.is_empty() || cipher.len() % 16 != 0 {
        return Err("CBC 密文长度或 IV 非法".into());
    }
    let mut raw = Vec::with_capacity(cipher.len());
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    match key.len() {
        16 => {
            let c = Aes128::new(GenericArray::from_slice(key));
            for chunk in cipher.chunks_exact(16) {
                let mut b = GenericArray::clone_from_slice(chunk);
                c.decrypt_block(&mut b);
                for i in 0..16 {
                    raw.push(b[i] ^ prev[i]);
                }
                prev.copy_from_slice(chunk);
            }
        }
        24 => {
            let c = Aes192::new(GenericArray::from_slice(key));
            for chunk in cipher.chunks_exact(16) {
                let mut b = GenericArray::clone_from_slice(chunk);
                c.decrypt_block(&mut b);
                for i in 0..16 {
                    raw.push(b[i] ^ prev[i]);
                }
                prev.copy_from_slice(chunk);
            }
        }
        32 => {
            let c = Aes256::new(GenericArray::from_slice(key));
            for chunk in cipher.chunks_exact(16) {
                let mut b = GenericArray::clone_from_slice(chunk);
                c.decrypt_block(&mut b);
                for i in 0..16 {
                    raw.push(b[i] ^ prev[i]);
                }
                prev.copy_from_slice(chunk);
            }
        }
        _ => return Err("AES 密钥长度须为 16/24/32 字节".into()),
    }
    pkcs7_unpad(&raw)
}

pub fn aes_ecb_decrypt(cipher: &[u8], key: &[u8]) -> Result<Vec<u8>, String> {
    if cipher.is_empty() || cipher.len() % 16 != 0 {
        return Err("ECB 密文长度非法".into());
    }
    let mut out = Vec::with_capacity(cipher.len());
    match key.len() {
        16 => {
            let c = Aes128::new(GenericArray::from_slice(key));
            for chunk in cipher.chunks_exact(16) {
                let mut b = GenericArray::clone_from_slice(chunk);
                c.decrypt_block(&mut b);
                out.extend_from_slice(&b);
            }
        }
        24 => {
            let c = Aes192::new(GenericArray::from_slice(key));
            for chunk in cipher.chunks_exact(16) {
                let mut b = GenericArray::clone_from_slice(chunk);
                c.decrypt_block(&mut b);
                out.extend_from_slice(&b);
            }
        }
        32 => {
            let c = Aes256::new(GenericArray::from_slice(key));
            for chunk in cipher.chunks_exact(16) {
                let mut b = GenericArray::clone_from_slice(chunk);
                c.decrypt_block(&mut b);
                out.extend_from_slice(&b);
            }
        }
        _ => return Err("AES 密钥长度须为 16/24/32 字节".into()),
    }
    pkcs7_unpad(&out)
}

pub fn md5_hex(data: &[u8]) -> String {
    format!("{:x}", md5::compute(data))
}

pub fn sha1_hex(data: &[u8]) -> String {
    let mut h = sha1::Sha1::new();
    h.update(data);
    hex::encode(h.finalize())
}

pub fn rsa_encrypt_b64(text: &str) -> Result<String, String> {
    use rsa::pkcs8::DecodePublicKey;
    let der = b64decode_py(MAIL_PUBLIC_KEY_B64).map_err(|e| format!("公钥 base64 解码失败：{e}"))?;
    let pub_key = rsa::RsaPublicKey::from_public_key_der(&der)
        .map_err(|e| format!("解析 RSA 公钥失败：{e}"))?;
    let mut rng = rand::rngs::OsRng;
    let enc = pub_key
        .encrypt(&mut rng, rsa::Pkcs1v15Encrypt, text.as_bytes())
        .map_err(|e| format!("RSA 加密失败：{e}"))?;
    Ok(b64_encode(&enc))
}
