use std::path::PathBuf;

use indexmap::IndexMap;
use pannext_lib::credential::{
    delete_credential_at, load_credential_from, read_legacy_config_at, save_credential_to, StoredCredential,
};
use pannext_lib::path_utils::{sanitize_download_name, validate_dir_common};
use pannext_lib::protocol::json_ext::{merge_cookie_header, url_decode};
use pannext_lib::protocol::login_extract::{extract_candidates, extract_candidates_enhanced};
use pannext_lib::protocol::sign::link_expiration_at;
use pannext_lib::settings::{merge_transfer_settings, PersistedSettings};
use pannext_lib::types::TransferSettings;
use rand::Rng;

fn rand_u32() -> u32 {
    rand::rngs::OsRng.gen::<u32>()
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("pannext-{tag}-{}-{}", std::process::id(), rand_u32()));
    match std::fs::create_dir_all(&p) {
        Ok(()) => p,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            let fb = std::env::current_dir().unwrap().join(format!("pannext-{tag}-{}-{}", std::process::id(), rand_u32()));
            std::fs::create_dir_all(&fb).unwrap();
            fb
        }
        Err(e) => panic!("create test dir: {e}"),
    }
}

fn assert_clean_temp(p: &std::path::Path, prefix: &str) {
    assert!(p.file_name().unwrap().to_string_lossy().starts_with(prefix));
}

