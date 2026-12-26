use std::path::{Path, PathBuf};

use crate::types::DownloadDirValidation;

const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL",
    "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
    "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

pub fn is_reserved_name(seg: &str) -> bool {
    let base = sanitize_device_stem(seg);
    RESERVED_NAMES.contains(&base.as_str())
}

fn sanitize_device_stem(seg: &str) -> String {
    seg.split('.').next().unwrap_or(seg).trim().to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::{is_reserved_name, sanitize_device_stem};

    #[test]
    fn reserved_name_check_trims_whitespace_before_dot() {
        assert_eq!(sanitize_device_stem("  CON .txt"), "CON");
        assert!(is_reserved_name("  CON .txt"));
        assert!(is_reserved_name("nul"));
        assert!(!is_reserved_name("CONSOLE.txt"));
    }
}

pub fn is_invalid_path_char(c: char) -> bool {
    matches!(c, '<' | '>' | '"' | '|' | '?' | '*') || (c as u32) < 32
}

pub fn normalize_dir_input(raw: &str) -> String {
    let mut s = raw.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
    if s.contains('/') {
        s = s.replace('/', "\\");
    }
    if s.len() >= 4 && s[..4].eq_ignore_ascii_case("file") {
        // 不特殊处理非盘符长前缀
    }
    s
}

pub fn check_dir_rules(raw: &str) -> Result<String, String> {
    let norm = normalize_dir_input(raw);
    if norm.is_empty() {
        return Err("下载目录不能为空".into());
    }
    let chars: Vec<(usize, char)> = norm.chars().enumerate().collect();
    for (idx, c) in chars {
        if is_invalid_path_char(c) {
            return Err(format!("目录包含非法字符：{c}"));
        }
        if c == ':' {
            let is_drive_colon = idx == 1 && norm.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false);
            if !is_drive_colon {
                return Err("目录中冒号仅允许出现在盘符后（如 D:\\）".into());
            }
        }
    }
    let p = Path::new(&norm);
    if !p.is_absolute() {
        return Err("请输入绝对路径（例如 D:\\Downloads）".into());
    }
    for seg in norm.split('\\') {
        if seg.is_empty() || seg.ends_with(':') {
            continue;
        }
        if seg.ends_with(' ') || seg.ends_with('.') {
            return Err("目录名不能以空格或点号结尾".into());
        }
        let leaf_stem = seg.split('.').next().unwrap_or(seg);
        if RESERVED_NAMES.contains(&leaf_stem.to_uppercase().as_str()) || is_reserved_name(seg) {
            return Err(format!("目录名使用了系统保留设备名：{seg}"));
        }
    }
    Ok(norm)
}

pub fn validate_dir_common(raw: &str) -> DownloadDirValidation {
    let norm = match check_dir_rules(raw) {
        Ok(n) => n,
        Err(e) => return invalid_result(raw, false, e),
    };
    let path = PathBuf::from(&norm);
    if path.exists() {
        if !path.is_dir() {
            return invalid_result(&norm, false, "目标路径已存在但不是文件夹");
        }
    } else if let Err(e) = std::fs::create_dir_all(&path) {
        return invalid_result(&norm, true, format!("无法创建目录：{e}"));
    }
    let probe = path.join(format!(".pannext-wtest-{}-{}.tmp", std::process::id(), rand_suffix()));
    let write_res: Result<(), String> = (|| {
        use std::io::Write;
        let mut f = std::fs::File::create(&probe).map_err(|e| format!("创建探针文件失败（权限不足？）：{e}"))?;
        f.write_all(&[b'P'; 32]).map_err(|e| format!("写入探针数据失败：{e}"))?;
        f.flush().map_err(|e| format!("刷新探针文件失败：{e}"))?;
        Ok(())
    })();
    let cleanup_res = std::fs::remove_file(&probe);
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&probe);
        return invalid_result(&norm, true, format!("路径不可写（{e}）"));
    }
    if cleanup_res.is_err() {
        return invalid_result(&norm, true, "探针文件清理失败，请检查目录权限");
    }
    let free = free_disk_space(&path);
    DownloadDirValidation {
        valid: true,
        normalized_path: path.to_string_lossy().to_string(),
        writable: true,
        free_bytes: free,
        error: None,
    }
}

fn invalid_result(raw: &str, writable_attempted: bool, err: impl Into<String>) -> DownloadDirValidation {
    DownloadDirValidation {
        valid: false,
        normalized_path: raw.trim().to_string(),
        writable: false,
        free_bytes: None,
        error: Some(if writable_attempted { err.into() } else { err.into() }),
    }
}

fn rand_suffix() -> String {
    use rand::Rng;
    format!("{:08x}", rand::rngs::OsRng.gen::<u32>())
}

#[cfg(target_os = "windows")]
fn free_disk_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free_bytes: u64 = 0;
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_bytes as *mut u64,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok != 0 { Some(free_bytes) } else { None }
}

#[cfg(not(target_os = "windows"))]
fn free_disk_space(_path: &Path) -> Option<u64> { None }

/// 清洗下载文件名：非法字符与控制符替换 '_'，去尾点/空格，保留名加前缀，空名回退，长度 ≤180 保扩展名。
pub fn sanitize_download_name(name: &str) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || (c as u32) < 32 { '_' } else { c })
        .collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() || s == "." || s == ".." {
        s = "download".into();
    }
    let stem = sanitize_device_stem(&s);
    if RESERVED_NAMES.contains(&stem.as_str()) {
        s = format!("_{s}");
    }
    if s.chars().count() > 180 {
        let ext = s.rfind('.').filter(|pos| s.len() - pos <= 20).map(|pos| &s[pos..]).unwrap_or("");
        let ext_len = ext.chars().count();
        let keep = 180usize.saturating_sub(ext_len);
        let head: String = s.chars().take(keep).collect();
        s = format!("{head}{ext}");
        s = s.trim_end_matches(['.', ' ']).to_string();
    }
    s
}

pub fn unique_download_name(dir: &Path, desired: &str) -> String {
    let clean = sanitize_download_name(desired);
    let full = dir.join(&clean);
    let aria2 = dir.join(format!("{clean}.aria2"));
    if !full.exists() && !aria2.exists() {
        return clean;
    }
    let (stem, ext) = match clean.rfind('.') {
        Some(i) if i > 0 => (clean[..i].to_string(), clean[i..].to_string()),
        _ => (clean.clone(), String::new()),
    };
    for n in 1..10000 {
        let cand = format!("{stem} ({n}){ext}");
        if !dir.join(&cand).exists() && !dir.join(format!("{cand}.aria2")).exists() {
            return cand;
        }
    }
    format!("{stem}_{}{ext}", rand_suffix())
}

pub fn is_path_under(child: &Path, parent: &Path) -> bool {
    child.starts_with(parent)
}
