use serde_json::{json, Value};

use super::client::CmccClient;
use super::crypto::{aes_cbc_decrypt, aes_cbc_encrypt, aes_ecb_decrypt, b64_encode, rsa_encrypt_b64, sha1_hex};
use super::json_ext::{cookie_dict, mail_xml_field, merge_cookie_header, parse_mail_response, v_str};
use super::sign::{form_urlencode_py, make_auth};
use super::{
    sms_scene, ApiError, ApiErrorKind, KEY_HEX_1, KEY_HEX_2, MAIL_ARTIFACT_URL, MAIL_PASSWORD_URL,
    MAIL_SMS_URL, REFRESH_TOKEN_URL, SSO_LOGIN_URL, UA_BROWSER,
};

fn collect_set_cookies(headers: &reqwest::header::HeaderMap) -> Vec<String> {
    headers
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_string))
        .collect()
}

impl CmccClient {
    pub async fn refresh_token(&self) -> bool {
        let (auth, now) = {
            let d = self.data.read();
            (d.authorization.clone(), chrono::Local::now().timestamp_millis())
        };
        let Some(exp) = super::sign::auth_expiry_ms(&auth) else { return false };
        if exp - now > 15 * 24 * 3600 * 1000 {
            return true;
        }
        if exp < now {
            return false;
        }
        let Ok(inner_bytes) = super::crypto::b64decode_no_pad_fix(&auth) else { return false };
        let inner = String::from_utf8_lossy(&inner_bytes);
        let parts: Vec<&str> = inner.split(':').collect();
        if parts.len() < 3 {
            return false;
        }
        let xml = format!(
            "<root><token>{}</token><account>{}</account><clienttype>656</clienttype></root>",
            parts[2], parts[1]
        );
        let res = self.http.api
            .post(REFRESH_TOKEN_URL)
            .timeout(std::time::Duration::from_secs(30))
            .header("Content-Type", "application/xml")
            .header("Accept", "application/xml")
            .body(xml)
            .send()
            .await;
        let Ok(resp) = res else { return false };
        if resp.status().as_u16() != 200 {
            return false;
        }
        let body = resp.text().await.unwrap_or_default();
        let tag = |name: &str| -> String {
            regex::Regex::new(&format!("<{name}>([^<]+)</{name}>")).unwrap()
                .captures(&body).map(|c| c[1].to_string()).unwrap_or_default()
        };
        if tag("return") == "0" && !tag("token").is_empty() {
            let mut d = self.data.write();
            let account = parts[1].to_string();
            d.authorization = make_auth(&account, &tag("token"));
            d.account = account;
            true
        } else {
            false
        }
    }

    pub async fn send_sms(&self, risk_code: &str, username: &str) -> Result<(), ApiError> {
        let Some(scene) = sms_scene(risk_code) else {
            return Err(ApiError::new(ApiErrorKind::SmsSend, format!("不支持短信验证的风控码：{risk_code}")));
        };
        let mail_cookies = self.data.read().mail_cookies.clone();
        let login_name = rsa_encrypt_b64(username).map_err(|e| ApiError::new(ApiErrorKind::SmsSend, e))?;
        let xml = format!(
            "<object>{}{}{}{}{}{}{}{}{}{}</object>",
            mail_xml_field("loginName", &login_name),
            mail_xml_field("fv", "4"),
            mail_xml_field("clientId", "1003"),
            mail_xml_field("eMode", "1"),
            mail_xml_field("loginFailureUrl", ""),
            mail_xml_field("loginSuccessUrl", ""),
            mail_xml_field("verifyCode", ""),
            mail_xml_field("version", "1.0"),
            mail_xml_field("scene", &scene.to_string()),
            "",
        );
        let url = format!("{MAIL_SMS_URL}?func=login%3AsendSmsCodeByScene&cguid={}", super::now_ms());
        let resp = self.http.api.post(&url)
            .timeout(std::time::Duration::from_secs(30))
            .header("Cookie", &mail_cookies)
            .header("Content-Type", "application/xml; charset=utf-8")
            .header("Accept-Encoding", "identity")
            .header("User-Agent", "okhttp/4.12.0")
            .body(xml)
            .send().await.map_err(|_| ApiError::new(ApiErrorKind::Network, "发送短信请求网络失败"))?;
        let set_cookies = collect_set_cookies(resp.headers());
        let raw = resp.bytes().await.unwrap_or_default();
        {
            let mut d = self.data.write();
            d.mail_cookies = merge_cookie_header(&d.mail_cookies, &set_cookies);
        }
        let parsed = parse_mail_response(&raw);
        if parsed.code != "S_OK" {
            return Err(ApiError::new(ApiErrorKind::SmsSend, format!("发送短信失败：code={} summary={}", parsed.code, parsed.summary)));
        }
        Ok(())
    }