#[test]
fn dpapi_roundtrip_ciphertext_has_no_plaintext_and_tamper_fails() {
    let dir = temp_test_dir("dpapi");
    let synth_token = format!("SYNTHDPAPISECRETTOKEN{:012x}", rand_u32());
    let account = "13800138000";
    let auth = pannext_lib::protocol::sign::make_auth(account, &format!("{synth_token}|a|b|1893456000000"));
    let cred = StoredCredential {
        authorization: auth.clone(),
        mail_cookies: format!("Os_SSo_Sid=SSOSIDE{:x}; RMKEY=RMCKEYVALUE123456", rand_u32()),
        user_domain_id: "ud_12345".into(),
        account: account.into(),
    };
    let path = save_credential_to(&dir, &cred).expect("save credential");
    let raw = std::fs::read(&path).unwrap();
    assert!(!raw.is_empty());
    // 密文不含明文 ASCII、UTF-16LE 或其 base64 子串（≥16 字节窗口）
    for window in synth_token.as_bytes().windows(16) {
        assert!(!raw.windows(16).any(|w| w == window), "plaintext window leaked in ciphertext");
    }
    let utf16: Vec<u8> = auth.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    assert!(!raw.windows(16).any(|w| utf16.windows(16).any(|u| u == w)));
    let b64_tok = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, synth_token.as_bytes());
    assert!(!raw.windows(12).any(|w| b64_tok.as_bytes().windows(12).any(|u| u == w)));

    let loaded = load_credential_from(&dir).unwrap().unwrap();
    assert_eq!(loaded.authorization, auth);
    assert_eq!(loaded.mail_cookies, cred.mail_cookies);

    // 篡改任意字节后解密返回 Err 而不是旧数据
    let mut tampered = raw.clone();
    let idx = tampered.len() / 2;
    tampered[idx] ^= 0x55;
    std::fs::write(&path, &tampered).unwrap();
    assert!(load_credential_from(&dir).is_err());

    delete_credential_at(&dir).unwrap();
    assert!(!path.exists());
    assert!(load_credential_from(&dir).unwrap().is_none());
    assert_clean_temp(&dir, "pannext-dpapi-");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn legacy_config_read_only_and_error_codes() {
    let dir = temp_test_dir("legacy");
    let legacy = dir.join(".cmcc139.json");
    std::fs::write(&legacy, r#"{"authorization":"abc","mail_cookies":"Os_SSo_Sid=x"}"#.as_bytes()).unwrap();
    let meta_before = std::fs::metadata(&legacy).unwrap();
    let v = read_legacy_config_at(&legacy).unwrap();
    assert_eq!(v["authorization"], "abc");
    let meta_after = std::fs::metadata(&legacy).unwrap();
    assert_eq!(meta_before.modified().unwrap(), meta_after.modified().unwrap());
    assert_eq!(meta_before.len(), meta_after.len());

    let missing = dir.join("not-exists.json");
    assert!(read_legacy_config_at(&missing).unwrap_err().starts_with("ERR_NOT_FOUND:"));
    let bad = dir.join("bad.json");
    std::fs::write(&bad, b"{broken").unwrap();
    assert!(read_legacy_config_at(&bad).unwrap_err().starts_with("ERR_CONFIG:"));
    assert_clean_temp(&dir, "pannext-legacy-");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn download_dir_validation_boundaries_and_probe_cleanup() {
    let dir = temp_test_dir("dirvalid");
    let v = validate_dir_common(&format!("  \"{}\"  ", dir.display()));
    assert!(v.valid, "valid temp dir rejected: {:?}", v.error);
    assert!(v.writable);
    assert!(v.free_bytes.is_some());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "probe file must be cleaned up");

    for bad in ["", "   ", "foo\\bar", "C:foo", "NUL", r"C:/NUL", r"D:/CON.txt", r"E:/test.", r"E:/test "] {
        let res = validate_dir_common(bad);
        assert!(!res.valid, "expected invalid for {bad:?}, got {res:?}");
        assert!(res.error.is_some());
    }
    // 指向已存在的普通文件 -> invalid
    let f = dir.join("afile.txt");
    std::fs::write(&f, b"abc").unwrap();
    assert!(!validate_dir_common(&f.to_string_lossy()).valid);

    // set_download_dir 共用的 merge 函数在非法目录时不改变原设置
    let base = PersistedSettings { default_download_dir: dir.to_string_lossy().to_string(), ..PersistedSettings::default() };
    let ts = TransferSettings { default_download_dir: "relative\\bad".into(), ..base.transfer_settings() };
    assert!(merge_transfer_settings(&base, &ts).is_err());
    assert_eq!(merge_transfer_settings(&base, &base.transfer_settings()).unwrap().default_download_dir, base.default_download_dir);

    // 并发 clamp
    let ts2 = TransferSettings { download_concurrency: 999, upload_concurrency: 0, default_download_dir: base.default_download_dir.clone(), max_upload_bps: 0, max_download_bps: 0, notify_on_complete: true };
    let m = merge_transfer_settings(&base, &ts2).unwrap();
    assert_eq!(m.download_concurrency, 32);
    assert_eq!(m.upload_concurrency, 1);

    assert_clean_temp(&dir, "pannext-dirvalid-");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn sanitize_download_name_handles_reserved_and_illegal() {
    assert_eq!(sanitize_download_name("CON.txt"), "_CON.txt");
    assert_eq!(sanitize_download_name("PRN"), "_PRN");
    let s = sanitize_download_name("a/b\\c:d*e?f\"g<h>i|j.txt");
    assert!(s.chars().all(|c| !"/\\:*?\"<>|".contains(c)));
    assert!(!sanitize_download_name("foo...").ends_with('.'));
    let long = format!("{}.pdf", "长".repeat(300));
    let clean = sanitize_download_name(&long);
    assert!(clean.chars().count() <= 180);
    assert!(clean.ends_with(".pdf"));
}

#[test]
fn login_extract_malformed_inputs_never_panic_and_cookie_merge_order() {
    let mut cookies = IndexMap::new();
    cookies.insert("authorization".to_string(), "Basic %%%invalid%%%".to_string());
    cookies.insert("ORCHES-C-TOKEN".to_string(), "Basic aGVsbG8".to_string());
    cookies.insert("ORCHES-I-ACCOUNT-ENCRYPT".to_string(), "%%%".to_string());
    cookies.insert("auth_token".to_string(), "cGM6L3o=".to_string());
    assert!(extract_candidates(&cookies, &[]).is_empty());

    let mut cookies2 = IndexMap::new();
    let non_utf8_b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, [0xff, 0xfe, 0xfd]);
    cookies2.insert("authorization".to_string(), format!("Basic {non_utf8_b64}"));
    assert!(extract_candidates(&cookies2, &[]).is_empty());

    // 原 extract 对 URL-encoded 按 Python 行为忽略；enhanced 附加候选放在原候选之后
    let auth = pannext_lib::protocol::sign::make_auth("13800138000", "SYNTH|a|b|1893456000000");
    let encoded = percent_encoding::utf8_percent_encode(&auth, percent_encoding::NON_ALPHANUMERIC).to_string();
    let mut cookies3 = IndexMap::new();
    cookies3.insert("authorization".to_string(), encoded.clone());
    assert!(extract_candidates(&cookies3, &[]).is_empty());
    let enhanced = extract_candidates_enhanced(&cookies3, &[]);
    assert_eq!(enhanced.len(), 1);
    assert_eq!(url_decode(&encoded), auth);

    let merged = merge_cookie_header(
        "a=1; b=; c=old",
        &["c=new; Path=/".into(), "b=; Path=/".into(), "d=4; Secure".into(), "e=; Path=/".into()],
    );
    assert_eq!(merged, "a=1; b=; c=new; d=4", "existing order preserved, empty set-cookie value ignored, existing empty b kept");
}

#[test]
fn link_expiration_clock_boundaries() {
    // 2023-11-14 22:13:20 UTC == 1700000000
    let ts = "20231114T221320Z";
    // signed + expires - now - 60
    assert_eq!(link_expiration_at(&format!("https://x.test/a?X-Amz-Date={ts}&X-Amz-Expires=600"), 1_700_000_100), 440.0);
    assert_eq!(link_expiration_at(&format!("https://x.test/a?X-Amz-Date={ts}&X-Amz-Expires=660"), 1_700_000_000), 600.0);
    assert_eq!(link_expiration_at(&format!("https://x.test/a?X-Amz-Date={ts}&X-Amz-Expires=60"), 1_700_000_000), 0.0);
    assert_eq!(link_expiration_at(&format!("https://x.test/a?X-Amz-Date={ts}&X-Amz-Expires=-10"), 1_700_000_000), 0.0);
    assert_eq!(link_expiration_at("https://x.test/a", 1_700_000_000), 840.0);
}
