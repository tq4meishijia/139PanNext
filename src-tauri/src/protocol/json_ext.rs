use indexmap::IndexMap;
use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};

pub fn merge_cookie_header(existing: &str, set_cookies: &[String]) -> String {
    let mut jar: IndexMap<String, String> = IndexMap::new();
    for part in existing.split(';') {
        let p = part.trim();
        if let Some((k, v)) = p.split_once('=') {
            if !k.is_empty() {
                jar.insert(k.to_string(), v.to_string());
            }
        }
    }
    for raw in set_cookies {
        let first = raw.split(';').next().unwrap_or("").trim();
        if let Some((k, v)) = first.split_once('=') {
            if !k.is_empty() && !v.is_empty() {
                jar.insert(k.to_string(), v.to_string());
            }
        }
    }
    jar.into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
}

pub fn cookie_dict(cookie_str: &str) -> IndexMap<String, String> {
    let mut out = IndexMap::new();
    for part in cookie_str.split(';') {
        if let Some((k, v)) = part.trim().split_once('=') {
            out.insert(k.to_string(), v.to_string());
        }
    }
    out
}

pub fn mail_xml_field(name: &str, value: &str) -> String {
    let name_esc = xml_escape(name);
    let value_esc = xml_escape(value);
    format!("<string name=\"{name_esc}\">{value_esc}</string>")
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[derive(Debug, Default, Clone)]
pub struct MailResponse {
    pub code: String,
    pub summary: String,
    pub login_success_url: String,
}

pub fn parse_mail_response(body: &[u8]) -> MailResponse {
    let text = String::from_utf8_lossy(body);
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) {
        let get = |k: &str| map.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        return MailResponse {
            code: get("code"),
            summary: get("summary"),
            login_success_url: get("loginSuccessUrl"),
        };
    }
    let pick = |key: &str| -> String {
        let re = regex::Regex::new(&format!(r#"['"]?{key}['"]?\s*:\s*['"]([^'"]+)"#)).unwrap();
        re.captures(&text).map(|c| c[1].to_string()).unwrap_or_default()
    };
    MailResponse {
        code: pick("code"),
        summary: pick("summary"),
        login_success_url: pick("loginSuccessUrl"),
    }
}

pub fn value_to_string_map(v: Option<&Value>) -> IndexMap<String, String> {
    let mut out = IndexMap::new();
    if let Some(Value::Object(m)) = v {
        for (k, val) in m {
            if let Some(s) = val.as_str() {
                out.insert(k.clone(), s.to_string());
            }
        }
    }
    out
}

pub fn url_decode(s: &str) -> String {
    percent_decode_str(s).decode_utf8_lossy().into_owned()
}

pub fn v_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

pub fn v_u64(v: Option<&Value>) -> u64 {
    match v {
        Some(Value::Number(n)) => n.as_u64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as u64),
        Some(Value::String(s)) => s.trim().parse::<u64>().unwrap_or(0),
        _ => 0,
    }
}

pub fn v_f64(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    }
}

pub fn v_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(s)) => !s.is_empty(),
        _ => false,
    }
}

pub fn obj_get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v.get(key) {
        Some(Value::Null) | None => None,
        x => x,
    }
}

pub fn data_or_empty(obj: &Value) -> &Value {
    static NULL: Value = Value::Null;
    match obj.get("data") {
        Some(Value::Object(_)) => obj.get("data").unwrap(),
        _ => &NULL,
    }
}

pub fn map_to_json(m: &IndexMap<String, String>) -> Map<String, Value> {
    m.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect()
}
