use std::collections::BTreeMap;

use serde_json::Value;

use super::crypto::{b64_encode, md5_hex};

pub fn json_dumps(value: &Value) -> String {
    serde_json::to_string(value)
        .unwrap_or_else(|_| "{}".to_string())
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

pub fn sorted_json_stringify(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(parsed) => sorted_json_stringify(&parsed),
            Err(_) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()),
        },
        Value::Bool(b) => {
            if *b { "true".into() } else { "false".into() }
        }
        Value::Number(n) => n.to_string(),
        Value::Array(arr) => {
            let parts: Vec<String> = arr.iter().map(sorted_json_stringify).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut parts = Vec::with_capacity(keys.len());
            for k in keys {
                let key_json = serde_json::to_string(k).unwrap_or_else(|_| "\"\"".into());
                parts.push(format!("{}:{}", key_json, sorted_json_stringify(&map[k])));
            }
            format!("{{{}}}", parts.join(","))
        }
    }
}

pub fn encode_uri_component(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.as_bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(*b, b'-' | b'_' | b'.' | b'~' | b'!' | b'*' | b'\'' | b'(' | b')');
        if keep {
            out.push(*b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

pub fn form_urlencode_py(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| -> String {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let mut out = String::new();
        for b in s.as_bytes() {
            if b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'.' | b'-' | b'~') {
                out.push(*b as char);
            } else if *b == b' ' {
                out.push('+');
            } else {
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0F) as usize] as char);
            }
        }
        out
    };
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn cal_sign(body: &str, ts: &str, rand_str: &str) -> String {
    let mut chars: Vec<char> = encode_uri_component(body).chars().collect();
    chars.sort();
    let sorted: String = chars.into_iter().collect();
    let b64 = b64_encode(sorted.as_bytes());
    let inner1 = md5_hex(b64.as_bytes());
    let inner2 = md5_hex(format!("{ts}:{rand_str}").as_bytes());
    md5_hex(format!("{inner1}{inner2}").as_bytes()).to_uppercase()
}

pub fn rand_str(n: usize) -> String {
    use rand::Rng;
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rngs::OsRng;
    (0..n).map(|_| CHARSET[rng.gen_range(0..CHARSET.len())] as char).collect()
}

pub fn make_auth(account: &str, token: &str) -> String {
    b64_encode(format!("pc:{account}:{token}").as_bytes())
}

pub fn auth_account(auth: &str) -> String {
    let Ok(bytes) = b64_strict_client(auth) else { return String::new() };
    let Ok(text) = std::str::from_utf8(&bytes) else { return String::new() };
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() >= 3 { parts[1].to_string() } else { String::new() }
}

pub fn auth_expiry_ms(auth: &str) -> Option<i64> {
    let bytes = b64_strict_client(auth).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let parts: Vec<&str> = text.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let fields: Vec<&str> = parts[2].split('|').collect();
    if fields.len() < 4 {
        return None;
    }
    fields[3].trim().parse::<i64>().ok()
}

fn b64_strict_client(auth: &str) -> Result<Vec<u8>, String> {
    // client.py 的 base64.b64decode(auth) 不补 '='，缺 padding 抛异常 -> None/""
    super::crypto::b64decode_no_pad_fix(auth.trim())
}

pub fn yun_client_info(client_type: &str) -> String {
    let ct = if client_type == "pc" { "13" } else { "9" };
    format!("||{ct}|7.14.0|chrome|120.0.0.0|||windows 10||zh-CN|||dW5kZWZpbmVk||")
}

/// 与 client.py signed_headers 一致：不含 Mcloud-Sign 返回之外的 Content-Type，且去掉 Mcloud-Sign 供静态比对。
pub fn signed_headers(
    authorization: &str,
    domain_type: &str,
    client_type: &str,
    body: &str,
) -> BTreeMap<String, String> {
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let rnd = rand_str(16);
    signed_headers_at(authorization, domain_type, client_type, body, &ts, &rnd)
}

