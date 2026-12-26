pub mod auth;
pub mod archive;
pub mod client;
pub mod crypto;
pub mod json_ext;
pub mod login_extract;
pub mod search;
pub mod preview;
pub mod recycle;
pub mod share_manage_api;
pub mod sign;

use serde_json::{json, Value};

pub const KEY_HEX_1: &str = "73634235495062495331515373756c734e7253306c673d3d";
pub const KEY_HEX_2: &str = "7150714477323633586746674c337538";
pub const SHARE_AES_KEY_HEX: &str = "50564744776d63766673317556336431";
pub const MAIL_PUBLIC_KEY_B64: &str =
    "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAnsOHTFtwW5rq/8gGhPlM5Z3RPdeN/d+FYIHb5JmcfBOCozXuT8c+0anvxtkjzghixwNlnmBuhN8OYfS789YuH/qReQbHC7OdlisLildNWPHRNUYcPa0W3lXSG3+81CXK7FDXPvXo5ubw2GqVbIsccMarI1dyfXdi4ITiCXvmM9wYBdUs9yXtoorhlpyYUI2GV8HNsQjWK9P5QZHT3ox5Qy+mjRmvv6RUFJLPOMkOS/pGZ0DwC1ypFZBxstW0/ftVupdOmGWvW7J2/e3dq3A/UvIkC4YUY/diL1wighJx1G9MiRROISjNMvNyUDSTqPJy516+l3sgHEbc067QIJx2NQIDAQAB";

pub const MAIL_PASSWORD_URL: &str = "https://mail.10086.cn/Login/Login.ashx";
pub const MAIL_SMS_URL: &str = "https://mail.10086.cn/s";
pub const MAIL_ARTIFACT_URL: &str = "https://smsrebuild1.mail.10086.cn/setting/s";
pub const SSO_LOGIN_URL: &str = "https://user-njs.yun.139.com/user/thirdlogin";
pub const REFRESH_TOKEN_URL: &str =
    "https://aas.caiyun.feixin.10086.cn:443/tellin/authTokenRefresh.do";
pub const ROUTE_URL: &str = "https://user-njs.yun.139.com/user/route/qryRoutePolicy";
pub const QUOTA_URL: &str = "https://user-njs.yun.139.com/user/disk/quota/detail";
pub const SHARE_BASE_URL: &str = "https://share-kd-njs.yun.139.com/yun-share";
pub const YUN_BASE_URL: &str = "https://yun.139.com";

pub const UA_BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36 Edg/141.0.0.0";

#[derive(Debug, Clone, PartialEq)]
pub enum ApiErrorKind {
    Auth,
    AuthExpired,
    AuthCookie,
    SmsRequired(String),
    SmsSend,
    Network,
    Business,
    Crypto,
    Unsupported,
    QuotaUdid,
    NotFound,
    NotDir,
    BrowserNotFound,
    BrowserEarlyExit,
    Config,
    Other,
}

#[derive(Debug, Clone)]
pub struct ApiError {
    pub kind: ApiErrorKind,
    pub message: String,
}

