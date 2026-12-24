use indexmap::IndexMap;
use percent_encoding::percent_decode_str;
use serde_json::Value;

use super::crypto::{b64decode_no_pad_fix, b64decode_py, utf8_ignore_errors};
use super::json_ext::url_decode;
use super::sign::make_auth;

pub type Candidate = (String, String, String);

pub fn b64_account_public(v: &str) -> String { b64_account(v) }

fn b64_account(v: &str) -> String {
    let Ok(bytes) = b64decode_py(v) else { return String::new() };
    let s = utf8_ignore_errors(&bytes);
    let is_digits = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && s.len() >= 11;
    let is_email = s.contains('@') && s.contains('.') && s.len() < 100;
    if is_digits || is_email { s } else { String::new() }
}

fn json_field(v: &str, keys: &[&str]) -> String {
    if v.is_empty() {
        return String::new();
    }
    let decoded = url_decode(v);
    let Ok(mut obj) = serde_json::from_str::<Value>(&decoded) else { return String::new() };
    if let Value::String(inner) = &obj {
        let Ok(next) = serde_json::from_str::<Value>(inner) else { return String::new() };
        obj = next;
    }
    if let Value::Object(map) = obj {
        for k in keys {
            if let Some(Value::String(s)) = map.get(*k) {
                if !s.is_empty() {
                    return s.clone();
                }
            }
        }
    }
    String::new()
}

/// 严格对齐 browser_login.py:132 extract_candidates（不去重、不 panic、不追加 URL 解码兜底）。
pub fn extract_candidates(
    cookies: &IndexMap<String, String>,
    local_storages: &[IndexMap<String, String>],
) -> Vec<Candidate> {
    extract_base(cookies, local_storages)
}

/// 运行时登录窗使用：原候选优先，URL-decode 后的 Cookie 附加候选排在原候选之后。
pub fn extract_candidates_enhanced(
    cookies: &IndexMap<String, String>,
    local_storages: &[IndexMap<String, String>],
) -> Vec<Candidate> {
    let mut out = extract_base(cookies, local_storages);
    let mut cookies_unquoted: IndexMap<String, String> = IndexMap::new();
    for (k, v) in cookies {
        if v.contains('%') {
            cookies_unquoted.insert(k.clone(), percent_decode_str(v).decode_utf8_lossy().into_owned());
        } else {
            cookies_unquoted.insert(k.clone(), v.clone());
        }
    }
    if cookies_unquoted.iter().any(|(k, v)| cookies.get(k) != Some(v)) {
        for item in extract_base(&cookies_unquoted, local_storages) {
            if !out.contains(&item) {
                out.push(item);
            }
        }
    }
    out
}

fn extract_base(
    cookies: &IndexMap<String, String>,
    local_storages: &[IndexMap<String, String>],
) -> Vec<Candidate> {
    let mut merged_ls: IndexMap<String, String> = IndexMap::new();
    for ls in local_storages {
        for (k, v) in ls {
            merged_ls.insert(k.clone(), v.clone());
        }
    }
    let mut all_kv = cookies.clone();
    for (k, v) in &merged_ls {
        all_kv.insert(k.clone(), v.clone());
    }
    let mut out: Vec<Candidate> = Vec::new();

    // 1) 直接 authorization / token
    for key in ["authorization", "ORCHES-C-TOKEN", "AUTHORIZATION"] {
        let val = all_kv.get(key).map(String::as_str).unwrap_or("");
        if val.is_empty() {
            continue;
        }
        if val.to_lowercase().starts_with("basic ") {
            // Python: base64.b64decode(val[6:])（不补 padding，异常被安全吞掉）
            if let Ok(bytes) = b64decode_no_pad_fix(&val[6..]) {
                let raw = utf8_ignore_errors(&bytes);
                if raw.starts_with("pc:") {
                    let parts: Vec<&str> = raw.splitn(3, ':').collect();
                    if parts.len() >= 2 {
                        out.push((val[6..].to_string(), parts[1].to_string(), key.to_string()));
                    }
                }
            }
        } else if !val.starts_with('{') {
            if let Ok(bytes) = b64decode_py(val) {
                let raw = utf8_ignore_errors(&bytes);
                if raw.starts_with("pc:") {
                    let parts: Vec<&str> = raw.splitn(3, ':').collect();
                    if parts.len() >= 2 {
                        out.push((val.to_string(), parts[1].to_string(), key.to_string()));
                    }
                }
            }
        }
    }

    // 2) 账号解析 + logininfo token
    let mut account = String::new();
    for k in ["logininfo", "ORCHES-I-ACCOUNT-SIMPLIFY", "LINK__logininfo"] {
        account = json_field(all_kv.get(k).map(String::as_str).unwrap_or(""), &["account", "accountPhone", "msisdn"]);
        if !account.is_empty() {
            break;
        }
    }
    if account.is_empty() {
        for k in ["ORCHES-I-ACCOUNT-ENCRYPT", "ORCHES-C-ACCOUNT", "ENCRYPTACCOUNT", "account"] {
            account = b64_account(all_kv.get(k).map(String::as_str).unwrap_or(""));
            if !account.is_empty() {
                break;
            }
        }
    }
    for k in ["logininfo", "ORCHES-I-ACCOUNT-SIMPLIFY", "LINK__logininfo"] {
        let tok = json_field(all_kv.get(k).map(String::as_str).unwrap_or(""), &["authToken", "auth_token", "token"]);
        if !tok.is_empty() && !account.is_empty() {
            out.push((make_auth(&account, &tok), account.clone(), k.to_string()));
        }
    }

    // 3) auth_token cookie + 账号
    let auth_tok = cookies
        .get("auth_token")
        .filter(|s| !s.is_empty())
        .or_else(|| merged_ls.get("auth_token").filter(|s| !s.is_empty()));
    if let Some(auth_tok) = auth_tok {
        if !account.is_empty() {
            out.push((make_auth(&account, auth_tok), account, "auth_token".to_string()));
        }
    }

    out
}

pub fn candidate_from_auth_header(header_value: &str, source: &str) -> Option<Candidate> {
    let h = header_value.trim();
    if !h.to_lowercase().starts_with("basic ") {
        return None;
    }
    let token = &h[6..];
    let bytes = b64decode_no_pad_fix(token).ok()?;
    let raw = utf8_ignore_errors(&bytes);
    if !raw.starts_with("pc:") {
        return None;
    }
    let parts: Vec<&str> = raw.splitn(3, ':').collect();
    if parts.len() < 2 {
        return None;
    }
    Some((token.to_string(), parts[1].to_string(), source.to_string()))
}