    pub async fn verify_sms(&self, risk_code: &str, sms_code: &str, username: &str) -> Result<String, ApiError> {
        if sms_scene(risk_code).is_none() {
            return Err(ApiError::business(format!("不支持短信验证的风控码：{risk_code}")));
        }
        let mail_cookies = self.data.read().mail_cookies.clone();
        let login_name = rsa_encrypt_b64(username).map_err(ApiError::business)?;
        let pwd_field = if risk_code == "MW0016" { mail_xml_field("pwdType", "1") } else { String::new() };
        let xml = format!(
            "<object>{}{}{}{}{}{}{}{}{}{}{}{}{}</object>",
            mail_xml_field("clientId", "1003"),
            mail_xml_field("version", "4"),
            mail_xml_field("loginType", "0"),
            mail_xml_field("authType", "2"),
            mail_xml_field("loginName", &login_name),
            mail_xml_field("eMode", "1"),
            mail_xml_field("loginPassword", &sha1_hex(format!("fetion.com.cn:{sms_code}").as_bytes())),
            mail_xml_field("createAutoLoginSecretKey", "1"),
            mail_xml_field("verifyCode", ""),
            mail_xml_field("verifyAgentId", ""),
            mail_xml_field("reqFrom", "3"),
            mail_xml_field("needWCookie", "1"),
            pwd_field,
        );
        let url = format!("{MAIL_SMS_URL}?func=%2Flogin%2Finlogin.action&cguid={}", super::now_ms());
        let resp = self.http.api.post(&url)
            .timeout(std::time::Duration::from_secs(30))
            .header("Cookie", &mail_cookies)
            .header("Content-Type", "application/xml; charset=utf-8")
            .header("Accept-Encoding", "identity")
            .header("User-Agent", "okhttp/4.12.0")
            .body(xml)
            .send().await.map_err(|_| ApiError::new(ApiErrorKind::Network, "短信校验网络失败"))?;
        let set_cookies = collect_set_cookies(resp.headers());
        let raw = resp.bytes().await.unwrap_or_default();
        {
            let mut d = self.data.write();
            d.mail_cookies = merge_cookie_header(&d.mail_cookies, &set_cookies);
        }
        let parsed = parse_mail_response(&raw);
        if parsed.code != "S_OK" {
            return Err(ApiError::business(format!("短信校验失败：code={} summary={}", parsed.code, parsed.summary)));
        }
        let jar = cookie_dict(&self.data.read().mail_cookies);
        let mut sid = String::new();
        let succ = if !parsed.login_success_url.is_empty() { parsed.login_success_url } else { jar.get("Os_SSo_Sid").cloned().unwrap_or_default() };
        if let Some((_, q)) = succ.split_once('?') {
            for pair in q.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    if k == "sid" { sid = super::json_ext::url_decode(v); break; }
                }
            }
        } else {
            sid = succ;
        }
        if sid.is_empty() {
            sid = jar.get("sid").cloned().unwrap_or_default();
        }
        if sid.is_empty() {
            return Err(ApiError::business("短信校验成功但未获取到 sid"));
        }
        Ok(sid)
    }
}