impl ApiError {
    pub fn new(kind: ApiErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
    pub fn business(msg: impl Into<String>) -> Self {
        Self::new(ApiErrorKind::Business, msg)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for ApiError {}

pub fn to_ipc_err(e: ApiError) -> String {
    match e.kind {
        ApiErrorKind::SmsRequired(code) => format!("SMS_REQUIRED:{code}"),
        ApiErrorKind::Auth => with_prefix("ERR_AUTH", &e.message),
        ApiErrorKind::AuthExpired => with_prefix("ERR_AUTH_EXPIRED", &e.message),
        ApiErrorKind::AuthCookie => with_prefix("ERR_AUTH_COOKIE", &e.message),
        ApiErrorKind::SmsSend => with_prefix("ERR_SMS_SEND", &e.message),
        ApiErrorKind::Network => with_prefix("ERR_NETWORK", &e.message),
        ApiErrorKind::Unsupported => with_prefix("ERR_UNSUPPORTED", &e.message),
        ApiErrorKind::QuotaUdid => with_prefix("ERR_QUOTA_UDID", &e.message),
        ApiErrorKind::NotFound => with_prefix("ERR_NOT_FOUND", &e.message),
        ApiErrorKind::NotDir => with_prefix("ERR_NOT_DIR", &e.message),
        ApiErrorKind::BrowserNotFound => with_prefix("ERR_BROWSER_NOT_FOUND", &e.message),
        ApiErrorKind::BrowserEarlyExit => with_prefix("ERR_BROWSER_EARLY_EXIT", &e.message),
        ApiErrorKind::Config => with_prefix("ERR_CONFIG", &e.message),
        ApiErrorKind::Business | ApiErrorKind::Crypto | ApiErrorKind::Other => {
            if e.message.starts_with("ERR_") || e.message.starts_with("SMS_REQUIRED:") {
                e.message
            } else {
                with_prefix("ERR_API", &e.message)
            }
        }
    }
}

fn with_prefix(prefix: &str, msg: &str) -> String {
    if msg.starts_with(&format!("{prefix}:")) || msg.starts_with("ERR_") || msg.starts_with("SMS_REQUIRED:") {
        msg.to_string()
    } else {
        format!("{prefix}:{msg}")
    }
}

pub fn sms_scene(risk_code: &str) -> Option<u32> {
    match risk_code {
        "PML401010062" => Some(2),
        "MW0016" => Some(4),
        "S025" | "S035" => Some(1),
        _ => None,
    }
}

pub fn now_ms() -> i64 {
    chrono::Local::now().timestamp_millis()
}

/// 统一黄金向量求值：与 verify_vectors.py compute_expected 严格对齐。
pub fn evaluate_vector(case: &Value) -> Value {
    let kind = case.get("kind").and_then(Value::as_str).unwrap_or("");
    let inp = case.get("input").cloned().unwrap_or(Value::Null);
    let s = |k: &str| inp.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    match kind {
        "json_dumps" => Value::String(sign::json_dumps(inp.get("value").unwrap_or(&Value::Null))),
        "sorted_json_stringify" => {
            Value::String(sign::sorted_json_stringify(inp.get("value").unwrap_or(&Value::Null)))
        }
        "encode_uri_component" => Value::String(sign::encode_uri_component(&s("value"))),
        "cal_sign" => Value::String(sign::cal_sign(&s("body"), &s("ts"), &s("rand"))),
        "crypto" => {
            let op = s("op");
            if op == "pkcs7_pad_hex" {
                let data = hex::decode(s("dataHex")).unwrap_or_default();
                let size = inp.get("size").and_then(Value::as_u64).unwrap_or(16) as usize;
                return Value::String(hex::encode(crypto::pkcs7_pad(&data, size)));
            }
            let key = hex::decode(s("keyHex")).unwrap_or_default();
            let res = match op.as_str() {
                "aes_cbc_encrypt_hex" | "share_cbc_encrypt_hex" => {
                    let plain = hex::decode(s("plainHex")).unwrap_or_default();
                    let iv = hex::decode(s("ivHex")).unwrap_or_default();
                    crypto::aes_cbc_encrypt(&plain, &key, &iv).map(hex::encode)
                }
                "aes_cbc_decrypt_hex" | "share_cbc_decrypt_hex" => {
                    let cipher = hex::decode(s("cipherHex")).unwrap_or_default();
                    let iv = hex::decode(s("ivHex")).unwrap_or_default();
                    crypto::aes_cbc_decrypt(&cipher, &key, &iv).map(hex::encode)
                }
                "aes_ecb_decrypt_hex" => {
                    let cipher = hex::decode(s("cipherHex")).unwrap_or_default();
                    crypto::aes_ecb_decrypt(&cipher, &key).map(hex::encode)
                }
                _ => Err("未知 crypto op".to_string()),
            };
            Value::String(res.unwrap_or_else(|e| format!("ERR:{e}")))
        }
        "auth_codec" => match s("op").as_str() {
            "make_auth" => Value::String(sign::make_auth(&s("account"), &s("token"))),
            "auth_account" => Value::String(sign::auth_account(&s("auth"))),
            "auth_expiry_ms" => match sign::auth_expiry_ms(&s("auth")) {
                Some(v) => json!(v),
                None => Value::Null,
            },
            _ => Value::Null,
        },
        "merge_cookies" => {
            let existing = s("existing");
            let set_cookies: Vec<String> = inp
                .get("setCookies")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            Value::String(json_ext::merge_cookie_header(&existing, &set_cookies))
        }
        "signed_headers_structure" => {
            let headers = sign::signed_headers(
                &s("authorization"),
                &s("type"),
                &s("client_type"),
                &s("body"),
            );
            Value::Object(serde_json::Map::from_iter([
                ("requiredHeaders".into(), Value::Object(headers.into_iter().map(|(k, v)| (k, Value::String(v))).collect())),
                ("dynamicHeaders".into(), json!(["Mcloud-Sign"])),
                ("contentTypeExcluded".into(), Value::Bool(true)),
            ]))
        }
        "login_extract" => {
            let cookies = json_ext::value_to_string_map(inp.get("cookies"));
            let local_storages = inp
                .get("localStorages")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(|v| json_ext::value_to_string_map(Some(v))).collect())
                .unwrap_or_else(Vec::new);
            let out: Vec<Value> = login_extract::extract_candidates(&cookies, &local_storages)
                .into_iter()
                .map(|(a, acct, src)| json!([a, acct, src]))
                .collect();
            Value::Array(out)
        }
        "link_expiration_bounds" => {
            let ttl = sign::link_expiration_at(&s("url"), chrono::Utc::now().timestamp());
            Value::from(ttl)
        }
        _ => Value::Null,
    }
}
