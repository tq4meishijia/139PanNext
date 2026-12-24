use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

pub struct Aria2RpcClient {
    pub client: reqwest::Client,
    pub url: String,
    pub secret: String,
    pub next_id: AtomicU64,
}

impl Aria2RpcClient {
    pub fn new(port: u16, secret: &str) -> Self {
        Self {
            client: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .expect("build aria2 rpc client"),
            url: format!("http://127.0.0.1:{port}/jsonrpc"),
            secret: secret.to_string(),
            next_id: AtomicU64::new(1),
        }
    }

    pub async fn call_with_timeout(&self, method: &str, params: Vec<Value>, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst).to_string();
        let full_method = normalize_method(method);
        let method = full_method.as_str();
        let mut full_params = Vec::with_capacity(params.len() + 1);
        if !method.starts_with("system.") {
            full_params.push(json!(format!("token:{}", self.secret)));
        }
        full_params.extend(params);
        let body = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": full_params});
        let resp = self.client.post(&self.url).timeout(timeout).json(&body).send().await
            .map_err(|e| {
                if e.is_timeout() { "aria2 RPC 请求超时".to_string() } else { "无法连接 aria2 RPC 服务".to_string() }
            })?;
        let status = resp.status();
        let obj: Value = resp.json().await.map_err(|_| format!("aria2 RPC 响应非 JSON（HTTP {}）", status.as_u16()))?;
        if let Some(err) = obj.get("error").filter(|v| !v.is_null()) {
            let msg = err.get("message").and_then(Value::as_str).unwrap_or("RPC 调用失败");
            let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
            if msg.contains("Unauthorized") {
                return Err("aria2 RPC 鉴权失败（rpc-secret 不匹配）".into());
            }
            return Err(format!("aria2 RPC 错误 ({code}): {msg}"));
        }
        Ok(obj.get("result").cloned().unwrap_or(Value::Null))
    }

    pub async fn call(&self, method: &str, params: Vec<Value>) -> Result<Value, String> {
        self.call_with_timeout(method, params, Duration::from_secs(5)).await
    }

    pub async fn multicall(&self, calls: &[(&str, Vec<Value>)]) -> Result<Vec<Value>, String> {
        let mut inner = Vec::with_capacity(calls.len());
        for (method, args) in calls {
            let mut p = Vec::with_capacity(args.len() + 1);
            if !method.starts_with("system.") {
                p.push(json!(format!("token:{}", self.secret)));
            }
            p.extend(args.clone());
            let full_method = normalize_method(method);
            inner.push(json!({"methodName": full_method, "params": p}));
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst).to_string();
        let body = json!({
            "jsonrpc": "2.0", "id": id, "method": "system.multicall",
            "params": [inner]
        });
        let resp = self.client.post(&self.url).timeout(Duration::from_secs(5)).json(&body).send().await
            .map_err(|_| "无法连接 aria2 RPC 服务".to_string())?;
        let obj: Value = resp.json().await.map_err(|_| "aria2 multicall 响应非 JSON".to_string())?;
        if let Some(err) = obj.get("error").filter(|v| !v.is_null()) {
            let msg = err.get("message").and_then(Value::as_str).unwrap_or("multicall 失败");
            return Err(format!("aria2 multicall 错误：{msg}"));
        }
        let mut arr = obj.get("result").and_then(Value::as_array).cloned().unwrap_or_default();
        if arr.len() == 1 {
            if let Some(inner_arr) = arr[0].as_array().cloned() {
                arr = inner_arr;
            }
        }
        Ok(arr.into_iter().map(|item| {
            if let Value::Array(mut a) = item {
                if !a.is_empty() { a.remove(0) } else { Value::Null }
            } else {
                item
            }
        }).collect())
    }

    pub async fn get_version(&self) -> Result<String, String> {
        let r = self.call("getVersion", vec![]).await?;
        Ok(r.get("version").and_then(Value::as_str).unwrap_or("").to_string())
    }

    pub async fn add_uri(&self, uri: &str, options: Value) -> Result<String, String> {
        let r = self.call("addUri", vec![json!([uri]), options]).await?;
        r.as_str().map(str::to_string).ok_or_else(|| "aria2 addUri 未返回 gid".to_string())
    }
}

fn normalize_method(m: &str) -> String {
    if m.contains('.') { m.to_string() } else { format!("aria2.{m}") }
}