impl CmccClient {
    pub async fn step1_password_login(&self, username: &str, password: &str, sms_code: Option<&str>) -> Result<String, ApiError> {
        let mail_cookies = self.data.read().mail_cookies.clone();
        let referer = format!(
            "https://mail.10086.cn/default.html?&s=1&v=0&u={}&m=1&ec=S001&resource=indexLogin&clientid=1003&auto=on&cguid={}&mtime=45",
            b64_encode(username.as_bytes()), super::now_ms()
        );
        let form = form_urlencode_py(&[
            ("UserName", username),
            ("passOld", ""),
            ("auto", "on"),
            ("Password", &sha1_hex(format!("fetion.com.cn:{password}").as_bytes())),
            ("webIndexPagePwdLogin", "1"),
            ("pwdType", "1"),
            ("clientId", "1003"),
            ("authType", "2"),
        ]);
        let resp = self.http.mail_no_redirect.post(MAIL_PASSWORD_URL)
            .timeout(std::time::Duration::from_secs(30))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Origin", "https://mail.10086.cn")
            .header("Referer", referer)
            .header("Cookie", &mail_cookies)
            .header("User-Agent", UA_BROWSER)
            .body(form)
            .send().await.map_err(|e| {
                if e.is_timeout() { ApiError::new(ApiErrorKind::Network, "邮箱登录请求超时") } else { ApiError::new(ApiErrorKind::Network, "邮箱登录网络连接失败") }
            })?;
        let status = resp.status().as_u16();
        let set_cookies = collect_set_cookies(resp.headers());
        let location = resp.headers().get("Location").or_else(|| resp.headers().get("location"))
            .and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        {
            let mut d = self.data.write();
            d.mail_cookies = merge_cookie_header(&d.mail_cookies, &set_cookies);
        }
        let _ = status;
        if !location.is_empty() {
            let ec = query_param(&location, "ec");
            if !ec.is_empty() {
                if sms_scene(&ec).is_none() {
                    return Err(ApiError::business(format!("139 邮箱触发未知风控：{ec}")));
                }
                if sms_code.map(str::trim).unwrap_or("").is_empty() {
                    self.send_sms(&ec, username).await?;
                    return Err(ApiError::new(ApiErrorKind::SmsRequired(ec), ""));
                }
                return self.verify_sms(&ec, sms_code.unwrap_or("").trim(), username).await;
            }
            let sid = query_param(&location, "sid");
            if !sid.is_empty() {
                return Ok(sid);
            }
        }
        let jar = cookie_dict(&self.data.read().mail_cookies);
        let sid = jar.get("Os_SSo_Sid").filter(|s| !s.is_empty()).or_else(|| jar.get("sid").filter(|s| !s.is_empty())).cloned();
        sid.ok_or_else(|| ApiError::business("登录未返回 sid（可能触发图形验证码，请改用浏览器登录）"))
    }

    pub async fn step2_get_artifact(&self, sid: &str) -> Result<String, ApiError> {
        let rmkey = cookie_dict(&self.data.read().mail_cookies).get("RMKEY").cloned().unwrap_or_default();
        if rmkey.is_empty() {
            return Err(ApiError::business("mail_cookies 缺少 RMKEY"));
        }
        let func = encode_func("umc:getArtifact");
        let url = format!("{MAIL_ARTIFACT_URL}?func={func}&sid={}&cguid={}", super::sign::encode_uri_component(sid), super::now_ms());
        let resp = self.http.api.post(&url)
            .timeout(std::time::Duration::from_secs(30))
            .header("Cookie", format!("RMKEY={rmkey}"))
            .header("Content-Type", "text/xml; charset=utf-8")
            .header("Accept-Encoding", "identity")
            .header("User-Agent", "okhttp/4.12.0")
            .body(Vec::new())
            .send().await.map_err(|_| ApiError::new(ApiErrorKind::Network, "获取票据请求网络失败"))?;
        let raw = resp.bytes().await.unwrap_or_default();
        let obj: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        let dycpwd = v_str(obj.get("var").and_then(|v| v.get("artifact")));
        if dycpwd.is_empty() {
            Err(ApiError::business("换取 artifact 失败"))
        } else {
            Ok(dycpwd)
        }
    }

