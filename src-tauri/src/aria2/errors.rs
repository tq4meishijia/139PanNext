pub fn map_aria2_error(code: &str, raw_msg: &str) -> String {
    let msg = raw_msg.to_lowercase();
    match code {
        "1" => "下载遇到未知错误，请点击重试".into(),
        "2" => "下载超时（2），请检查网络后重试".into(),
        "3" => "资源大小或元数据错误，链接可能已失效".into(),
        "4" => "文件已被重命名规则占用，请重试".into(),
        "5" => "浏览器/远程主机拒绝下载（DNS 解析失败），请检查网络".into(),
        "6" => "指定的下载目录不可写或不存在".into(),
        "7" => "磁盘空间不足或磁盘写入失败，请清理磁盘或更换下载目录".into(),
        "8" => "远程服务器不支持断点续传，请点击重试重新下载".into(),
        "9" => "下载尝试次数过多仍未成功，请稍后重试".into(),
        "10" => "分片服务器连接失败，请稍后重试".into(),
        "11" => "HTTP 服务器不支持当前请求范围（断点续传受限）".into(),
        "12" => "远程服务器响应异常，请点击重试".into(),
        "13" => "文件大小不匹配，请点击重试重新下载".into(),
        "14" => "下载数据校验和（hash）不匹配，请点击重试".into(),
        "15" => "BT/磁力下载数据不可用".into(),
        "16" => "BT/磁力种子文件无效".into(),
        "17" => "Torrent 解析失败或文件不存在".into(),
        "18" => "创建本地文件失败，请检查下载目录权限".into(),
        "19" => "重命名文件失败，请检查文件是否被占用".into(),
        "20" => "重命名文件无效，请检查文件名".into(),
        "21" => "本地文件已存在且无法自动重命名".into(),
        "22" => "HTTP 下载链接返回错误状态（可能为链接过期或需登录），请点击重试获取最新链接".into(),
        "23" => "重定向次数过多或重定向地址无效".into(),
        "24" => "HTTP 认证失败，链接可能需要重新获取".into(),
        "25" => "远程文件已找到但下载失败".into(),
        "26" => "预留错误码（26）".into(),
        "27" => "种子磁力链接元数据解析失败".into(),
        "28" => "文件未找到或已被清理".into(),
        "29" => "HTTP 服务器不支持范围请求".into(),
        "30" => "传入的 aria2 参数值不合法".into(),
        "31" => "保留的 HTTP 状态码（31）".into(),
        "32" => "校验和算法或类型错误".into(),
        _ => {
            if msg.contains("timeout") || msg.contains("timed out") {
                "下载连接超时，请检查网络后重试".into()
            } else if msg.contains("no space left") || msg.contains("disk full") {
                "磁盘空间不足，请更换下载目录或清理磁盘".into()
            } else if msg.contains("connection refused") {
                "无法连接到下载服务器，请检查网络".into()
            } else if !raw_msg.trim().is_empty() {
                let short: String = raw_msg.chars().take(80).collect();
                format!("下载出错（aria2 代码 {code}）：{short}")
            } else {
                format!("下载任务失败（aria2 代码 {code}），请点击重试")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn error_map_chinese_and_fallback() {
        assert!(super::map_aria2_error("7", "").contains("磁盘"));
        assert!(super::map_aria2_error("22", "").contains("重试"));
        assert!(super::map_aria2_error("999", "weird error").contains("999"));
    }
}