pub fn signed_headers_at(
    authorization: &str,
    domain_type: &str,
    client_type: &str,
    body: &str,
    ts: &str,
    rnd: &str,
) -> BTreeMap<String, String> {
    let sign = cal_sign(body, ts, rnd);
    let svc_type = if domain_type == "family" { "2" } else { "1" };
    let auth_clean = strip_basic(authorization);
    let pairs = [
        ("Accept", "application/json, text/plain, */*".to_string()),
        ("Authorization", format!("Basic {auth_clean}")),
        ("Caller", "web".into()),
        ("Cms-Device", "default".into()),
        ("Mcloud-Channel", "1000101".into()),
        ("Mcloud-Client", "10701".into()),
        ("Mcloud-Route", "001".into()),
        ("Mcloud-Sign", format!("{ts},{rnd},{sign}")),
        ("Mcloud-Version", "7.14.0".into()),
        ("x-DeviceInfo", "||9|7.14.0|chrome|120.0.0.0|||windows 10||zh-CN|||".into()),
        ("x-huawei-channelSrc", "10000034".into()),
        ("x-inner-ntwk", "2".into()),
        ("x-m4c-caller", "PC".into()),
        ("x-m4c-src", "10002".into()),
        ("x-SvcType", svc_type.to_string()),
        ("X-Yun-Api-Version", "v1".into()),
        ("X-Yun-App-Channel", "10000034".into()),
        ("X-Yun-Channel-Source", "10000034".into()),
        ("X-Yun-Client-Info", yun_client_info(client_type)),
        ("X-Yun-Module-Type", "100".into()),
        ("X-Yun-Svc-Type", "1".into()),
    ];
    let mut map: BTreeMap<String, String> = pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    map.remove("Mcloud-Sign");
    map
}

/// 完整签名头（含 Mcloud-Sign，供实际 HTTP 请求使用）。
pub fn full_signed_headers(
    authorization: &str,
    domain_type: &str,
    client_type: &str,
    body: &str,
) -> Vec<(String, String)> {
    let ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let rnd = rand_str(16);
    let sign = cal_sign(body, &ts, &rnd);
    let mut map = signed_headers_at(authorization, domain_type, client_type, body, &ts, &rnd);
    map.insert("Mcloud-Sign".into(), format!("{ts},{rnd},{sign}"));
    map.into_iter().collect()
}

pub fn strip_basic(s: &str) -> String {
    let t = s.trim();
    if let Some(prefix) = t.get(..6) {
        if prefix.eq_ignore_ascii_case("basic ") {
            // get(..6) 保证切片位于 UTF-8 字符边界且前缀为纯 ASCII，
            // 后续 t[6..] 不会因多字节字符越界而 panic。
            return t[6..].trim().to_string();
        }
    }
    t.to_string()
}

#[cfg(test)]
mod tests {
    use super::strip_basic;

    #[test]
    fn strip_basic_handles_multibyte_prefix_and_non_ascii() {
        // 中文字符的首字节落在 0..6 中间，旧实现 t[..6] 会在此处 panic。
        assert_eq!(strip_basic("中文Basic QWJj"), "中文Basic QWJj");
        assert_eq!(strip_basic("Basic 中文载荷"), "中文载荷");
        assert_eq!(strip_basic("bAsIc  QWJj  "), "QWJj");
        assert_eq!(strip_basic("Bearer abc"), "Bearer abc");
    }
}

pub fn link_expiration_at(url: &str, now_unix_sec: i64) -> f64 {
    let Ok(parsed) = url::Url::parse(url) else { return 840.0 };
    let mut date_s: Option<String> = None;
    let mut exp_s: Option<String> = None;
    for (k, v) in parsed.query_pairs() {
        if v.is_empty() {
            continue;
        }
        if k == "X-Amz-Date" && date_s.is_none() {
            date_s = Some(v.to_string());
        } else if k == "X-Amz-Expires" && exp_s.is_none() {
            exp_s = Some(v.to_string());
        }
    }
    let (Some(d), Some(e)) = (date_s, exp_s) else { return 840.0 };
    let Ok(naive) = chrono::NaiveDateTime::parse_from_str(&d, "%Y%m%dT%H%M%SZ") else {
        return 840.0;
    };
    let Ok(exp_sec) = e.trim().parse::<i64>() else { return 840.0 };
    let signed_ts = naive.and_utc().timestamp();
    let ttl = (signed_ts + exp_sec) - now_unix_sec - 60;
    if ttl <= 0 { 0.0 } else { ttl as f64 }
}