    pub async fn encrypted_post_raw(
        &self,
        url: &str,
        body: &Value,
        headers: Vec<(String, String)>,
        key_hex: &str,
    ) -> Result<Vec<u8>, ApiError> {
        let key = hex::decode(key_hex).map_err(|_| ApiError::business("加密密钥格式错误"))?;
        let mut iv = [0u8; 16];
        use rand::RngCore;
        rand::rngs::OsRng.fill_bytes(&mut iv);
        let plain = super::sign::sorted_json_stringify(body).into_bytes();
        let cipher = aes_cbc_encrypt(&plain, &key, &iv).map_err(ApiError::business)?;
        let mut pack = Vec::with_capacity(16 + cipher.len());
        pack.extend_from_slice(&iv);
        pack.extend_from_slice(&cipher);
        let payload = b64_encode(&pack);
        let mut req = self.http.api.post(url)
            .timeout(std::time::Duration::from_secs(30))
            .body(payload.into_bytes());
        for (k, v) in &headers {
            req = req.header(k, v);
        }
        let resp = req.send().await.map_err(|_| ApiError::new(ApiErrorKind::Network, "加密请求网络失败"))?;
        let status = resp.status().as_u16();
        let raw = resp.bytes().await.unwrap_or_default();
        if status != 200 {
            return Err(ApiError::business(format!("加密请求失败 HTTP {status}")));
        }
        let text = String::from_utf8_lossy(&raw).trim().to_string();
        if text.starts_with('{') {
            return Ok(text.into_bytes());
        }
        let decoded = super::crypto::b64decode_py(&text).map_err(|_| ApiError::business("加密响应 base64 解码失败"))?;
        if decoded.len() < 16 {
            return Err(ApiError::business("加密响应长度异常"));
        }
        aes_cbc_decrypt(&decoded[16..], &key, &decoded[..16]).map_err(ApiError::business)
    }

    pub async fn step3_third_party_login(&self, username: &str, dycpwd: &str) -> Result<(), ApiError> {
        let body = json!({
            "clientkey_decrypt": "l3TryM&Q+X7@dzwk)qP",
            "clienttype": "886",
            "cpid": "507",
            "dycpwd": dycpwd,
            "extInfo": {"ifOpenAccount": "0"},
            "loginMode": "0",
            "msisdn": username,
            "pintype": "13",
            "secinfo": sha1_hex(format!("fetion.com.cn:{dycpwd}").as_bytes()).to_uppercase(),
            "version": "20250901",
        });
        let headers = vec![
            ("hcy-cool-flag".into(), "1".into()),
            ("x-huawei-channelSrc".into(), "10246600".into()),
            ("x-sdk-channelSrc".into(), "".into()),
            ("x-MM-Source".into(), "0".into()),
            ("x-UserAgent".into(), "android|23116PN5BC|android15|1.2.6|||1440x3200|10246600".into()),
            ("x-DeviceInfo".into(), "4|127.0.0.1|5|1.2.6|Xiaomi|23116PN5BC||02-00-00-00-00-00|android 15|1440x3200|android|||".into()),
            ("Content-Type".into(), "text/plain;charset=UTF-8".into()),
            ("Accept-Encoding".into(), "identity".into()),
            ("User-Agent".into(), "okhttp/3.12.2".into()),
        ];
        let layer1 = self.encrypted_post_raw(SSO_LOGIN_URL, &body, headers, KEY_HEX_1).await?;
        let obj1: Value = serde_json::from_slice(&layer1).map_err(|_| ApiError::business("thirdlogin 外层响应非 JSON"))?;
        let inner_hex = v_str(obj1.get("data"));
        if inner_hex.is_empty() {
            return Err(ApiError::business("thirdlogin 缺少 data"));
        }
        let key2 = hex::decode(KEY_HEX_2).unwrap_or_default();
        let ct2 = hex::decode(&inner_hex).map_err(|_| ApiError::business("thirdlogin 内层密文 hex 非法"))?;
        let final_bytes = aes_ecb_decrypt(&ct2, &key2).map_err(ApiError::business)?;
        let obj: Value = serde_json::from_slice(&final_bytes).map_err(|_| ApiError::business("thirdlogin 内层响应非 JSON"))?;
        let auth_token = v_str(obj.get("authToken"));
        let account = v_str(obj.get("account"));
        if auth_token.is_empty() || account.is_empty() {
            return Err(ApiError::business("thirdlogin 未返回 authToken/account"));
        }
        let mut d = self.data.write();
        d.authorization = make_auth(&account, &auth_token);
        d.account = account;
        d.user_domain_id = v_str(obj.get("userDomainId"));
        Ok(())
    }

    pub async fn fast_login_with_cookies(&self) -> bool {
        let (mail_cookies, account) = {
            let d = self.data.read();
            (d.mail_cookies.clone(), if !d.account.is_empty() { d.account.clone() } else { d.username.clone() })
        };
        let jar = cookie_dict(&mail_cookies);
        let sid = jar.get("Os_SSo_Sid").filter(|s| !s.is_empty()).or_else(|| jar.get("sid").filter(|s| !s.is_empty())).cloned();
        let Some(sid) = sid else { return false };
        if !jar.contains_key("RMKEY") { return false; }
        let Ok(dycpwd) = self.step2_get_artifact(&sid).await else { return false };
        self.step3_third_party_login(&account, &dycpwd).await.is_ok()
    }

    pub async fn login_with_password_flow(&self, username: &str, password: &str, sms_code: Option<&str>) -> Result<(), ApiError> {
        let sid = self.step1_password_login(username, password, sms_code).await?;
        let dycpwd = self.step2_get_artifact(&sid).await?;
        self.step3_third_party_login(username, &dycpwd).await?;
        self.data.write().username = username.to_string();
        Ok(())
    }

    pub async fn login_with_mail_cookies_flow(&self, mail_cookies: &str) -> Result<(), ApiError> {
        if mail_cookies.trim().is_empty() {
            return Err(ApiError::new(ApiErrorKind::AuthCookie, "mail_cookies 不能为空"));
        }
        {
            self.data.write().mail_cookies = mail_cookies.trim().to_string();
        }
        if !self.fast_login_with_cookies().await {
            return Err(ApiError::new(ApiErrorKind::AuthCookie, "Cookie 快登失败：sid/RMKEY 无效或已过期"));
        }
        Ok(())
    }

    pub async fn refresh_session_flow(&self) -> Result<(), ApiError> {
        {
            let domain = self.domain_type();
            let has_auth = self.is_logged_in();
            if domain != "share" {
                if !has_auth {
                    if !self.fast_login_with_cookies().await {
                        return Err(ApiError::new(ApiErrorKind::Auth, "当前未登录且 Cookie 快登失败，请重新登录"));
                    }
                } else if !self.refresh_token().await {
                    if !self.fast_login_with_cookies().await {
                        return Err(ApiError::new(ApiErrorKind::AuthExpired, "登录凭证已过期且自动刷新失败，请重新登录"));
                    }
                }
            }
        }
        self.route_policy().await?;
        if !self.user_domain_id().is_empty() {
            let _ = self.quota().await;
        }
        Ok(())
    }
}

fn query_param(url_str: &str, key: &str) -> String {
    if let Ok(u) = url::Url::parse(url_str) {
        for (k, v) in u.query_pairs() {
            if k == key { return v.to_string(); }
        }
        return String::new();
    }
    url_str.split_once('?').map(|(_, q)| {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == key { return super::json_ext::url_decode(v); }
            }
        }
        String::new()
    }).unwrap_or_default()
}

fn encode_func(s: &str) -> String {
    super::sign::encode_uri_component(s)
}
