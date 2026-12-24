# 139PanNext 技术规格说明书（SPEC）

- 版本：v1.0（Phase 1 冻结基线，含下载管理 / aria2 范围变更）
- 适用版本：`0.1.0`（MS 记法 `0.1.0.0`）
- 技术栈：Tauri `2.13.1`（Rust `edition=2021`, `rust-version=1.85`）+ Vue `3.5.48` + Vite `8.4.5` + TypeScript `5.9.3`，**彻底去掉 Python**
- 金标准（只读，绝不修改）：
  - `C:/Users/Administrator/agents/workbuddy/2026-12-23-22-56-27/cmcc139/client.py`（1369 行，真实账号全量验证）
  - `C:/Users/Administrator/agents/workbuddy/2026-12-23-22-56-27/cmcc139/browser_login.py`（339 行）
  - `C:/Users/Administrator/agents/workbuddy/2026-12-23-22-56-27/139PanNext/DECISIONS.md`（D01–D08）
- 配套契约：`docs/IPC_CONTRACT.md`（命令名、参数、返回类型、事件、错误前缀的唯一来源；serde 统一 camelCase）。

## 0. 硬性纪律与 P0 规则

1. **只读旧资产**：绝不修改 `client.py`、`browser_login.py`、`server.py`、`~/.cmcc139.json`；绝不为应用写入开机自启项（不装 autostart 插件、不写 Run 注册表、不建计划任务）；NSIS 保持 `installMode: currentUser`。
2. **凭据安全**：`authorization`（令牌本体）、`mail_cookies`（含 RMKEY/SSO）、密码、短信验证码、aria2 `rpc-secret` **绝不返回给前端**、**绝不写入日志或错误字符串**、密码与短信验证码**绝不落盘**。前端只能拿到账号文本（`account` / `accountMasked`）与 `hasMailCookies` 布尔值。
3. **UI 图标与视觉**：全项目统一使用已锁定的 `@lucide/vue@1.96.0`（SVG 图标库），禁止 emoji 充当功能图标，禁止混用第二套图标库；禁止紫色到粉色渐变方案；不写空洞模板文案。
4. **配置大声失败**：本地 `settings.json` 解析失败时备份损坏文件（重命名为 `settings.json.corrupt-<ts>`）并使用默认值启动，但在 `get_security_info` 或首次 `settings` 事件返回中文告警；用户提交的非法路径/非法参数直接返回明确中文错误，绝不静默兜底成默认路径或跳过。

## 1. 模块划分、目录骨架与依赖方向

### 1.1 文件布局（`src-tauri/`）

```
src-tauri/
  Cargo.toml                         # 由后端按 §1.3 增补依赖（本阶段架构文档只规定不改文件）
  tauri.conf.json                    # 由后端按 §1.4 增补 externalBin
  capabilities/
    default.json                     # 权限清单见 IPC_CONTRACT.md §6
  binaries/
    aria2c-x86_64-pc-windows-msvc.exe # 官方静态 aria2c（externalBin，见 §10.1）
  src/
    lib.rs                           # 只做 Builder 装配：插件、state、invoke_handler、窗口 DragDrop 事件桥、退出钩子
    main.rs
    commands.rs                      # 全部 #[tauri::command]，参数边界校验 + 调服务层 + Err 字符串归一化
    credential.rs                    # Windows DPAPI 加解密、credential.bin / settings.json 原子读写、旧配置一次性导入
    transfer.rs                      # 上传队列：动态并发调度循环、暂停/恢复/取消/重试、限速、进度与速度窗口
    download.rs                      # 内建 aria2 进程生命周期 + JSON-RPC 客户端 + DownloadTask 缓存/轮询 + 路径校验（范围变更新增）
    login_window.rs                  # 内嵌 WebviewWindow 登录窗口 + 双通道 Cookie/Auth 捕获与候选验证
    protocol/
      mod.rs                         # 常量（URL/KEY_HEX/SMS_SCENES/UA）、ApiError 结构、模块导出
      crypto.rs                      # AES-CBC/ECB + PKCS7、RSA PKCS1v15、MD5/SHA1/SHA256、base64/hex
      sign.rs                        # json_dumps / sorted_json_stringify / encode_uri_component / cal_sign / make_auth / auth_* / rand_str / form_urlencode_py
      json_ext.rs                    # 容错 JSON 取值、merge_cookie_header、cookie_dict、mail_xml_field、parse_mail_response、link_expiration
      auth.rs                        # refresh_token、三步密码登录、send_sms/verify_sms、step2/3、fast_login_with_cookies
      client.rs                      # CmccClient（三个 reqwest::Client + 路由缓存 + 目录缓存）+ signed_post + 5 域 list/download/resolve/写操作/upload/share
      models.rs                      # 协议内部与对前端 DTO（serde rename_all = "camelCase"），含字符串数字反序列化器
      login_extract.rs               # _b64_account / _json_field / extract_candidates（含 URL-encoded 附加兜底）
      browser_fallback.rs            # 外部 Edge/Chrome + CDP WebSocket 登录态抓取（Rust 重写 browser_login.py）
```

### 1.2 单向依赖规则（禁止反向引用）

`commands -> {transfer, download, login_window, credential} -> protocol(client/auth) -> protocol(crypto/sign/json_ext)`。

- `protocol` 模块**不得**引用 Tauri `AppHandle`/`Window`、不得读 `%APPDATA%` 文件路径、不得 emit 事件；持久化由调用方（`commands`/`credential`）通过参数注入。
- `protocol::models` 与 `protocol::sign` 为叶子模块。UI 只调 IPC 命令与监听事件，绝不直接拼协议请求或接触密钥。

### 1.3 Cargo.toml 需增补依赖（钉死版本与 features，避免 API 幻觉）

| 依赖 | 版本与 features | 用途与理由 |
|---|---|---|
| `reqwest` | `0.12`，`default-features = false`，features `["rustls-tls", "gzip", "stream"]` | HTTP 客户端。**不启用 `cookies`**（Cookie 由代码手动合并，避免自动 jar 与显式 `Cookie` 头双源污染）；`rustls-tls` 免 OpenSSL 编译链 |
| `tokio` | `"1"`，features `["full"]` | 异步运行时、进程、信号量/notify/watch、超时 |
| `tokio-util` | `{ version = "0.7", features = ["io"] }` | `ReaderStream` 流式上传分片（避免把 512MB 分片整块读进内存） |
| `serde` / `serde_json` | `serde = { version = "1", features = ["derive"] }`；`serde_json = { version = "1", features = ["preserve_order"] }` | `preserve_order` 让 `Value::Object` 用 IndexMap 保持插入序（与 Python dict 对齐）；`sorted_json_stringify` 内部显式排序不受其影响 |
| `aes` | `"0.8"` | AES-192 / AES-128 分组原语（CBC 手写 XOR 链接或配 `cbc = "0.1"` / `ecb = "0.1"`，二选一，推荐 `aes` + `cipher` 手写 CBC 循环 + 统一 PKCS7，零歧义） |
| `cipher` | `"0.4"` | 与 `aes` 配套的 `BlockEncrypt`/`BlockDecrypt`/`KeyInit` trait |
| `md5` | `"0.7"` | `md5::compute` 输出小写 hex |
| `sha1` | `"0.10"` | `Sha1` Digest |
| `sha2` | `"0.10"` | 全文件 SHA256（4MiB 流式喂入） |
| `base64` | `"0.22"` | 标准 Base64（按 §2.7 配置宽容解码） |
| `hex` | `"0.4"` | hex 编解码 |
| `rand` | `"0.8"` | `Alphanumeric` 16 位随机串、`OsRng`（RSA 填充随机源、aria2 secret） |
| `percent-encoding` | `"2.3"` | 自定义 `encode_uri_component` ASCII_SET |
| `url` | `"2.5"` | 解析 `Location` / `X-Amz-Date` 等 query 参数 |
| `chrono` | `{ version = "0.4", default-features = false, features = ["std", "clock"] }` | 本地时区 `%Y-%m-%d %H:%M:%S` 时间戳、UTC 预签名过期解析 |
| `rsa` | `"0.9"` | `RsaPublicKey` + `PaddingScheme::PKCS1v15`；SPKI 解析 `rsa::pkcs8::DecodePublicKey`、PKCS#1 兜底 `rsa::pkcs1::DecodeRsaPublicKey` |
| `windows-sys` | `{ version = "0.59", features = ["Win32_Security_Cryptography", "Win32_Foundation", "Win32_Storage_FileSystem"] }` | `CryptProtectData` / `CryptUnprotectData` / `LocalFree` / `GetDiskFreeSpaceExW` |
| `zeroize` | `"1"` | 登出时清零内存中的 authorization/mail_cookies/密码缓冲 |
| `tokio-tungstenite` | `"0.24"` | 外部浏览器 CDP 的 `ws://127.0.0.1` WebSocket（仅明文本地回环，无需 TLS feature） |
| `tauri` | 保持 `2.13.1`（features 保持 `["tray-icon", "image-png"]`） | `protocol` 的 `webview.cookies()` 为 Tauri 2.13 内建方法，无需为读 HttpOnly Cookie 额外引 `tauri-plugin-shell` |

若选用 `with_webview` 手写 WebView2 COM 兜底（§8.4），再额外加：`webview2-com = "0.39"`、`windows = { version = "0.62", features = ["Win32_Foundation"] }`（版本必须与 wry `0.58.2` 内部 `webview2-com 0.39.1` / `windows 0.62` 完全一致，否则 `ICoreWebView2Controller` 类型不匹配编译失败）。

### 1.4 `tauri.conf.json` 配置核对（已部分就位）

- `bundle.externalBin` 当前已配置为 `["binaries/aria2c"]`，`src-tauri/binaries/aria2c-x86_64-pc-windows-msvc.exe` 已由工程脚本（`scripts/ensure-aria2.mjs`，挂在 `beforeDevCommand`）就位（实测为官方 `aria2 version 1.37.0`）。后端无需重复添加 `externalBin`，只需保证 `Cargo.toml` 按 §1.3 补齐依赖即可。
- `app.windows[0]`（`main`）保持 `"dragDropEnabled": true`（默认值）：原生拖拽由 Rust 监听 `WindowEvent::DragDrop` 转成 `native-drop` 事件（见 `IPC_CONTRACT.md` §4）。

## 2. 加密、序列化、签名逐字节规范

### 2.1 常量（直接写入 `protocol/mod.rs`）

| 常量 | 值 | 说明 |
|---|---|---|
| `KEY_HEX_1` | `"73634235495062495331515373756c734e7253306c673d3d"` | hex 解码后是 **24 字节** ASCII `scB5IPbIS1QSsulsNrS0lg==`。**直接 `hex::decode(KEY_HEX_1)` 得到 24B 密钥，禁止再对这串 ASCII 做 base64 解码！** 用于 `thirdlogin` AES-192-CBC |
| `KEY_HEX_2` | `"7150714477323633586746674c337538"` | hex 解码后是 **16 字节** ASCII `qPqDw263XgFgL3u8`（同样直接 hex 解码）。用于 `thirdlogin` 内层 `data` AES-128-ECB |
| `SHARE_AES_KEY_HEX` | `"50564744776d63766673317556336431"` | hex 解码后是 **16 字节** ASCII 串（`client.py` 第 41 行 `b"<16B secret>".hex()`，已核对长度=16B），用于分享接口 AES-128-CBC |
| `MAIL_PUBLIC_KEY_B64` | `"MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAnsOHTFtwW5rq/8gGhPlM5Z3RPdeN/d+FYIHb5JmcfBOCozXuT8c+0anvxtkjzghixwNlnmBuhN8OYfS789YuH/qReQbHC7OdlisLildNWPHRNUYcPa0W3lXSG3+81CXK7FDXPvXo5ubw2GqVbIsccMarI1dyfXdi4ITiCXvmM9wYBdUs9yXtoorhlpyYUI2GV8HNsQjWK9P5QZHT3ox5Qy+mjRmvv6RUFJLPOMkOS/pGZ0DwC1ypFZBxstW0/ftVupdOmGWvW7J2/e3dq3A/UvIkC4YUY/diL1wighJx1G9MiRROISjNMvNyUDSTqPJy516+l3sgHEbc067QIJx2NQIDAQAB"` | base64 解码后 **294 字节 DER**，首字节序列 `30 82 01 22 30 0D 06 09 2A 86...`：已用 Python `serialization.load_der_public_key` 实测为 **X.509 SPKI 公钥（2048-bit RSA）** |

### 2.2 `json_dumps(value: &serde_json::Value) -> String`

对齐 `client.py:78`：非 ASCII 原样 UTF-8（`ensure_ascii=False`）、分隔符紧凑（`","` 与 `":"`，无空格），序列化后把字符串中的所有 `<`、`>`、`&` 分别替换为字面量 `\u003c`、`\u003e`、`\u0026`（反斜杠 `u` 小写、十六进制小写）。

- Rust `serde_json::to_string(&value)` 默认紧凑且不转义非 ASCII（也不会转义 `<>&`），再依次 `.replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026")` 即等价。
- **键顺序**：`signed_post` 用**非递归排序**的 `json_dumps`，保持结构体声明顺序或 `Map` 插入顺序（开启 `preserve_order` 后 `Map` 为 IndexMap）。注意：`cal_sign` 对整个 URI 编码后的字符串字符排序，键顺序不改变字符多重集，因此签名不受键顺序影响，但对拍单测要求 `json_dumps` 输出与 Python 逐字节相等。
- Python 的 `default=str` 在 Rust 类型系统里不需要（所有字段均为 JSON 原生类型；未知可空字段显式传 `Value::Null`）。

### 2.3 `sorted_json_stringify(value: &Value) -> String`（怪癖必须 100% 复刻）

对齐 `client.py:166` 的递归分支，顺序不可调换：

1. `Value::Null` -> `"null"`。
2. `Value::String(s)` -> **先尝试 `serde_json::from_str::<Value>(s)`（等价 Python `json.loads(s)`）**：
   - 若解析成功：对解析出的 `Value` **递归调用** `sorted_json_stringify` 并返回（例如字符串 `"100"` 输出裸数字 `100`，字符串 `"[1,2]"` 展开为数组 `[1,2]`，字符串 `"true"` 输出布尔 `true`，字符串 `"\"hi\""` 输出字符串 `"hi"`，字符串 `"1.5"` 输出数字 `1.5`）。
   - 若解析失败（含 `"01"`、普通单词 `"abc"` 等非法 JSON 文本）：返回 `serde_json::to_string(s)`（标准 JSON 双引号字符串，**不**替换 `<>&`，不转义非 ASCII）。注意 `" 100 "` 前后空白 Python `json.loads` 允许，Rust `from_str` 同样允许首尾空白。
3. `Value::Bool(b)` -> `"true"` / `"false"`。
4. `Value::Number(n)` -> `n.to_string()`（常规业务数为整数；若浮点与 Python `str(float)` 指数写法存在细微差异，本协议请求体只含整数字段与字符串数字，测试向量已覆盖）。
5. `Value::Array(arr)` -> `[` + 各元素递归结果用 `,` 拼接 + `]`（数组元素本身若是字符串同样走第 2 条「先 parse」怪癖！）。
6. `Value::Object(map)` -> 把键收集为 `Vec<&String>`，按 Rust `str` 字典序排序（UTF-8 字节序与 Unicode 码点序严格等价，对齐 Python `sorted(keys)`）；拼接 `json_encode_key(k) + ":" + sorted_json_stringify(&map[k])`，外包 `{}`。其中 `json_encode_key(k)` 用 `serde_json::to_string(k)`（ensure_ascii=False、标准 JSON 转义、**不转义 `<>&`**）。
7. 数字边界提示：Python `json.loads("1e2")` 得 float `100.0`，`str(100.0)` 输出 `"100.0"`；Rust `serde_json::Number` 对 `1e2` 反序列化再显示可能输出 `"100.0"`。业务体不会传 `"1e2"` 形态字符串，对拍向量不含此项，不得为「美化输出」删掉字符串 parse 逻辑。

### 2.4 `encode_uri_component(s: &str) -> String`

等价 `urllib.parse.quote(s, safe="!*'()")`（JS `encodeURIComponent`）：

- 永远保留（不编码）字节集：`A-Z a-z 0-9 - _ . ~ ! * ' ( )`（注意 `/` **不**保留，必须编码为 `%2F`；空格编码为 `%20`）。
- 其余字符先转 UTF-8 字节，每字节输出 `%XX`（**两位大写**十六进制，`A-F` 大写）。
- 参考实现（纯 Rust 标准库即可 100% 精确落地，避免 crate 预置集合歧义；也兼容直接用此函数而非 `percent-encoding` 宏）：
  ```rust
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
  ```
  若坚持用 `percent-encoding` crate：`const SET: &AsciiSet = &CONTROLS;` 不可直接用（会漏加普通可打印符号编码），推荐就用上面的显式循环函数（可删除 `percent-encoding` 依赖或仅用于 `unquote` 的 `percent_decode_str`），并用 §2.8 测试向量断言。

### 2.5 `cal_sign(body: &str, ts: &str, rand_str: &str) -> String`

1. `u = encode_uri_component(body)`（得到纯 ASCII 字符串）。
2. 把 `u` 的**字符（此处即 ASCII 字节）**按码点升序排序拼接为 `sorted_u`（对应 Python `"".join(sorted(encode_uri_component(body)))`）。
3. `b64 = base64_standard_encode(sorted_u.as_bytes())`。
4. `inner1 = md5_hex_lowercase(b64.as_bytes())`；`inner2 = md5_hex_lowercase(format!("{ts}:{rand_str}").as_bytes())`（内层两个 MD5 均为 **32 位小写 hex**）。
5. 返回 `md5_hex_lowercase(format!("{inner1}{inner2}").as_bytes()).to_uppercase()`（最外层 MD5 后转 **32 位大写 hex**）。

### 2.6 其它工具函数

- `md5_hex(s)` / `sha1_hex(s)`：UTF-8 字节的小写 hex。`sha1_hex(...).to_uppercase()` 用于 step3 `secinfo`。
- `rand_str(n=16)`：从 `A-Z a-z 0-9`（62 字符集）均匀随机取 16 字符（`rand::distributions::Alphanumeric`）。
- `make_auth(account, token)` = `base64_std(format!("pc:{account}:{token}"))`。
- `auth_account(auth)`：`base64_std_decode(auth)` -> UTF-8 字符串按 `:` **全量 split**（Python `split(":")`，不是 `splitn`），长度 `>=3` 返回 `parts[1]`，否则 `""`。
- `auth_expiry_ms(auth)`：同上解出 `parts[2]` 按 `|` split，`fields.len() >= 4` 则解析 `fields[3]` 为 `i64` 毫秒时间戳，任何失败返回 `None`。
- `form_urlencode_py(pairs)`（`step1` 表单专用，等价 `urllib.parse.urlencode` / `quote_plus(safe="")`）：保留 `A-Za-z0-9_.-~`（`~` 保留、`*` 编码为 `%2A`），空格转 `+`，其余 UTF-8 字节 `%XX` 大写；键值按给定数组顺序拼 `k=v&k=v`。不直接用 `url::form_urlencoded`（WHATWG 集合会保留 `*`、编码 `~`，与 Python 不一致）。
- `url::form_urlencoded` 仅可用于解析响应 query（`Url::parse(&loc).ok()?.query_pairs()`）。

### 2.7 AES / RSA / Base64 细节

- **PKCS7**（块大小恒 16）：填充字节数 `n = 16 - (len % 16)`（`len` 为 16 倍数时也填一整块 16），填充字节值全为 `n`。去填充校验：`data` 非空、`n = data[last]` 满足 `1 <= n <= 16 && n <= data.len()` 且末尾 `n` 字节全等于 `n`（Python 只查 `n>len || n==0`，Rust 加严检查不拒绝合法数据），否则返回中文加解密错误，不 panic。
- **AES-192-CBC（`encrypted_post` 请求体加密）**：key=`hex_decode(KEY_HEX_1)`（24B）；随机 16B IV（`OsRng`）；`plain = sorted_json_stringify(body).as_bytes()`；payload = `base64_std(IV || AES_CBC_PKCS7(plain, key, IV))`（ASCII base64 字符串作为 HTTP body 原文发送，**不加引号**）。
- **`encrypted_post` 响应解析**：raw body 按 UTF-8 解码并 `.trim()`：
  - 以 `{` 开头 -> 直接返回该 UTF-8 字节作为 JSON 文本。
  - 否则 base64 解码 -> 长度必须 `>= 32`（16B IV + 至少 1 块密文；Python 只查 `<16` 但密文长度非 16 倍数会解不开，这里报中文错）-> 前 16B 为 IV、其余为密文 CBC 解密去 PKCS7。
- **thirdlogin 内层**：layer1 是 UTF-8 JSON 字符串，取其 `data`（hex 字符串，非空否则报错 `thirdlogin 缺少 data`）-> `hex::decode` -> AES-128-ECB（key=`hex_decode(KEY_HEX_2)`）解密去 PKCS7 -> 解析 JSON。
- **分享接口**：同一 `encrypted_post` 流程，key 换成 `hex_decode(SHARE_AES_KEY_HEX)`（16B AES-128-CBC），URL 为 `SHARE_BASE_URL + pathname`。
- **RSA PKCS1v15（`MAIL_PUBLIC_KEY_B64`）**：base64 解码得 294B SPKI DER -> `rsa::pkcs8::DecodePublicKey::from_public_key_der` -> `RsaPublicKey::encrypt(&mut rand::rngs::OsRng, rsa::PaddingScheme::PKCS1v15, plaintext.as_bytes())` -> `base64_std`。**已用 Python 实测确认是 SPKI（不是裸 PKCS#1）**；探测兜底顺序固定：先 SPKI，失败再 `rsa::pkcs1::DecodeRsaPublicKey::from_pkcs1_der`，两者都失败返回配置常量损坏错误（不静默吞掉）。
- **宽容 Base64 解码助手 `b64decode_py(s)`**（对应 Python `base64.b64decode(s + "=" * (-len(s)%4))` 的宽容语义）：先剔除 `\r\n\t` 与空格，若长度非 4 倍数补 `=` 至 4 倍数；使用 `base64::engine::GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true).with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent)`。需要容忍非字母表字符时先过滤非 `A-Za-z0-9+/=` 字符（对应 Python 默认 `validate=False`）。

### 2.8 跨语言对拍黄金向量（已用 Python `client.py` 实测生成，`cargo test` 必须逐字节相等）

| 用例 | 输入 | 期望输出 |
|---|---|---|
| `json_dumps` | 有序键 `parentFileId="/"`, `name="测试<a>&\"b\""`, `type="folder"`, `fileRenameMode="force_rename"`, `n=0` | `{"parentFileId":"/","name":"测试\u003ca\u003e\u0026\"b\"","type":"folder","fileRenameMode":"force_rename","n":0}`（文档内 `\u003c` 为 JSON 字面量反斜杠+u，即字符串中包含 `\u003c` 六个字符） |
| `cal_sign` | `body` 为上一行 `json_dumps` 输出，`ts="2026-12-23 12:00:00"`，`rand_str="abcdefghijklmnop"` | `5B122E06E1404FC15D13A2AFFFD6F1D2` |
| `sorted_json_stringify` | `{"z":"100","a":"[1,2]","m":"abc","b":"true","c":"null","d":"01","e":{"k2":"1.5","k1":"a<b>&c"},"f":["10","x"],"g":null}`（键为插入序） | `{"a":[1,2],"b":true,"c":null,"d":"01","e":{"k1":"a<b>&c","k2":1.5},"f":[10,"x"],"g":null,"m":"abc","z":100}` |
| `encode_uri_component` | `/目录 a+b!*()'~&=%2F` | `%2F%E7%9B%AE%E5%BD%95%20a%2Bb!*()'~%26%3D%252F` |
| CBC-KEY1（IV=全零 16B） | `plain` = 上一行 `sorted_json_stringify` 输出的 UTF-8 字节；`base64(IV || CBC(plain))` | `AAAAAAAAAAAAAAAAAAAAAOdkiwXKMyT0miMOw/m2Pf1cgg+GRn5fR0rgum2H5VyxJaNW+n+kurwgQnCLi2WUuSpjYqCwbr/VVzsC8zla8GLwPIZwDiRXay3W8kTGtb6EwmVJxg+G5xPvMisMLnL9MleyxSY2KS/Hn4t9brJ2O9o=` |
| ECB-KEY2 | `plain` = UTF8 `{"authToken":"TOK123","account":"13800138000"}` | 密文 hex（小写）：`15973ac22324f506ae5ee43997bab695c4d61749d24c8dcd0f817964639c96ab22b2971989e07d04ed699a0a4ee3f074` |
| CBC-SHARE | key=`hex(SHARE_AES_KEY_HEX)`，`IV = 00 01 02 ... 0f`（字节 0..15），`plain` = `{"test":1}` | 密文 hex：`fa0cc36794223943904c95f5ddef93c4` |
| `make_auth` | `account="13800138000"`，`token="abc\|def\|1700000000000"` | `cGM6MTM4MDAxMzgwMDA6YWJjfGRlZnwxNzAwMDAwMDAwMDAw` |
| `auth_expiry_ms` / `auth_account` | `auth="cGM6MTM4MDAxMzgwMDA6dG9rMTIzfHh8eXwxNzkwMDAwMDAwMDAw"` | `Some(1790000000000)` / `"13800138000"` |

注意：`json_dumps` 那一行期望输出中的 `\u003c`、`\u003e`、`\u0026` 均为**6 个字符的字面量**（反斜杠 + `u003c`），在 Rust 测试源码里必须写 `r#"..."#` 原始字符串（或双反斜杠转义），禁止让 Rust 编译器把 `\u003c` 解释成 `<` 字符。

## 3. HTTP 请求封装、请求头、重试与连接策略

### 3.1 四个独立的 `reqwest::Client`（在 `CmccClient` 内持有）

| Client | 用途 | 关键配置 | 取舍理由 |
|---|---|---|---|
| `api_client` | 云盘签名 API、路由、容量、认证 | `.no_proxy()`（默认直连，避免代理导致云盘 API TLS EOF；保留 `settings.useSystemProxyForApi` 开关，开启时不加 `.no_proxy()`）；`.connect_timeout(15s)`，总超时由请求级 `.timeout(30s)` 控制；`.user_agent(UA_BROWSER)` 仅在需要时按接口显式覆盖 | 代理软件对 `yun.139.com` 的长连接/TLS 易引发 EOF，默认直连更稳 |
| `mail_no_redirect_client` | `step1_password_login` | 同 `api_client`，但 `.redirect(Policy::none())` | 必须拿到 302 的 `Location` 头而不自动跟随 |
| `obs_client` | 分片 PUT 上传、OBS/直链流式下载 | 默认 `.no_proxy()`（提供 settings 开关可切回系统代理）；`.connect_timeout(15s)`；**不设总 `.timeout()`** | 大文件 PUT 经过系统代理易被截断或 SSL EOF；下载不能设整文件硬超时 |
| `local_client` | 外部 CDP `http://127.0.0.1`、aria2 `http://127.0.0.1` JSON-RPC | `.no_proxy()`（强制绕过系统代理，否则代理劫持回环请求导致 RPC/CDP 假死）；`.connect_timeout(2s)`；默认请求级 5s 超时 | 本机回环绝不能走代理 |

`UA_BROWSER`（client.py 第 56 行）：
`Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36 Edg/141.0.0.0`

所有普通 HTTP 请求默认 `Accept-Encoding: identity`（`http_request` 第 213 行 `setdefault`）；只有 §6 明确指定 `"gzip"` 的 4 个邮箱/thirdlogin 接口显式发 `"Accept-Encoding: gzip"`（reqwest `gzip` feature 自动解压后返回明文字节，代码只处理解压后的 body）。`http_request` 对非 2xx（含 302/403/500）不直接抛网络异常，统一返回 `(status, body_bytes, headers, set_cookies)`，由业务函数按状态码处理（与 Python 捕获 `HTTPError` 后继续处理 `Location`/body 一致）。

### 3.2 `yun_client_info()` 与 `signed_headers(body_str)`

- `client_type == "pc"` -> `ct = "13"`，否则 `ct = "9"`：
  `format!("||{ct}|7.14.0|chrome|120.0.0.0|||windows 10||zh-CN|||dW5kZWZpbmVk||")`。
- `ts = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()`（**本地时区**），`rnd = rand_str(16)`，`sign = cal_sign(body_str, &ts, &rnd)`。
- `svc_type`：`self.type == "family"` 时为 `"2"`，其余 `"1"`。
- 请求头精确字典（header 名大小写 reqwest 会自动规范化为 HTTP/2 小写或原样，服务端不区分大小写，值必须逐字符一致）：

```
Accept: application/json, text/plain, */*
Authorization: Basic <self.authorization>      # 直接拼 "Basic " + 无 Basic 前缀的 authorization
Caller: web
Cms-Device: default
Mcloud-Channel: 1000101
Mcloud-Client: 10701
Mcloud-Route: 001
Mcloud-Sign: <ts>,<rnd>,<sign>
Mcloud-Version: 7.14.0
x-DeviceInfo: ||9|7.14.0|chrome|120.0.0.0|||windows 10||zh-CN|||   # 注意此处恒为 9，不随 ct 变化（对齐 Python 第 618 行硬编码）
x-huawei-channelSrc: 10000034
x-inner-ntwk: 2
x-m4c-caller: PC
x-m4c-src: 10002
x-SvcType: <svc_type>
X-Yun-Api-Version: v1
X-Yun-App-Channel: 10000034
X-Yun-Channel-Source: 10000034
X-Yun-Client-Info: <yun_client_info()>
X-Yun-Module-Type: 100
X-Yun-Svc-Type: 1
Content-Type: application/json                  # signed_post 额外加
```

### 3.3 `signed_post(url, body) -> Result<Value, ApiError>`

- `body` 为 `None` 时按空对象 `{}`（`Value::Object(Map::new())`）处理。`payload = json_dumps(body).into_bytes()`。签名 body 字符串用 `String::from_utf8_lossy` 或原始 `json_dumps` 字符串（同一字符串，勿重复编码）。超时 30s（可传参覆盖）。
- 重试循环 `attempt in 0..3`：
  - 网络错误（`reqwest::Error` 为 timeout/connect/request 构造外错误）或 HTTP `status >= 500`：若 `attempt < 2`，`tokio::time::sleep(Duration::from_millis(300 * (attempt+1)))`（即 0.3s、0.6s）后重试；若 `attempt == 2`：5xx 跳出循环按下面 JSON/code 规则报错（与 Python `break` 后解析一致），网络错误直接返回 `ERR_NETWORK:网络请求失败（已自动重试 2 次）：<脱敏原因>`。
- 解析 JSON 失败 -> 中文错 `响应非 JSON（HTTP {status}）`（附前 200 字符摘要，先正则/字符串擦除 `Basic [A-Za-z0-9+/=]{10,}` 为 `Basic ***`）。
- 顶层 `code` 容错（对齐 Python `str(obj.get("code") or "0000")`）：缺失 / `null` / 空字符串 / 数字 `0` / 布尔 `false` -> `"0000"`；字符串原样；其他数字/布尔转字符串。
- 失败判定：`status != 200 || obj.get("success") == Some(Value::Bool(false)) || code 不在 {"0000","0","S_OK"}`。错误文案取 `obj.message`（非空字符串）> `obj.desc`（非空字符串）> `HTTP {status} / code={code}`，包装为 `ERR_API:{业务场景}失败：{msg}`。**错误字符串里绝不拼 `Authorization` 头或完整请求体**（部分接口 body 含 token）。

### 3.4 路由缓存与容量

- `route_policy()`：POST `ROUTE_URL`（`https://user-njs.yun.139.com/user/route/qryRoutePolicy`），body：
  `{"userInfo":{"userType":1,"accountType":1,"accountName":self.account},"modAddrType":1}`。
  从 `data.routePolicyList` 提取 `modName -> httpsUrl`：`personal` -> `personal_host`、`family` -> `family_host`、`group` -> `group_host` 存内存缓存。`personal_host` 为空 -> 报错 `路由策略未返回 personal 主机地址`。返回 hosts 结构。
- 缓存策略：会话初始化后 `personal_host` 非空即复用，**不**在每次请求前重查 `qryRoutePolicy`（防 TLS EOF 与限流）。仅 `init` 首次、`refresh_session` 显式调用、或登录态更新后重查。
- `quota()`：要求 `user_domain_id` 非空（否则返回 `ERR_QUOTA_UDID:缺少 userDomainId（ud_id），可通过浏览器登录补全后查询容量`，文件浏览功能不受此影响）。POST `QUOTA_URL`（`https://user-njs.yun.139.com/user/disk/quota/detail`）body `{"userDomainId": ud_id}`。`total_mb = f64(d.diskSize || 0)`、`free_mb = f64(d.freeDiskSize || 0)`；返回 `Quota { total: total_mb*1048576.0, free: free_mb*1048576.0, used: (total_mb-free_mb)*1048576.0 }`（字节，f64 或 round 为 u64/i64：TS 端 `number`，Rust 用 `u64` 取整 `as u64` 并在 SPEC 与 IPC 统一为 `number`）。

### 3.5 `link_expiration(url: &str) -> f64`

解析 URL query 的 `X-Amz-Date`（格式 `%Y%m%dT%H%M%SZ`，按 UTC 解析为 Unix 秒）与 `X-Amz-Expires`（整数秒）：
`ttl = (signed_utc_sec + expires_sec) - now_unix_sec - 60`，返回 `max(0.0, ttl)`；任何解析异常（缺参/格式错/非 URL）返回 `840.0`（14 分钟）。仅用于内部直链缓存，不外泄参数签名内容到日志。

### 3.6 错误类型与 IPC 字符串归一化

- 协议层内部 `ApiError { kind: ApiErrorKind, message: String }`（`kind` 枚举：`Auth, SmsRequired(String), Network, Business, Crypto, Unsupported`）。`Display` 输出中文 `message`。
- `commands.rs` 统一把内部错误映射为 `Err(String)`，格式遵循 `IPC_CONTRACT.md` 的 `"ERR_<CODE>:<中文消息>"` 约定（`SmsRequired(risk)` 单独映射为 `SMS_REQUIRED:<riskCode>`）。所有转换走一个 `fn to_ipc_err(e: ApiError) -> String`，不散落在各命令里各写一套。

## 4. 五个存储域与目录/文件协议

`CmccClient` 字段（对齐 Python `CMCC139.__init__`）：`authorization`、`account`（`authorization` 非空则取 `auth_account`，否则 username）、`user_domain_id`、`mail_cookies`、内存态 `username`、`sms_code`（密码绝不存结构体长期字段，登录函数参数用完即弃）、`type`（默认 `"personal_new"`）、`cloud_id`、`client_type`（默认 `"web"`）、`link_id`（分享用，配置项）、`provider_root`（家庭云根，默认 `""`）、`personal_host` / `family_host` / `group_host`、`_dir_cache: HashMap<String, Vec<FileItem>>`（key 加域前缀：`format!("{domain}:{cloud_id_or_link}:{folder_id}")`，防切域串缓存）、`quota_cache: Option<Quota>`。

### 4.1 公共 body 构造

- `common_account()` = `{"account": self.account, "accountType": 1}`。
- `new_json(data)` = `{"catalogType":3, "cloudID":self.cloud_id, "cloudType":1, "commonAccountInfo":common_account()}` 再按 key 插入/覆盖 `data` 字段（后写覆盖先写，键位置保持首次插入位置）。

### 4.2 五域列表接口（`domain` 参数覆盖或默认 `self.type`）

分页全部在 Rust 内部自动拉完并合并返回完整数组（与 Python 一致）；`data` 为 `null` 或缺失时用空对象 `{}`（`size`/`totalCount`/`nodeCount` 为 `null` 时按 0 处理）。

1. **`personal_new`**（根 id `"/"`；`folder_id` 为空时用 `"/"`）
   - POST `format!("{personal_host}/file/list")`，body：
     `{"imageThumbnailStyleList":["Small","Large"], "orderBy":"updated_at", "orderDirection":"DESC", "pageInfo":{"pageCursor":cursor, "pageSize":100}, "parentFileId":folder_id}`，初始 `cursor=""`，直到 `data.nextPageCursor` 为空字符串停止。
   - 映射 `data.items`：`id=fileId`（缺失则跳过并记录调试日志）、`name`、`size=parse_u64_nullable(it.size)`（`null`->0）、`isDir=(it.type == "folder")`、`created=createdAt||""`、`updated=updatedAt||""`、`thumb=thumbnailUrls 最后一项的 url（数组为空则 ""）`、`md5=None`、`path` 可选填当前目录路径。

2. **`personal`**（根 id `"root"`）
   - POST `https://yun.139.com/orchestration/personalCloud/catalog/v1.0/getDisk`（固定 `YUN_BASE_URL`，不用 `personal_host`）。
   - body：`{"catalogID":catalog_id, "sortDirection":1, "startNumber":start+1, "endNumber":start+100, "filterType":0, "catalogSortType":0, "contentSortType":0, "commonAccountInfo":common_account()}`，`start` 初始 0；当 `start + 100 >= int(res.nodeCount || 0)` 停止，否则 `start += 100`。`res = data.getDiskResult || {}`。
   - `res.catalogList` -> `id=catalogID, name=catalogName, size=0, isDir=true, updated=updateTime||"", created=createTime||"", path=""`。
   - `res.contentList` -> `id=contentID, name=contentName, size=contentSize||0, isDir=false, updated/created 同上, md5=digest(可空则 None), thumb=thumbnailURL||"", path=""`。

3. **`family`**（根 id `provider_root` 或 `""`）
   - POST `https://yun.139.com/orchestration/familyCloud-rebuild/content/v1.2/queryContentList`，body `new_json({"catalogID": (catalog_id == root_path ? "" : catalog_id), "contentSortType":0, "pageInfo":{"pageNum":page, "pageSize":100}, "sortDirection":1})`，`page` 从 1 开始递增；当 `d.totalCount` 为 `null`/`0`/`""`（falsy）时停止。
   - `p = d.path || ""`；`cloudCatalogList` -> `id=catalogID, name=catalogName, size=0, isDir=true, updated=lastUpdateTime||"", created=createTime||"", path=p`；`cloudContentList` -> `id=contentID, name=contentName, size=contentSize||0, isDir=false, ..., path=p, thumb=thumbnailURL||""`（Python family 条目不带 md5）。
   - 注：`family_host` 由 `route_policy` 保存，但 Python 列目录/下载/上传请求硬编码 `YUN_BASE_URL`，严格对齐 Python。

4. **`group`**（根 id `self.cloud_id`）
   - POST `https://yun.139.com/orchestration/group-rebuild/content/v1.0/queryGroupContentList`，body `new_json({"groupID":self.cloud_id, "catalogID":posix_basename(catalog_id), "contentSortType":0, "sortDirection":1, "startNumber":page, "endNumber":page+99, "path":posix_join(&root_id, &catalog_id)})`。
     - `posix_basename` / `posix_join` 用 `std::path` 不行（Windows 分隔符 `\` 会污染云端路径）！手写基于 `'/'` 的正斜杠处理函数（Python `posixpath.basename("/a/b/")` 为 `""`、`posixpath.join("a","/b")` 得 `"/b"` —— 边界对齐 Python posixpath 语义，测试覆盖常见正常路径）。调用前 `catalog_id` 为空时用 `self.cloud_id`。
     - `page` 初始 1，每次 `+100`，当 `page + 99 > int(res.nodeCount || 0)` 停止，`res = data.getGroupContentResult || {}`。
   - `p = res.parentCatalogID || ""`；`catalogList` -> `path=c.path||""` 目录项；`contentList` -> `id=contentID, name=contentName, size=contentSize||0, isDir=false, path=p, thumb=thumbnailURL||""`。

5. **`share`**
   - `link_id` 配置项按正则 `[,\\s;]+` 拆分为多个条目（过滤空项）；每条 `entry` 用首个 `'#'` `partition` 成 `(lid, pwd)`，各自 `.trim()`，调 `share_list(lid, pwd, folder_id.unwrap_or("root"))`。
   - 合并多链接结果：按 `name` 去重 —— 若 `name` 已出现且当前项 `is_dir` 为 true，则跳过；否则 `by_name[name]=it` 并 push 到 merged（对齐 Python 第 887-890 行逻辑，即使同名文件后覆盖映射表，`merged` 也只保留原 push 项 —— 直接复刻 Python：`if it.name in by_name && it.is_dir { continue } by_name.insert(...); merged.push(it)`）。
   - **share 子目录 `folder_id` 归一化**：`share_list` 返回目录项的 `id` 是复合格式 `"{link_id}|{password}|{caId}"`（`password` 本身含 `|` 的概率极低，对齐 Python 用首个与末个分隔或 `splitn`）。传给 `pCaID` 的必须是纯 `caId`：若 `folder_id` 含 `|`，取最后一段作为 `pCaID`（对齐 `cmd_ls` 的 `item["id"].split("|")[-1]`）；若 `folder_id` 为纯 `caId` 直接用。`share_list` 返回项 `path` 字段保留传入的 `node_id`（与 Python 一致）。

### 4.3 分享加密接口（`share_post`）

- `share_headers()`：UA 固定 `"Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0"`，`Accept: application/json, text/plain, */*`，`Content-Type: application/json;charset=UTF-8`，`X-Deviceinfo: ||9|12.27.0|firefox|140.0|||linux unknown|1920X526|zh-CN|||`（注意小写 `info` 与值），`hcy-cool-flag: 1`，`CMS-DEVICE: default`，`x-m4c-caller: PC`，`X-Yun-Api-Version: v1`，`Origin: https://yun.139.com`，`Referer: https://yun.139.com/`；`self.authorization` 非空时加 `Authorization`（若不以 `Basic ` 开头则补 `"Basic "`）。
- body 经 `sorted_json_stringify` -> AES-128-CBC（`SHARE_AES_KEY_HEX`）-> POST 到 `https://share-kd-njs.yun.139.com/yun-share{pathname}`。
- 响应 JSON `code` 默认 `"0000"`，`success == false` 或 `code` 非 `0000/0/S_OK` 报错：`obj.desc` > `obj.message` > `"分享接口失败"`。
- `share_list(link_id, password, node_id)`：`pathname="/richlifeApp/devapp/IOutLink/getOutLinkInfoV6"`，body `{"getOutLinkInfoReq":{"account":self.account,"linkID":link_id,"passwd":password,"pCaID":node_id}}`。
  - `caLst` -> `id=format!("{link_id}|{password}|{caId}")`, `name=caName`, `size=0`, `isDir=true`, `updated=udTime||""`, `created=""`, `path=node_id`。
  - `coLst` -> `id=format!("{link_id}|{password}|{coId}")`, `name=coName`, `size=coSize||0`, `isDir=false`, `updated=udTime||""`, `path=node_id`。
- `share_download_url(link_id, password, co_id) -> String`：
  1. POST `getContentInfoFromOutLink`（pathname `/richlifeApp/devapp/IOutLink/getContentInfoFromOutLink`），body `{"getContentInfoFromOutLinkReq":{"contentId":co_id,"linkID":link_id,"passwd":password,"account":self.account}}`，取 `info = data.contentInfo || {}`。
  2. 若 `self.account` 为空：`info.presentURL` 非空则返回，否则报 `分享下载需要登录账号`。
  3. 否则 POST `dlFromOutLinkV3`（pathname `/richlifeApp/devapp/IOutLink/dlFromOutLinkV3`），body `{"dlFromOutLinkReqV3":{"account":self.account,"linkID":link_id,"passwd":password,"coIDLst":{"item":[co_id]}}}`。
  4. 按顺序取首个非空 URL：`data.extInfo.cdnDownloadUrl`、`data.redrUrl`、`data.downloadURL`、兜底 `info.presentURL`；全空报错 `未能获取分享下载直链`。**前端只拿返回的完整 URL 字符串，绝不自行拼参数或分隔符。**

### 4.4 `resolve(remote_path)` 与 `list_dir` 参数解析

- 根 id 映射：`personal_new` -> `"/"`，`personal` -> `"root"`，`family` -> `provider_root`（默认 `""`），`group` -> `self.cloud_id`，`share` -> `"root"`。
- `resolve(path)`：把 `\` 替换为 `/`，按 `/` 切分并丢弃空段；`cur_id = root_id()`，`cur_item = None`；逐段从 `list_dir(cur_id)` 中找第一个 `it.name == part`：
  - 找不到 -> `ERR_NOT_FOUND:路径不存在：{remote_path}（未找到 {part}）`。
  - 若还不是最后一段且 `!match.is_dir` -> `ERR_NOT_DIR:不是目录：{part}`；是中间目录则 `cur_id = match.id` 继续。
  - 空路径（无有效段）返回虚拟根项 `{id: root_id(), name: "/", isDir: true, size: 0, ...}`。
- 命令 `list_dir({ path, folderId, domain, cloudId, linkId })`：
  1. 若传了 `domain` 且不同于当前 `client.type`：切换内存中的 `type`（`cloudId`/`linkId` 若同时传入则同步更新内存与 `settings.json`，但**不**改 DPAPI 凭据）；切到 `group` 但 `cloud_id` 为空 -> 报中文错。
  2. 若 `folderId` 非空且不是占位符：直接用该 `folder_id` 拉子项；否则用 `resolve(path.unwrap_or(root_id))` 得到目标 `id`（若目标是文件而非目录则报错）。
  3. 对 `share` 域：`folder_id` 为复合 `id`（含 `|`）时，内部传给 `share_list` 的是末段 `caId`（若未显式传 linkId/password，可从复合 id 前两段提取 `lid` 与 `pwd` 作为本次 share_list 参数 —— 这是为多分享链接混排下钻做的必要补充，单链接场景行为与 Python 完全一致）。
  4. 返回 `{ path: 回显或解析后的规范路径, folderId: 用于后续查询的目录 id（share 域返回原始复合 id 以便前端下钻原样回传，后端会解 caId）, items, domain, quota: 缓存中的 quota 或 None }`。

### 4.5 `download_url(item)` 与文件直链下载

- `personal_new`：POST `{personal_host}/file/getDownloadUrl`，body `{"fileId":fid}`；`d.cdnSwitch` 为 true 且 `d.cdnUrl` 非空 -> `cdnUrl`，否则 `d.url`。
- `personal`：POST `https://yun.139.com/orchestration/personalCloud/uploadAndDownload/v1.0/downloadRequest`，body `{"appName":"","contentID":fid,"commonAccountInfo":common_account()}` -> `data.downloadURL`。
- `family`：POST `.../familyCloud-rebuild/content/v1.0/getFileDownLoadURL`（前缀 `https://yun.139.com/orchestration`），body `new_json({"contentID":fid,"path":item.path||""})` -> `data.downloadURL`。
- `group`：POST `https://yun.139.com/orchestration/group-rebuild/groupManage/v1.0/getGroupFileDownLoadURL`，body `new_json({"contentID":fid,"groupID":self.cloud_id,"path":item.path||""})` -> `data.downloadURL`。
- `share`：`fid.splitn(3, '|')` 得 `(lid, pwd, coid)`（不足 3 段报错）-> `share_download_url(lid, pwd, coid)`。
- 以上若得到空字符串 -> 返回 `ERR_API:未获取到下载直链`（对 `item.isDir` 为 true 的 `get_download_url` 直接报 `不能对目录取下载链接`）。

### 4.6 `personal_new` 写操作（其它域直接拒绝）

`_need_personal_new(op_name)`：当前域（或命令指定的域）非 `personal_new` 时返回 `ERR_UNSUPPORTED:{op_name} 目前仅支持 personal_new（当前 {type}）`，不伪造成功。

- `mkdir(remote_path)` / `create_folder(parentPath, name)`：名称非空且不含 `/`、`\`，不为 `.`/`..`；拼接 `remote_path = parentPath.trim_end_matches('/') + "/" + name`（根目录 `parentPath` 为 `"/"` 时拼 `"/" + name`）。`parent = resolve(parent_path || "/")`，必须 `is_dir`。POST `{personal_host}/file/create`，body：
  `{"parentFileId":parent.id, "name":name, "description":"", "type":"folder", "fileRenameMode":"force_rename"}`。
  注意 Python 云端参数是 `force_rename`（同名文件夹由服务端强制改名策略处理），字段名不要写错。
- `rename(remote_path, new_name)`：`item = resolve(remote_path)`，POST `{personal_host}/file/update`，body `{"fileId":item.id, "name":new_name, "description":""}`。
- `move(src, dst_dir, copy)`：`item = resolve(src)`，`target = resolve(dst_dir)` 且必须 `is_dir`，POST `{personal_host}` + `"/file/batchCopy"`（copy=true）或 `"/file/batchMove"`（copy=false），body `{"fileIds":[item.id], "toParentFileId":target.id}`。
- `remove(remote_path)`（移入回收站，非永久删除）：`item = resolve(remote_path)`，POST `{personal_host}/recyclebin/batchTrash`，body `{"fileIds":[item.id]}`。
- **目录缓存失效**：上述写操作成功后立即 `self._dir_cache.clear()`（全清最稳，因为移动会影响源目录和目标目录两级）；`upload_file` 完成/秒传后也清空。`move_items` / `remove_items` 批量循环无论成功失败多少次，结束时统一 `clear()`，并逐个调用 `resolve`（不缓存脏 id）。
- 批量汇总：逐项执行，单项失败捕获错误继续下一项，返回 `BatchOpResult { total, succeeded, failed: Vec<{path, error}> }`，通过 `Ok` 返回给前端（前端按 `failed` 展示汇总，避免 `Err` 丢掉部分成功信息）。写接口本身在 `signed_post` 层已有网络/5xx 最多 3 次重试（与 Python 一致），不在 `move/remove` 上层再叠加自动重试，防破坏性操作放大。

## 5. `personal_new` 分片上传全流程（`upload_file`）

前置：`type` 必须 `personal_new`；`local_path.is_file()` 否则报本地文件不存在；`parent = resolve(remote_dir || "/")` 且必须目录。单文件上传上限提示遵循 `client_type`（`web` 50GB / `pc` 500GB，仅文案提示），但**分片大小算法**严格按 Python 代码：

1. **partSize 规则**：`part_size = if size > 30 * 1024^3 (30 GiB = 32_212_254_720 字节) { 512 MiB (536_870_912) } else { 100 MiB (104_857_600) }`（注意代码里阈值是 30 GiB，**不受 `client_type` 影响**；`client_type` 只影响 `yun_client_info` 的 `ct` 参数）。
2. **partInfos 构造**：`offset = 0`，`partNumber` 从 1 递增，每项 `{"partNumber":num, "partSize":min(size-offset, part_size), "parallelHashCtx":{"partOffset":offset}}`；空文件（`size==0`）生成**恰好 1 个** `partNumber=1, partSize=0, partOffset=0` 的分片。
3. **全文件 SHA256**：打开文件顺序读 **4 MiB** 块喂 `sha2::Sha256`（循环进度回调可顺带更新预检哈希进度，但不要复用为上传进度 —— 上传进度按 PUT 成功字节累计；重传某分片时回退相应字节计数，确保 `transferredBytes` 单调合理）。`digest = hex_lower(sha256)`。
4. **create**：POST `{personal_host}/file/create`，body：
   ```json
   {
     "contentHash": "<digest>", "contentHashAlgorithm": "SHA256",
     "contentType": "application/octet-stream", "parallelUpload": false,
     "partInfos": parts[0..min(100, len)], "size": size,
     "parentFileId": parent.id, "name": "<本地文件名 file_name>",
     "type": "file", "fileRenameMode": "auto_rename"
   }
   ```
5. **create 返回分支**（`data`）：
   - `data.exist` 为 truthy（true 或非 0）-> 立即成功，结果 `{fileId, status: "exist"}`（秒传，不再 PUT、不调 complete），清目录缓存并返回。
   - `partInfos`（记作 `urls`）**为 JSON `null` 或字段缺失**（Python `is None`）-> 返回 `{fileId, status: "rapid_upload"}`（秒传分支，不调 complete），清目录缓存并返回。注意区分 `null` 与 `[]` 空数组！
   - 否则 `file_id = data.fileId`、`upload_id = data.uploadId` 必填（缺失报错），`urls` 为数组（可能为 `[]`）。
6. **拉取/补拉分片 URL `fetch_urls(batch)`**：POST `{personal_host}/file/getUploadUrl`，body：
   `{"fileId":file_id, "uploadId":upload_id, "partInfos":batch, "commonAccountInfo":common_account()}` -> 取 `data.partInfos` 按 `partNumber` **升序排序**返回（Python `sorted(..., key=partNumber)`）。实际映射用 `HashMap<partNumber, uploadUrl>`，显式排序保留以复刻 Python 行为。
7. **PUT 分片**：对 `parts` 按每批最多 **100** 个切片（`batch`）：
   - 第 0 批优先使用 create 返回的 `urls`；若 `partNumber` 在 `by_num` 中找不到或 `uploadUrl` 为空（例如 create 返回 `urls=[]` 非 null 的情况），先对该批调 `fetch_urls(batch)` 补齐。第 `i>0` 批先调 `fetch_urls(batch)`。
   - 分片字节读取：**流式读取** `file.seek(SeekFrom::Start(part_offset))` 后用 `AsyncReadExt::take(part_size)` 限长 + `tokio_util::io::ReaderStream` 包成 `reqwest::Body::wrap_stream`，显式设 `Content-Length: part_size`，避免一次性把 512MiB 装进内存（Python 是 `f.read(length)` 一次性读，线上字节完全一致，Rust 用流式降低内存峰值）。
   - PUT 请求用 `obs_client`，headers：`Content-Type: application/octet-stream`、`Origin: https://yun.139.com`、`Referer: https://yun.139.com/`。成功判定：HTTP `status.is_success()`（2xx），读完响应 body。
   - 单分片 PUT 包 `tokio::time::timeout(Duration::from_secs(300), fut)`（每片 300s 上限；配合 64KB 缓冲流式读写）。
   - **403 过期换链重试一次**：若 HTTP `403` 且响应 body 文本（UTF-8 lossy）包含 `"RequestExpired"` 或 `"Request has expired"` -> 对该 `batch` 重新调 `fetch_urls(batch)` 刷新 `by_num` -> 重试 PUT 该分片**一次**；第二次仍非 2xx -> 报错 `分片 {num} 换链后仍过期`（非 403 非成功状态直接报错 `分片上传失败 HTTP {code}: {脱敏截断 body 200 字符}`）。
   - 每分片成功后累加 `transferredBytes += part_size` 并触发进度事件。
8. **complete**：POST `{personal_host}/file/complete`，body：
   `{"contentHash":digest, "contentHashAlgorithm":"SHA256", "fileId":file_id, "uploadId":upload_id}`。
   清空 `_dir_cache`，返回 `{fileId, status:"ok", fileName: data.fileName || local_name}`。

## 6. 认证链（`protocol/auth.rs`）

常量 URL：
```
MAIL_PASSWORD_URL     = https://mail.10086.cn/Login/Login.ashx
MAIL_SMS_URL          = https://mail.10086.cn/s
MAIL_ARTIFACT_URL     = https://smsrebuild1.mail.10086.cn/setting/s
SSO_LOGIN_URL         = https://user-njs.yun.139.com/user/thirdlogin
REFRESH_TOKEN_URL     = https://aas.caiyun.feixin.10086.cn:443/tellin/authTokenRefresh.do
ROUTE_URL             = https://user-njs.yun.139.com/user/route/qryRoutePolicy
QUOTA_URL             = https://user-njs.yun.139.com/user/disk/quota/detail
SHARE_BASE_URL        = https://share-kd-njs.yun.139.com/yun-share
YUN_BASE_URL          = https://yun.139.com
```
`SMS_SCENES` 映射表：`"PML401010062" -> 2`，`"MW0016" -> 4`，`"S025" -> 1`，`"S035" -> 1`。

### 6.1 `refresh_token() -> Result<bool, ApiError>`

- `auth_expiry_ms(self.authorization)` 为 `None` -> `Ok(false)`。
- 若 `exp - now_ms > 15 * 24 * 3600 * 1000`（15 天，`1_296_000_000` ms）-> 无需刷新，返回 `Ok(true)`；若 `exp < now_ms` -> 已过期，返回 `Ok(false)`。
- 否则解 `base64(auth)` UTF-8 按 `:` 全量 split 得 `parts`，`parts[1]` 为 account、`parts[2]` 为 token。
- XML body（不额外转义，与 Python f-string 一致）：
  `<root><token>{parts[2]}</token><account>{parts[1]}</account><clienttype>656</clienttype></root>`
- POST `REFRESH_TOKEN_URL`，headers `Content-Type: application/xml`、`Accept: application/xml`、`Accept-Encoding: identity`，timeout 30s。
- status==200 且响应文本正则 `<return>([^<]+)</return>` 捕获值 == `"0"` 且正则 `<token>([^<]+)</token>` 有捕获 -> `self.authorization = make_auth(&parts[1], new_token)`，`self.account = parts[1]`，返回 `Ok(true)` 并通知调用方写 DPAPI。其余 `Ok(false)`（不把含旧 token 的响应体拼进错误）。

### 6.2 密码三步登录

`login_with_password(username, password, sms_code_opt)` 流程：`step1_password_login` -> `sid` -> `step2_get_artifact(sid)` -> `dycpwd` -> `step3_third_party_login(username, dycpwd)`。登录成功后调用方 `route_policy()`、`init(refresh=false)`（或 `route_policy` + 校验）成功后写 DPAPI；密码与 `sms_code` 函数结束即销毁（`zeroize`）。

**Step 1 `step1_password_login(username, password)`**：
- `cguid` = 当前毫秒时间戳字符串。`referer = "https://mail.10086.cn/default.html?&s=1&v=0&u=" + base64_std(username) + "&m=1&ec=S001&resource=indexLogin&clientid=1003&auto=on&cguid=" + cguid + "&mtime=45"`。
- `form`（顺序固定，用 `form_urlencode_py`）：
  `UserName=username`、`passOld=`、`auto=on`、`Password=sha1_hex("fetion.com.cn:" + password)`、`webIndexPagePwdLogin=1`、`pwdType=1`、`clientId=1003`、`authType=2`。
- 用 **`mail_no_redirect_client`** POST `MAIL_PASSWORD_URL`，headers：`Content-Type: application/x-www-form-urlencoded`、`Origin: https://mail.10086.cn`、`Referer: referer`、`Cookie: self.mail_cookies`（即使空字符串也按 Python 发送或空值跳过均可，建议非空才插 `Cookie` 头，空字符串不发无害）、`User-Agent: UA_BROWSER`、`Accept-Encoding: identity`。
- 合并 Set-Cookie 到 `self.mail_cookies`（`merge_cookie_header`：先解析 existing `k=v` 入 map（保持首次插入顺序，用 IndexMap 或有序 Vec 保证输出稳定），再把每个 `set_cookie` 取 `;` 前第一段 `k=v` 且 `k` 非空、`v` 非空时覆盖/插入；最后 `"; "` 拼接 —— 注意 Python 只在 `k and v` 非空时写入新 set-cookie 值，若 v 为空则跳过，existing 解析只要求 `k` 非空）。
- `Location` 头非空时，解析 query：
  - `ec` 非空：若不在 `SMS_SCENES` -> 报 `139 邮箱触发未知风控：{ec}`。若当前 `sms_code` 为空 -> 调 `send_sms(&ec, username)`（内部发送验证码）成功后返回特殊错误 **`SMS_REQUIRED:{ec}`**（`ApiError::SmsRequired(ec)`）。若 `sms_code` 非空 -> 调 `verify_sms(&ec, &sms_code, username)` 得 `sid`，清空内存 `sms_code`，返回 `sid`。
  - 否则若 query 有 `sid` -> 返回 `sid`。
- 兜底从 `cookie_dict(self.mail_cookies)` 取 `Os_SSo_Sid` 或 `sid`；都没有 -> 报错 `登录未返回 sid（可能触发图形验证码，请在浏览器中登录后填入 mail_cookies）`。

**`send_sms(risk_code, username)`**：
- `scene = SMS_SCENES[risk_code]`（未知码报 `不支持短信验证的风控码：{risk_code}`）。`login_name = rsa_encrypt_b64(username, MAIL_PUBLIC_KEY_B64)`。
- `mail_xml_field(name, value)`：`value` 依次替换 `&`->`&amp;`、`<`->`&lt;`、`>`->`&gt;`、`"`->`&quot;`（顺序必须是先 `&` 否则二次转义），返回 `<string name="{esc}">{esc}</string>`（name 与 value 用同一转义函数）。
- XML `<object>...</object>` 子节点顺序：`loginName`、`fv="4"`、`clientId="1003"`、`eMode="1"`、`loginFailureUrl=""`、`loginSuccessUrl=""`、`verifyCode=""`、`version="1.0"`、`scene=str(scene)`。
- URL：`format!("{MAIL_SMS_URL}?func=login%3AsendSmsCodeByScene&cguid={ms}")`（注意 `:` 编码成 `%3A`）。
- headers：`Cookie: {self.mail_cookies}`、`Content-Type: application/xml; charset=utf-8`、`Accept-Encoding: gzip`、`User-Agent: okhttp/4.12.0`。timeout 30s，允许跟随重定向。
- 合并 Set-Cookie -> `parse_mail_response`（先试 `serde_json::from_str` 得对象；否则对文本用三个正则提取 `code` / `summary` / `loginSuccessUrl`，正则模式与 Python 第 256-258 行一致）。`resp.code != "S_OK"` -> 报错 `发送短信失败：code={code} summary={summary}`（发码失败不返回 `SMS_REQUIRED`，返回 `ERR_SMS_SEND:...`）。

**`verify_sms(risk_code, sms_code, username) -> Result<String, ApiError>`**：
- XML `<object>` 子节点顺序：`clientId="1003"`、`version="4"`、`loginType="0"`、`authType="2"`、`loginName`、`eMode="1"`、`loginPassword=sha1_hex(format!("fetion.com.cn:{sms_code}"))`、`createAutoLoginSecretKey="1"`、`verifyCode=""`、`verifyAgentId=""`、`reqFrom="3"`、`needWCookie="1"`；若 `risk_code == "MW0016"` 再追加 `mail_xml_field("pwdType", "1")`。
- URL：`format!("{MAIL_SMS_URL}?func=/login/inlogin.action&cguid={ms}")`（注意这里的 `/` **不编码**，与 Python `quote('/login/inlogin.action')` 默认 safe=`/` 一致！）。
- headers 与 `send_sms` 相同（`Cookie` 用合并后的 `mail_cookies`），合并 Set-Cookie，`code == "S_OK"` 否则报 `短信校验失败：code=... summary=...`。
- 取 `sid`：`success_url = resp.loginSuccessUrl`（非空字符串），否则 `cookie_dict().get("Os_SSo_Sid")` 的值；若 `success_url` 含 `?` -> 解析 query 的 `sid` 第一个值，否则把 `success_url` 整体作为 `sid`。`sid` 为空 -> 报 `短信校验成功但未获取到 sid`。

**Step 2 `step2_get_artifact(sid) -> String`**：
- `rmkey = cookie_dict(mail_cookies).get("RMKEY")`，缺失/空 -> 报 `mail_cookies 缺少 RMKEY`。
- URL：`{MAIL_ARTIFACT_URL}?func=umc%3AgetArtifact&sid={sid}&cguid={ms}`（`sid` 需经 `encode_uri_component` 编码更稳妥，正常 sid 为纯字母数字不受影响）。
- 用空 body（`b""`）POST，headers **精确**：`Cookie: RMKEY={rmkey}`（**只发 RMKEY 这一个 cookie**，对齐 Python 第 533 行！）、`Content-Type: text/xml; charset=utf-8`、`Accept-Encoding: gzip`、`User-Agent: okhttp/4.12.0`。
- 解析响应 JSON `var.artifact`（非空字符串）-> `dycpwd`，否则报 `换取 artifact 失败`。

**Step 3 `step3_third_party_login(username, dycpwd)`**：
- 构造 body（对象字段）：
  ```json
  {
    "clientkey_decrypt": "l3TryM&Q+X7@dzwk)qP",
    "clienttype": "886",
    "cpid": "507",
    "dycpwd": "<dycpwd>",
    "extInfo": {"ifOpenAccount": "0"},
    "loginMode": "0",
    "msisdn": "<username>",
    "pintype": "13",
    "secinfo": "<sha1_hex('fetion.com.cn:'+dycpwd).to_uppercase()>",
    "version": "20250901"
  }
  ```
- 内部 `plain = sorted_json_stringify(&body)`，用 `KEY_HEX_1` 做 AES-192-CBC，payload `base64(IV||ct)` 以 UTF-8 ASCII 字节 POST 到 `SSO_LOGIN_URL`。
- 请求头精确：
  ```
  hcy-cool-flag: 1
  x-huawei-channelSrc: 10246600
  x-sdk-channelSrc: （空字符串头，可显式插入空值）
  x-MM-Source: 0
  x-UserAgent: android|23116PN5BC|android15|1.2.6|||1440x3200|10246600
  x-DeviceInfo: 4|127.0.0.1|5|1.2.6|Xiaomi|23116PN5BC||02-00-00-00-00-00|android 15|1440x3200|android|||
  Content-Type: text/plain;charset=UTF-8
  Accept-Encoding: gzip
  User-Agent: okhttp/3.12.2
  ```
- status 非 200 -> 报 `加密请求失败 HTTP {status}`（body 前 200 字符仅在与 token 无关时截取，thirdlogin 响应密文截断无泄漏风险）。
- 响应按 §2.7 解 layer1（`{` 开头直接 JSON，否则 base64 后前 16B IV CBC 解密）-> JSON `data`（hex 字符串）-> AES-128-ECB `KEY_HEX_2` 解密 -> 校验 `authToken` 与 `account` 非空 -> 设置 `self.authorization = make_auth(account, authToken)`、`self.account`、`self.user_domain_id = obj.userDomainId || ""`。

### 6.3 `fast_login_with_cookies() -> bool`

- 从 `cookie_dict(mail_cookies)` 取 `sid = Os_SSo_Sid.or(sid)` 与 `RMKEY`；任一缺失返回 `false`（不报错）。
- 调 `step2_get_artifact(sid)` -> `step3_third_party_login(self.account 或 cfg.username, dycpwd)`，两步任一失败返回 `false`（捕获异常不外抛），成功返回 `true`（由调用方负责持久化 DPAPI）。
- 注意 Python 的 `cookie_dict` 按 `";"` 切分再按首个 `"="` 切 `k,v`（`v` 里允许含 `=`），值**不**自动 URL 解码。附加兜底：若查找 `Os_SSo_Sid`/`RMKEY` 原始值后 `RMKEY` 为空而原串含 `%` 编码值，可再用 `percent_decode_str(v).decode_utf8_lossy()` 做一次尝试，但不得改变首次原始值优先的顺序。

### 6.4 `init(refresh: bool)` 与 `refresh_session`

- 非 `share` 类型：
  - `authorization` 为空：若有 `mail_cookies` 先尝试 `fast_login_with_cookies()`；失败且存在内存 username/password 才走密码登录，否则报需要登录的中文错（IPC 场景下绝不拿空密码去撞登录）。
  - `authorization` 非空且 `refresh == true`：调 `refresh_token()`；返回 false -> 报 `ERR_AUTH_EXPIRED:登录凭证已过期且自动刷新失败，请重新登录`（`commands` 层 `refresh_session` 可先尝试一次 `fast_login_with_cookies` 自救，失败再返回此错）。
- `personal_host` 为空时调 `route_policy()`。
- 登录态初始化/登录成功后若 `user_domain_id` 仍为空，而抓取的 Cookie 里有 `ud_id`，用 `ud_id` 补齐（对齐 browser_login 第 292 行）。

## 7. 登录候选提取算法（`protocol/login_extract.rs`）

### 7.1 基础函数

- `_b64_account(v: &str) -> String`：
  `b64decode_py(v)` -> UTF-8（忽略非法字节，Rust `String::from_utf8_lossy`）字符串 `s`。若（`s` 全为 ASCII 数字且 `s.len() >= 11`）或（`s` 含 `'@'` 且含 `'.'` 且字节长度 `< 100`）则返回 `s`，否则返回 `""`。
- `_json_field(v: &str, keys: &[&str]) -> String`：
  先对 `v` 做一次 `percent_decode`（Python `urllib.parse.unquote`）得到 `s`；`serde_json::from_str::<Value>(&s)` 解析：
  - 若解析结果是 `Value::String(inner)` -> 再对 `inner` 调一次 `serde_json::from_str`（对应 Python `if isinstance(obj, str): obj = json.loads(obj)`）；
  - 若最终是 `Value::Object(map)`：按 `keys` 给定顺序遍历，返回第一个 `map[k]` 为非空 `Value::String` 的值。
  - 任一步失败/无匹配 -> 返回 `""`。

### 7.2 `extract_candidates(cookies: &Map<String,String>, local_storages: &[Map<String,String>]) -> Vec<Candidate>`

`Candidate = (authorization_raw_without_basic_prefix: String, account: String, source: String)`。

- `merged_ls`：按 `local_storages` 顺序依次 `extend`（后面的覆盖同名 key）。
- `all_kv`：先放 `cookies`，再放 `merged_ls`（**localStorage 同名键覆盖 Cookie**，对齐 Python `{**cookies, **merged_ls}`）。
- 输出列表顺序**严格**如下，不得增删原有优先级：
  1. **优先级 1（直接 authorization / token）**：依次遍历 key `["authorization", "ORCHES-C-TOKEN", "AUTHORIZATION"]`，`val = all_kv.get(key)`：
     - `val` 小写以 `"basic "` 开头：取 `val[6..]`（原始字符串切片），`b64decode_py` 后 UTF-8 lossy 解码，若以 `"pc:"` 开头 -> 用 `splitn(3, ':')` 切得 `parts`（长度必为 3），push `(val[6..].to_string(), parts[1], key)`。
     - 否则若 `val` 非空且不以 `{` 开头：`b64decode_py(val)` 后 UTF-8 lossy，若以 `"pc:"` 开头 -> `splitn(3, ':')` -> push `(val.to_string(), parts[1], key)`。
  2. **解析账号 `account`**：
     - 先依次 `["logininfo", "ORCHES-I-ACCOUNT-SIMPLIFY", "LINK__logininfo"]` 调 `_json_field(val, &["account", "accountPhone", "msisdn"])`，首个非空即停止（`break`）。
     - 若仍为空，再依次 `["ORCHES-I-ACCOUNT-ENCRYPT", "ORCHES-C-ACCOUNT", "ENCRYPTACCOUNT", "account"]` 调 `_b64_account`，首个非空即停止。
     - 接着（注意 Python 对第二个循环**不 break**，全部 push）依次 `["logininfo", "ORCHES-I-ACCOUNT-SIMPLIFY", "LINK__logininfo"]` 调 `_json_field(val, &["authToken", "auth_token", "token"])`：若 `tok` 非空且 `account` 非空 -> push `(make_auth(&account, &tok), account, key)`。
  3. **优先级 3（auth_token cookie）**：`auth_tok = cookies.get("auth_token")`（非空才取）否则 `merged_ls.get("auth_token")`；若 `auth_tok` 非空且 `account` 非空 -> push `(make_auth(&account, &auth_tok), account, "auth_token")`。
  4. **附加兜底（放在原 1–3 之后，绝不改变上面优先级）**：URL-encoded Cookie 兜底 —— 对 `cookies` 中值包含 `'%'` 的项做 `percent_decode_str` 生成一份 `cookies_unquoted`（键不变），仅对 `cookies_unquoted` 单独跑一遍步骤 1–3 收集候选，追加到列表尾部。外部调用方随后按 `authorization` 字符串去重（保持首次出现顺序，`HashSet<String>` 判重 + `Vec` push）。

- 外部 CDP 的 `network_candidates`（从 `Network.requestWillBeSent` 抓到 `Authorization: Basic ...` 且解码 `pc:` 成功）放在 `extract_candidates` 结果**之前**合并（对齐 Python 第 281 行 `network_candidates + extract_candidates(...)`），再统一按 `auth` 去重。

## 8. 凭据存储（DPAPI）与内嵌登录窗口

### 8.1 DPAPI 与路径（`credential.rs`）

- 目录：`%APPDATA%\139PanNext\`（取 `std::env::var_os("APPDATA")`，缺失时退回 `tauri::path::BaseDirectory::AppData` 解析并大声报错；确保 `create_dir_all`）。
  - 凭据文件：`<dir>\credential.bin`（**只存 DPAPI 密文**，内容明文结构为 UTF-8 JSON `{"authorization": "...", "mailCookies": "...", "userDomainId": "...", "username": "..."}`）。
  - 配置文件：`<dir>\settings.json`（只存非机密项，见下方 schema）。
- **DPAPI 参数**：调用 `windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, DATA_BLOB}`（0.59 中结构名为 `DATA_BLOB`）：
  - `dwFlags = CRYPTPROTECT_UI_FORBIDDEN`（值 `1`，禁止弹系统 UI）。
  - CurrentUser 绑定（不传 `CRYPTPROTECT_LOCAL_MACHINE` 标志）。
  - `pOptionalEntropy` 使用固定应用熵字节 `b"139PanNext/v1"`（16B 内，指定 `DATA_BLOB{cbData, pbData}`，防止同用户其它恶意进程无成本盲解；`pbData` 指向 `Vec<u8>` 生命周期需覆盖调用）。
  - `pPromptStruct = null_mut()`，`pvReserved = null_mut()`，`szDataDescr` 加密传 `null`（解密传 `null_mut()`，若系统返回非空描述串，必须用 `LocalFree` 释放）。
  - 输出 `DATA_BLOB` 的 `pbData` 内存在 Rust 侧拷贝进 `Vec<u8>` 后**必须调 `LocalFree`（kernel32，`Win32::Foundation::LocalFree`，HLOCAL 类型转换）释放**，泄漏会导致长登录窗口多次验证内存增长。`CryptUnprotectData` 失败（例如换了 Windows 用户/重装系统后 SID 变更）返回中文错 `凭据解密失败，请重新登录` 并把损坏/异机 `credential.bin` 重命名为 `credential.bin.invalid-<ts>` 后按未登录处理，绝不 panic。
- **写入原子性**：先写 `credential.bin.tmp-<pid>`（同目录，`OpenOptions` `create_new(true)`），`sync_all()`，再 `std::fs::rename` 替换（Windows 下若目标已存在导致 `rename` 报错，使用 `MoveFileExW` `MOVEFILE_REPLACE_EXISTING` 或先备份再替换 —— 推荐直接用 `windows-sys` `MoveFileExW` flags `1` 原子替换，`settings.json` 同机制）。`settings.json` 写格式化 JSON（UTF-8，不带 BOM）。
- **`settings.json` schema（serde camelCase）**：
  ```json
  {
    "type": "personal_new",
    "cloudId": "",
    "clientType": "web",
    "linkId": "",
    "providerRoot": "",
    "userDomainId": "",
    "username": "",
    "transfer": {
      "downloadConcurrency": 4,
      "uploadConcurrency": 2,
      "defaultDownloadDir": "",
      "maxUploadBps": 0,
      "maxDownloadBps": 0
    }
  }
  ```
  `defaultDownloadDir` 为空串时惰性初始化为 `<系统 Downloads 目录>\139PanNext`（`%USERPROFILE%\Downloads\139PanNext`，首次校验/创建后写回 `settings.json`）。加载时做范围校验：`downloadConcurrency` clamp 到 `1..=32`（缺失默认 4），`uploadConcurrency` clamp 到 `1..=16`（缺失默认 2），速率 `<0` 归 0（0 表示不限速）。设置并发范围校验与 `clamp` 值必须与实际生效一致（§10.8）。
- **导入旧配置 `import_legacy_config()`**：
  - 仅当用户在前端**显式点击**「导入旧版配置」触发该命令时执行。
  - 只读打开 `<用户 HOME>\.cmcc139.json`（`USERPROFILE` 环境变量，绝不写/不删/不重命名它！）；不存在 -> 返回 `ERR_NOT_FOUND:未找到旧版配置文件 ~/.cmcc139.json`；JSON 损坏 -> `ERR_CONFIG:旧版配置 JSON 解析失败：...`。
  - 提取 `authorization`、`mail_cookies`、`user_domain_id`、`username`、`type`、`cloud_id`、`client_type`、`link_id`（snake_case 旧键）合并进内存会话与非机密 `settings`。
  - 若 `authorization` 非空先跑 `refresh_token`（如需）+ `route_policy` 验证可用；若失败但 `mail_cookies` 非空可尝试 `fast_login_with_cookies`；验证通过则写 DPAPI `credential.bin` + `settings.json` 并返回最新 `AppStatus`；验证失败返回明确中文错且不破坏当前已登录状态（先把新候选放进临时 client 验证，成功后才替换全局会话状态 —— 所有登录/导入都必须「临时 client 验证成功后再换入全局状态」，这是铁律！）。
- **退出登录 `logout()`**：
  - 关闭并清理内嵌登录窗口任务（若正在登录则先置取消标志并 `await` 窗口销毁完成）。
  - 对内存 `authorization`、`mail_cookies` 调 `zeroize()` 后清空，清 `_dir_cache` / `quota_cache` / hosts。
  - 删除 `credential.bin`（若不存在视为成功）。`settings.json` 保留 `type`/`cloudId`/`clientType`/`transfer` 偏好，但清空 `username` 与 `userDomainId` 后原子重写。
  - **绝不触碰** `~/.cmcc139.json`、绝不触碰外部浏览器真实 profile、绝不影响自启项。

### 8.2 内嵌登录窗口创建（Tauri 2.13.1 实测源码核对结论）

`login_window.rs` 中通过 `WebviewWindowBuilder::new(&app, "login", WebviewUrl::External("https://yun.139.com/".parse().unwrap()))` 创建：

- **关键纠偏（`profile_identifier` 在 Windows 不生效！）**：已核对本地 cargo registry `tauri-runtime-wry 2.14.0/src/lib.rs` 第 4843 行与 `tauri-runtime 2.13.1/src/webview.rs` 第 376 行：`.profile_identifier([u8;16])` 被包在 `#[cfg(any(target_os = "macos", target_os = "ios"))]` 分支里，仅映射 WKWebsiteDataStore UUID，**在 Windows 上完全忽略**。
  - 在 Windows 上隔离登录会话的正确方法是 **`.data_directory(path)`**：传入 `%APPDATA%\139PanNext\webview2-login-profile`（独立 WebView2 UserDataFolder，与主窗口默认目录完全隔离 Cookie/localStorage/缓存；wry 会为该目录建立独立 `WebContext` 和 WebView2 环境）。此目录**持久保留**（方便下次打开时已有 139 登录态直接复用），退出应用不删；`logout()` 也不删它（如需彻底清空，可通过登录窗内退出或后续提供「清除登录窗缓存」按钮，首版仅文档说明）。
  - 窗口属性：`title("中国移动云盘登录")`、`.inner_size(1100.0, 780.0)`、`.center()`、`.resizable(true)`。UA **默认保持系统 WebView2 UA**（不主动调 `.user_agent()`）；仅当实测 139 页面因 UA 异常拒绝登录时，才用 §3.1 `UA_BROWSER`（Edge 兼容 UA）。
  - 登录窗**不**加入 `capabilities/default.json` 的 `windows` 列表（其 label 不在能力白名单内，远程网页拿不到 `dialog`/`clipboard`/`notification`/自定义文件命令能力）。
  - 单例与并发：若已存在 label `"login"` 的 `WebviewWindow` 且登录任务仍在运行，`login_embedded_start` 直接返回当前进度（幂等，不重复开第二扇窗）；已存在但任务已结束则先 `close()` 旧窗再新建。
  - 进度状态在 `login_window`/`commands` 共享 `Arc<Mutex<LoginProgress>>`，每次更新同时 `app.emit("login://status", progress)`。`login_embedded_cancel` 设置 `CancellationToken`（tokio_util `CancellationToken` 或 watch channel），退出轮询循环并 `await` 窗口 `close()`，进度置 `{ running: false, done: false, error: "已取消登录" }` 并 emit（或 error 为 null、stage=`canceled` —— 按 IPC_CONTRACT 定义：`error` 为中文说明、done=false，前端按 `running==false` 停止 loading）。

### 8.3 内嵌窗数据回传通道 A：JS Hook + `document.title` 分片确认协议（已核对 API 可行性）

**为什么不能用 `webview.eval` 直接拿返回值**：Tauri `webview.eval(js)` 是 fire-and-forget（无返回值回传）。而 `document.title` 在 WebView2 中同步映射到原生 `DocumentTitle`，Tauri `webview.title()`（`tauri-runtime` `Webview::title`）可同步读取，配合 `.initialization_script(...)` 注入与定时 `eval` 驱动可做到**不丢片的确定性读取**。

注入脚本要点（用 `initialization_script` 注入，并在开头 `if (window.top !== window) return;` 防 iframe 重复注入）：

1. 捕获 `Authorization` 头（业务请求）：包裹 `window.fetch` 与 `XMLHttpRequest.prototype.setRequestHeader`/`open`，凡发现 `authorization` 头（不区分大小写）就 push 进 `window.__capAuths` 数组（去重，最多保留最近 8 个），原样执行原函数不影响页面正常请求。
2. 组装快照对象（每次变更或每 800ms 由页面侧定时器重建）：
   ```js
   {
     auths: window.__capAuths.slice(-4),              // 最多 4 条，控制总长
     cookies: document.cookie || "",                  // 非 HttpOnly Cookie 字符串
     ls: Object.fromEntries(Object.keys(localStorage)
       .filter(k => /auth|token|account|login|ud_id|ORCHES/i.test(k))
       .map(k => [k, localStorage.getItem(k)]))        // 与 browser_login.py 同一正则
   }
   ```
   编码 `raw = encodeURIComponent(JSON.stringify(snapshot))`，固定按 `CHUNK = 3000` 字符切片（每片纯 ASCII，绝无多字节截断问题），总片数 `total`（若快照巨大，`total` 上限 40 片即约 120KB，超出时优先截断非关键 ls 大值、保留 `auths`/`cookies`/`ud_id` —— 实际上常规载荷仅 1–3 片）。
3. **确认式分片握手（解决 1.5s 轮询漏读快切分片的竞态）**：
   - 页面侧维护 `window.__cmcapAck = 0` 与单调版本号 `ver`（快照内容哈希/递增整数变化时 `ver++`）。页面侧每 300ms 执行：`document.title = "CMCAP1:" + ver + ":" + ack + ":" + total + ":" + chunks[ack]`（`ack` 越界时夹到 `total-1`）。
   - Rust 每 1500ms 轮询：
     a. 先 `let _ = webview.eval(format!("window.__cmcapAck = {};", next_chunk_idx));`（`next_chunk_idx` 初值 0）。
     b. 读取 `webview.title()`，正则/手工 split 解析前缀 `CMCAP1:ver:idx:total:chunk`：只有当解析出的 `ver == 当前正在收集的版本`（首次读到该 `ver` 时锁定它并重置收集 map）且 `idx == expected_idx` 时，把 `chunk` 存入 `BTreeMap<usize, String>`；随后 `expected_idx += 1`，下一轮第 a 步就会把 `next_chunk_idx = expected_idx` 发给页面。
     c. 当收齐 `0..total` 全部片 -> 顺序拼接 -> `percent_decode_str` -> UTF-8 -> JSON 解析得到 `auths/cookies/ls`；随后把 `next_chunk_idx` 归 0 重新拉下一轮（或已验证成功后关闭窗口停止轮询）。若页面 `ver` 中途变大导致后续片属于新版本，把新 `ver` 片暂存新 map，旧 map 若已收齐先按旧版本处理（不影响登录态新鲜度，旧候选验证失败会自动在下轮新版本重试）。
   - 超时保护：内嵌登录最长等待 `300s`（与外部浏览器一致，进度文案提示最长 300 秒；用户关窗 = 取消任务，监听 `on_window_event(Destroyed)` 结束任务，结束时绝不 panic）。窗口销毁回调里不要 `block_on` 主线程死锁，只发信号到异步任务 channel，异步任务里关闭。

### 8.4 内嵌窗数据回传通道 B：HttpOnly 全量 Cookie（含 Cargo 依赖与线程约束）

**首选实现（零额外 Cargo 依赖、Tauri 2.13 内建）**：直接调用 `login_win.cookies()`（返回 `tauri::Result<Vec<cookie::Cookie<'static>>>`，cookie 类型来自 wry/tauri re-export 的 `cookie` crate —— 在 Cargo 里显式加 `cookie = "0.18"` 以对齐类型名，或干脆只用 `.name()` / `.value()` / `.domain()` 方法不引用具体类型路径）。

- 已核对 wry `0.58.2/src/webview2/mod.rs`：`cookies()` 以 `PCWSTR::null()` 调 `CookieManager::GetCookies(NULL, ...)`，返回**全部域（含 HttpOnly）的 Cookie**，并在主线程内用 `webview2_com::wait_with_pump` 泵消息等待异步完成。`cookies_for_url("https://yun.139.com/")` 则只取该域。`tauri-runtime-wry` 的 `cookies()` 内部走 `run_on_main_thread_with_webview_blocking` —— **必须在非主线程的 async worker 任务里调用**（我们的 tokio worker 就是后台线程，安全；绝不能在主线程事件回调里同步调用 `cookies()` 造成主线程自等死锁！）。
- 从返回的 `Vec<Cookie>` 组装两个来源传给候选提取：
  - `cookies_map`：同名 Cookie 冲突时，`domain` 含 `yun.139.com` 或 `10086.cn` 的优先（复用 §9 同名域优先算法）。
  - `mail_cookies_str`：所有 domain 含 `mail.10086.cn` 或 `10086.cn` 的 `name=value`（特别是 `Os_SSo_Sid`、`RMKEY`）拼 `"; "` 分隔；`ud_id` cookie 取 `cookies_map["ud_id"]` 补 `user_domain_id`。
- **备选实现（仅当 `cookies()` 不足需指定 URI 精细读时）**：`login_win.with_webview(move |platform| { ... })`。注意：
  - closure 签名为 `FnOnce(Box<dyn Any>) + Send + 'static`，由 Tauri 调度到**主线程执行且 `with_webview` 立即异步返回（不返回 closure 的结果）**。结果必须通过 `std::sync::mpsc::channel()` 或 `tokio::sync::oneshot::channel()` 发回，async 端 `await rx`（tokio oneshot）或 `tokio::task::spawn_blocking` 里 `rx.recv()` 等待，**严禁在 closure 内 `tokio::runtime::Handle::block_on` 或在 async 任务里 `std::sync::mpsc::Receiver::recv()` 阻塞 executor worker**。
  - Windows 下 downcast 类型为 `tauri_runtime_wry::webview::Webview`（字段 `controller: ICoreWebView2Controller`、`environment: ICoreWebView2Environment`，来自 `webview2-com 0.39.1`）。取 `controller.CoreWebView2()?` -> `CookieManager()?` -> `GetCookies(uri_hstring, &GetCookiesCompletedHandler::create(Box::new(move |err, list| { ... tx.send(...) })))`，随后 `webview2_com::wait_with_pump(rx)`（wry 第 1856-1890 行同款写法，`GetCookiesCompletedHandler` 由 `webview2_com` 根导出，需 `use webview2_com::Microsoft::Web::WebView2::Win32::*; use webview2_com::*;`）。首选 `login_win.cookies()` 已经封装了这一切，后端**默认用首选方案即可**，把 `with_webview` 留作调试兜底。

### 8.5 内嵌窗候选验证与登录成功闭环

每 1.5s 把「通道 A 的 auths + cookies/ls 提取候选 + 请求头抓到的 Authorization」和「通道 B 的全量 Cookie/localStorage 提取候选」按 §7 合并去重，逐个候选验证（对齐 Python `browser_login.py` 第 283–316 行 + team-lead 要求）：

1. 构造**临时** `CmccClient`（复用当前非机密 settings 的 `type/cloudId/clientType`），`auth` 去掉开头 `Basic `（大小写不敏感）后设为 `authorization`，`account` 用候选自带 account（为空则从 `auth_account` 兜底）。
2. 真实请求验证：调 `tmp.route_policy()`（30s 超时，验证候选期间用独立短超时 15s 防卡死轮询）。若失败：记录 `last_error`（脱敏）并尝试下一个候选。
3. 验证成功后：
   - `tmp.user_domain_id = cookies.get("ud_id")`（非空）否则保留原值/step3 值。
   - 把 Cookie 里的 `Os_SSo_Sid`、`RMKEY`（以及存在的 `sid`）**合并**进 `mail_cookies` map（更新这两个 key，保留已有其它键，拼 `"; "`；若两者一个都没有则保留原 `mail_cookies` 不动），而不是清空覆盖其它有用键。
   - 尝试 `tmp.init(refresh=false)`（`personal_host` 已有缓存则无需重查路由）。
   - 把 `tmp` 会话**一次性换入**全局受管会话（`Arc<TokioRwLock<CmccClient>>` 写锁替换；写锁只持有换指针的极短同步段，绝不持锁跨 `.await`）。
   - 写 DPAPI `credential.bin` + 原子更新 `settings.json`（`username`、`userDomainId` 等）。
   - 更新进度为 `{ running:false, mode:"embedded", stage:"success", message:"登录成功", done:true, error:null }` 并 `emit("login://status", ...)`，然后关闭 `"login"` 窗口（`login_win.close()`）。
4. 若直接候选都没成功但 `cookies` 同时含 `Os_SSo_Sid` 和 `RMKEY`：走 `fast_login_with_cookies` 回退（对齐 Python 第 304–315 行），成功则补 `user_domain_id`（`ud_id` cookie）与 `route_policy` 后按上面同样方式持久化、emit 成功并关窗。

## 9. 外部浏览器兜底（`protocol/browser_fallback.rs`）

严格对齐 `browser_login.py` 并用纯 Rust 重写，不依赖 Python、websocket-client、chromedriver。

1. **浏览器查找**：按顺序检查环境变量 `CMCC139_BROWSER`（非空且存在） -> `C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe` -> `C:\Program Files\Microsoft\Edge\Application\msedge.exe` -> `C:\Program Files\Google\Chrome\Application\chrome.exe` -> `C:\Program Files (x86)\Google\Chrome\Application\chrome.exe` -> `C:\Program Files\Chromium\Application\chrome.exe`（仅 Windows 桌面端）。找不到返回 `ERR_BROWSER_NOT_FOUND:未找到 Edge/Chrome 浏览器，请检查安装路径`。可用 `where msedge` 兜底查找 PATH。
2. **空闲端口**：`std::net::TcpListener::bind("127.0.0.1:0")` 取 `local_addr().port()` 后 drop listener（最多尝试 3 次端口）。
3. **专属临时 profile 与 RAII 安全清理**：
   - 路径：`std::env::temp_dir().join(format!("cmcc139-browser-{}", 随机12位hex))`。用 `std::fs::create_dir(&path)` **排他创建**（已存在则换随机名重试，最多 10 次），只有 `create_dir` 成功后 RAII guard 的 `owned = true`。
   - Drop 时校验：目录名前缀必须是 `cmcc139-browser-` 且父目录 == `std::env::temp_dir()`；先用 `fs::symlink_metadata` 检查 `file_type().is_symlink()`，若是符号链接/联接点**绝不递归 `remove_dir_all`**（只删链接本身或直接跳过并记警告日志），普通目录才 `fs::remove_dir_all(&path)`。忽略清理失败但 `eprintln!` 记一行不含路径敏感信息的日志（或含路径无密钥可记）。
4. **拉起进程**（`tokio::process::Command`）：
   参数：`--remote-debugging-port={port}`、`--user-data-dir={profile}`、`--no-first-run`、`--no-default-browser-check`、`--disable-features=Translate`、`--window-size=1280,860`、`https://yun.139.com/`。stdout/stderr `Stdio::null()`。Windows 下 `.creation_flags(0x08000000)`（`CREATE_NO_WINDOW`）。
5. **等待 CDP 就绪**：最多循环 100 次（约 20s，每次间隔 200ms；每轮先 `child.try_wait()` 若已退出立即报 `ERR_BROWSER_EARLY_EXIT:浏览器进程提前退出`），用 `local_client`（`.no_proxy()`）GET `http://127.0.0.1:{port}/json/version`，拿到 `webSocketDebuggerUrl` 字符串即成功；超时未连上报错。
6. **CDP WebSocket 客户端**（`tokio_tungstenite::connect_async(ws_url)`）：
   - 单连接按 `"id"` 多路复用：一个 writer task（或 `tokio::sync::mpsc` 发请求帧）+ 一个 reader task 循环读消息文本：含 `"id"` 则查 `HashMap<u64, oneshot::Sender<Value>>` 发回 `result`（超时 10s 清理 pending）；含 `"method"` 则 push 到 `Arc<Mutex<VecDeque<Value>>>`，超过 600 条弹出最老 300 条（对齐 Python `len>600 -> del [:300]`）。注意并发调用 `cdp.call` 自增 `seq` 用 `AtomicU64` 保证唯一 id。
   - 浏览器级根连接（不传 `sessionId`）：`Storage.getCookies`（`params: {}`）—— **这是跨所有域（含 `mail.10086.cn`）拿全量 Cookie 的正确接口**。浏览器级 `Network.getCookies` **无效**，禁止只在根会话调它！
   - 每轮 `GET http://127.0.0.1:{port}/json/list`（timeout 2s）取 targets，对 `type == "page"` 的 target：首次通过 `Target.attachToTarget {"targetId": tid, "flatten": true}` 拿 `sessionId` 缓存到 `HashMap<targetId, sessionId>`（若 target 已关闭可从列表剔除旧 session），并在该 `sessionId` 上 `Network.enable`（只需 attach 时调一次，Python 是 attach 时调一次，后续轮不重复 enable）。对该 page session 调 `Network.getCookies`（合并进 `cookie_items`）和 `Runtime.evaluate`（表达式与 Python 第 238 行完全一致，过滤 localStorage 正则，`returnByValue: true`）。
7. **Cookie 合并域优先级**（复刻第 250–258 行）：遍历 `cookie_items` 的 `{name, value, domain}`，`name` 非空才处理：若 `name` 已存在于 map 且当前项 `domain` 既不含 `yun.139.com` 也不含 `10086.cn`，则跳过（不覆盖已有值）；否则 `insert(name, value)`。
8. **三通道候选与验证**：`network_candidates`（扫描 `cdp.events` 里 `method == "Network.requestWillBeSent"` 的 `params.request.headers` 中大小写不敏感的 `authorization` 头，`Basic ` 开头且解出 `pc:` 前缀的 `(auth_raw, account, "请求头")`）+ `extract_candidates(&cookies, &local_storages)`，合并去重后逐个按 §8.5 步骤验证（真实 `route_policy()` + `ud_id` 补 `user_domain_id` + 合并 `Os_SSo_Sid`/`RMKEY` 到 `mail_cookies` + 写 DPAPI + emit 成功）。之后同样做 `Os_SSo_Sid`+`RMKEY` 的 `fast_login_with_cookies` 回退。每 1.5s 一轮，最长 300s（参数 timeout 默认 300），每隔 15s 推送一次「等待登录完成... 如页面要求短信/滑块验证，请在浏览器窗口中完成」进度事件。
9. **取消/超时/正常结束的「退出静止」清理（严格执行，不遗留孤儿浏览器进程）**：
   - 先 `cdp.call("Browser.close", ...)`（带 2s 短超时，失败忽略记日志）并关闭 WebSocket。
   - `child.kill().await`（忽略已退出错误）**并且必须 `child.wait().await`** 确认进程真正退出（超时 5s 未完成再强杀等待），防止 Edge 子进程持锁导致 profile 目录删除失败。
   - 最后触发 RAII `TempProfileGuard` 清理专属临时目录（若文件仍被后台残留进程锁住，重试 3 次每次间隔 300ms，仍失败则记录告警而非阻塞退出）。外部用户自己打开的浏览器（非本函数拉起）绝不被关闭。

## 10. 内建 aria2 下载引擎与下载管理（`download.rs`）

### 10.1 `aria2c.exe` 打包、路径解析与进程生命周期

- **二进制来源与放置**：官方 aria2 1.37.0 Windows 64-bit 静态发行版 `aria2c.exe`，存放为 `src-tauri/binaries/aria2c-x86_64-pc-windows-msvc.exe`（源码仓库与 NSIS 安装包仅分发这一个经核对的官方二进制；在交付文档记录版本与 SHA256）。`tauri.conf.json` 的 `bundle.externalBin` 配 `["binaries/aria2c"]`。
- **运行时路径解析顺序**（返回首个存在的绝对路径）：
  1. `<当前 exe 所在目录>/aria2c.exe`（Tauri dev target 目录与 NSIS 安装目录下 externalBin 的实际落点）。
  2. `<当前 exe 所在目录>/aria2c-<target-triple>.exe`（防御性兜底）。
  3. 开发态兜底：`Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries/aria2c-x86_64-pc-windows-msvc.exe")`。
  都不存在 -> 返回 `ERR_ARIA2_CONNECT:aria2 下载引擎文件缺失（aria2c.exe 未找到），可尝试重新安装应用或重启下载引擎`。
- **惰性拉起策略**：应用启动时初始化 `Aria2Manager` 状态为 `Starting` 并在后台 `tokio::spawn` 预启动引擎（提前拉起有利于用户在下载页秒加任务；同时若用户只用上传/浏览，1 个空闲 aria2 进程内存开销极小且退出时统一回收）。`add_*_download` / `restart_aria2_engine` / `changeGlobalOption` 前统一调 `ensure_running()`（幂等加锁防并发重复拉起：用一个 `tokio::sync::Mutex<()>` 只保护「检查存活 -> 若未运行则 spawn+握手」的启动段，握手在锁内完成最长 5s，普通 RPC 请求**绝不持有该启动锁**）。
- **启动参数与随机 RPC 密钥**：
  - `port`：绑 `127.0.0.1:0` 获取空闲端口（同 §9.1）。
  - `rpc_secret`：`rand::rngs::OsRng` 生成 32 个 ASCII hex 字符（16 随机字节 hex 编码）。仅存 Rust `Aria2Manager` 内存与进程启动参数，**绝不通过任何命令/事件/日志返回前端**，不写进 `settings.json`。
  - 工作目录与临时文件目录：`%APPDATA%\139PanNext\aria2\`（`create_dir_all` 确保存在）。
  - 参数列表：
    ```
    --enable-rpc=true
    --rpc-listen-all=false
    --rpc-allow-origin-all=false
    --rpc-listen-port={port}
    --rpc-secret={secret}
    --dir={当前生效的 default_download_dir}
    --max-concurrent-downloads={settings.transfer.downloadConcurrency}
    --continue=true
    --auto-file-renaming=true
    --allow-overwrite=false
    --file-allocation=none
    --max-connection-per-server=4
    --min-split-size=4M
    --summary-interval=0
    ```
    注意 `--rpc-allow-origin-all=false` 与 JSON-RPC `token` 鉴权双保险（HTTP POST 携带 token 不依赖 CORS）。若用户系统 HTTPS 证书链报错（aria2 官方 Windows 构建 SSL 后端校验问题），可在同一 `aria2` 数据目录放置随包核对的 `cacert.pem` 并追加 `--ca-certificate=<路径>`（仅当该文件存在时追加，不做不存在路径硬传）。`--save-session` 默认**不开启**（避免启动时 `--input-file` 不存在报错；下载任务元数据由 Rust 自己持久化到 `downloads.json`，aria2 重启后依靠 Rust 缓存重连或重建）。
- **Windows 无黑窗拉起**：`tokio::process::Command::new(aria2_path)`，stdout `Stdio::piped()`（或日志环形缓冲文件，优先 `Stdio::null()` 或后台持续排空 task 防管道写满卡死子进程 —— **硬约束：若 piped stdout/stderr 必须 spawn 后台 task 持续读走并只保留最后 200 行用于诊断，绝不不读管道！**），stderr 同理；`.creation_flags(0x08000000)`（`CREATE_NO_WINDOW`），`.kill_on_drop(true)` 作为兜底安全网（显式 shutdown/kill 仍是主路径）。
- **就绪握手**：spawn 后每 100ms 尝试一次 `aria2.getVersion`（`params: ["token:<secret>"]`），最多 50 次（5s）；每轮同时检查 `child.try_wait()`，若子进程已退出立即标记 `error` 状态、emit `download://status`，返回 `ERR_ARIA2_CONNECT:aria2 启动后立即退出（退出码 {code}）`（附 stderr 尾部不含 secret 的 200 字诊断）。握手成功后将状态置 `Running`、用 `changeGlobalOption` 确认应用一次 `max-concurrent-downloads` 与下载目录，emit `download://status`（`{ state: "running", message: "下载引擎运行中" }`）。
- **崩溃检测与自动重启**：后台监督 task 每 2s 检查 `child.try_wait()`（用独立轻量 `Mutex<Option<Child>>` 或监督通道，不让锁跨越 `.await` 超过必要范围）。若非用户主动关停而检测到子进程退出：
  - 立即把状态置为 `disconnected`，emit `download://status`（`{ state: "disconnected", message: "aria2 下载引擎连接断开，正在自动重启..." }`）。
  - 最多自动重启 2 次（间隔 1s / 2s），重启成功后按 `downloads.json` 持久化的未完成任务元数据（`status` 非 complete/removed 的云盘与 URL 任务）重新 `addUri` 恢复队列（`continue: "true"` 断点续传，保存旧->新 `gid` 映射与 `createdAt`）。
  - 若自动重启仍失败，保持 `error` 状态并 emit `download://status`（`state: "error"`，message 提示「下载引擎连接失败，请点击重启下载引擎」），此后前端所有下载操作返回 `ERR_ARIA2_CONNECT:aria2 下载引擎连接失败，可尝试重启下载引擎`。
- **退出清理**：监听 Tauri `RunEvent::ExitRequested`（或 `.on_window_event` 主窗 CloseRequested 时不退出仅隐藏托盘是另一行为 —— 本项目托盘最小化仅手动运行时行为，退出以 `RunEvent::ExitRequested` / 菜单退出为准）执行：先置 `shutting_down = true` 停止轮询与自动重启，RPC 调 `aria2.shutdown`（timeout 2s，忽略返回错误）-> `child.wait()` 最多等 3s -> 未完成则 `child.kill().await` 并再次 `child.wait().await`。保证退出时 aria2 进程一并回收，不留孤儿占端口。

### 10.2 JSON-RPC over HTTP 协议与 1s `system.multicall` 轮询

- 端点：`POST http://127.0.0.1:{port}/jsonrpc`，固定走 `local_client`（`.no_proxy()`、`.connect_timeout(2s)`，每次 RPC 请求包 `.timeout(Duration::from_secs(4))`；1s 轮询的 multicall 请求超时设 `3s`）。
- 请求体：
  ```json
  {"jsonrpc":"2.0","id":"req-<单调递增u64>","method":"aria2.addUri","params":["token:<secret>", ["https://..."], { ...options }]}
  ```
  所有方法的 `params` **首元素恒为字符串 `"token:{secret}"`**（后续才是各方法参数，绝不漏 token 或放错位置）。解析响应 JSON：若有 `"error"` 字段 -> 按 method 语义返回中文错误（`message` 字段可含 aria2 英文码，映射友好中文后拼接，若 `message` 不含敏感 token 可直接附简短摘要；若响应连接失败/超时/非 JSON 且子进程已退出 -> `ERR_ARIA2_CONNECT:...`）。
- **1s 轮询循环（避免 N 次 RPC）**：用一次 HTTP POST 调 `system.multicall`：
  `params` 为 `["token:<secret>", [ ... ]]` —— 注意：**aria2 的 `system.multicall` 是特例！** 官方协议中 `system.multicall` 第一个参数就是 `methods` 数组，**不接受 `token:` 作为首参**（aria2 的 `system.*` 方法豁免 token 鉴权，token 加在**内层每个子调用**的 `params` 数组首元素里！）。
  正确 `system.multicall` 请求 `params` 形状（务必写对，否则 multicall 鉴权失败）：
  ```json
  [
    [
      {"methodName":"aria2.tellActive",   "params":["token:<secret>", ["gid","status","totalLength","completedLength","downloadSpeed","errorCode","errorMessage","files"]]},
      {"methodName":"aria2.tellWaiting",  "params":["token:<secret>", 0, 200, ["gid","status","totalLength","completedLength","downloadSpeed","errorCode","errorMessage","files"]]},
      {"methodName":"aria2.tellStopped",  "params":["token:<secret>", 0, 100, ["gid","status","totalLength","completedLength","downloadSpeed","errorCode","errorMessage","files"]]},
      {"methodName":"aria2.getGlobalStat","params":["token:<secret>"]}
    ]
  ]
  ```
  外层包为 `{"jsonrpc":"2.0","id":..., "method":"system.multicall", "params": [ [上述 4 个对象] ]}`。返回 `result[0]` 是长度为 4 的数组，每项为 `[子调用result]`（`system.multicall` 子调用返回值包装在单元素数组里，失败项则是对象含 faultCode/faultString —— 解析时兼容 `[value]` 单元素数组包装，提取 `item[0]`）。
  - **内嵌 `"files"` 键优化**：`tellActive/tellWaiting/tellStopped` 的 keys 列表直接包含 `"files"`，aria2 会一并返回文件列表（每项含 `path`、`length` 等），这样**不需要对每个任务再发一次 `aria2.getFiles`**（N 次 RPC 降为固定 1 次 multicall POST）。仅在个别返回缺 `files` 且需要文件名兜底时，才在罕见情况调 `getFiles` 或退化为从 `gid`/`url` 推导。
  - **字符串数字解析（aria2 著名坑）**：`totalLength`、`completedLength`、`downloadSpeed` 在 aria2 返回中是**字符串数字**（如 `"10485760"`），但也可能有库/版本返回纯 JSON 数字。写一个 serde 自定义反序列化器 `de_u64_flexible`：先尝试 `Value`：`Value::String(s)` -> `s.trim().parse::<u64>().unwrap_or(0)`；`Value::Number(n)` -> `n.as_u64().unwrap_or_else(|| n.as_f64().unwrap_or(0.0) as u64)`；其它 -> `0`。`errorCode` 也按字符串/数字兼容读成 `Option<String>`（`"0"` 视为 None）。
  - 名称/目录/输出名推导（DownloadTask 的 `name`、`dir`、`out`）：
    - `out` = `files` 第一个元素的 `path` 取 `file_name()`（若不存在则取 URL 末段去 query 后解码文件名，再不行用 `gid`）。
    - `dir` = 取 `files[0].path` 的父目录（文件路径形如 `<dir>\<out>`）；或优先用 Rust 侧 `gid` 元数据里保存的 `dir`/`out`（因为 `addUri` 时是我们传进去的，最准）。`name` = 元数据里的展示名（云盘原始文件名）或 `out`。
  - `progress`：`total = parse(totalLength)`，`completed = parse(completedLength)`；`total > 0` 时 `(completed as f64 / total as f64).clamp(0.0, 1.0)`，否则 `0.0`。`speedBps = parse(downloadSpeed)`。`createdAt`（毫秒 epoch）优先取 Rust 侧元数据缓存（按 `gid` 查），aria2 本身不提供 `createdAt`，缺失时用 `now_ms` 并写回缓存，保证同一任务创建时间稳定不跳变。
  - **元数据映射缓存与持久化**：`Aria2Manager` 持有 `gid_meta: HashMap<String, DownloadMeta>`（`std::sync::RwLock` 或 `Mutex`，**锁内绝不 `.await`**），`DownloadMeta { name, dir, out, sourceKind: "cloud"|"url", remotePath: Option<String>, url: String, headersKind: bool, createdAt: i64 }`。`gid` 本身就是 `DownloadTask` 的主键（无需额外映射 taskId↔gid；若 `addUri` 因自动重启产生新 gid，则在缓存里把旧 gid 的 `meta` 迁移到新 gid 并删除旧键，同时在 `downloads.json` 原子保存一份 `Vec<(gid, DownloadMeta)>`，启动时读回）。这保证云盘任务失败/重试时能找回 `remotePath` 去重新解析最新直链。
  - **事件推送策略**：每次 1s multicall 后组装完整 `Vec<DownloadTask>`（排序：`active`/`waiting`/`paused` 在前按 `createdAt` 倒序，`complete`/`error`/`removed` 在后按 `createdAt` 倒序，或者统一按 `createdAt` 倒序 —— 选**统一按 `createdAt` 倒序**最简单可预期），与上一次成功发送的快照比较（可比较序列化后的 JSON 字符串或关键字段哈希）：有变化才 `app.emit("download://updated", DownloadUpdatedPayload { tasks })`。**`download://updated` 统一用全量快照 `{ tasks: DownloadTask[] }`**（区别于上传 `transfer://updated` 的单任务 `{ task }`，因为 multicall 一次原子反映多个任务迁移，快照模式零丢失、前端零合并负担）。另外每次执行 `add/pause/unpause/remove/retry` 等变更命令成功后立即触发一次即时 `poll_once()`（不等满 1s），让前端 100ms 内看到状态变化。`list_downloads` 命令返回当前缓存的最新快照（页面首次进入先调它立即可见，无需等下一个 1s 周期）。

### 10.3 添加下载任务的 `aria2.addUri` 参数与文件名清洗

- `option` 字典（值在 aria2 option 中惯例用字符串，统一字符串避免类型坑）：
  - `"dir"`：规范化后的**绝对路径**（`validate_download_dir` 通过的路径或前端显式传入并校验通过的 `dir`；前端没传 `dir` 一律用当前持久化的 `default_download_dir`，绝不传空串给 aria2）。
  - `"out"`：安全文件名（见下清洗规则 + 同名冲突处理）。
  - `"continue"`：`"true"`。
  - `"split"`：`"4"`，`"max-connection-per-server"`：`"4"`（云盘 OBS 预签名分片支持多连接 Range；普通 URL 若服务器不支持多连接 aria2 会自动回落单连接）。
  - `"auto-file-renaming"`：`"true"`（作为冲突兜底）。
  - **请求头**：**仅云盘直链**（`sourceKind == "cloud"`）时传 `"header": ["Origin: https://yun.139.com", "Referer: https://yun.139.com/"]`；普通手动粘贴的 HTTP(S) URL（`sourceKind == "url"`）**绝不**附带云盘 Referer/Origin（避免防盗链误判或泄露不必要头）。`addUri` 参数为 `["token:<secret>", [uri], options]`。
- **文件名清洗 `sanitize_filename(raw) -> String`**：
  1. 取 `raw` 的纯文件名部分（剥离任何目录前缀：按 `/` 与 `\` 切最后一段，防路径穿越 `../../evil.exe`），去除首尾空白（含空格与制表符）。
  2. 替换 Windows 非法字符 `<>:"/\|?*` 与控制字符（U+0000–U+001F）为全角下划线或 `_`（统一 `_`）。
  3. 去掉末尾的 `.` 和空格（Windows 禁止文件名以点或空格结尾，`.` 结尾会导致创建失败）；若结果为空、或等于 `.`/`..` -> 用 `"download"`。
  4. Windows 保留设备名（大小写不敏感，含扩展名前缀匹配主名）：`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`（以及 `COM0`/`LPT0` 防御性处理）——若主文件名（首个 `.` 之前的部分）命中上述名单，在名称前加 `_`（例如 `CON.txt` -> `_CON.txt`）。
  5. 长度限制：文件名最长 200 个字符（按 `chars()` 截断主体但**保留扩展名**），避免超长路径超出 MAX_PATH；剩余扩展名过长也截断。空文件名兜底 `"download"`。
- **同名冲突策略**（首次添加任务时）：因为 RPC 显式传了 `"out"`，aria2 在显式 `out` 下的 `auto-file-renaming` 行为不可靠（aria2 已知行为：显式指定 `out` 时往往直接报已存在 errorCode 13 或不自动改名），所以由 Rust **显式检查冲突**：
  - 若 `<dir>\<out>` **不存在**且 `<dir>\<out>.aria2` **不存在** -> 直接用该 `out`。
  - 若 `<dir>\<out>` 已存在（可能是上次完成的文件或部分残留）-> 生成 `"主名 (1).扩展名"`、`"主名 (2).扩展名"`……直到 `<dir>\<name>` 与对应 `.aria2` 都不存在（上限尝试 999 次，超出报错 `文件名冲突过多，请更换下载目录`）。
  - 但如果重试任务（`retry_download`）则**绝不**改名（见 §10.5 续传规则，必须复用原 `out` 才能找到 `.aria2` 控制文件续传）。

### 10.4 添加云盘/URL 下载、暂停/恢复/删除

- **添加云盘下载 `add_cloud_downloads({ items, remotePaths, dir })`**：
  1. 目标目录 = 传入 `dir`（先跑 `validate_download_dir` 校验）否则 `settings.default_download_dir`（若尚未创建先建）。无效直接返回 `Err("ERR_PATH_INVALID:...")`（整体入参目录无效时不应只部分失败）。
  2. 对 `items` 中的 `FileItem`（前端选中行直接传整个 `FileItem` 对象，避免 `remotePaths` 解析二义性；`remotePaths` 则后端逐个 `resolve` 成 `FileItem`）：跳过 `isDir == true` 的目录（或在 `failed` 里写明「文件夹暂不支持直接添加下载，请进入文件夹选择文件」—— 选后者如实反馈，不静默丢弃）。
  3. 每个文件先调 `client.download_url(&item)` **现场获取最新直链 URL**（直链有时效，不能存很久才传给 aria2），计算 `out = sanitize_filename(&item.name)` + 冲突改名；调 `addUri` 得新 `gid`。
  4. 缓存 `gid_meta`（`sourceKind="cloud"`、`remotePath` 用 `item` 可重建的云端路径或保存 `item` 的 id/domain/path 元组 —— **存结构化 `CloudRef { id, path, name, domain, cloudId, linkId? }` 进 `gid_meta`/`downloads.json` 最稳**，重试时优先用 `id` 直接构造 item 调 `download_url` 无需逐级重新 resolve 路径；`item` 没有 `path` 的域如 `personal_new` 重试用 `id` 即可直接 `getDownloadUrl`，路径解析失败也能重试成功！同时把展示用 `remotePath` 字符串也存上）。
  5. 每个任务单独捕获错误：全部失败时返回 `Err("ERR_TASK_START_FAILED:任务启动失败，{首个失败原因}")`；部分成功返回 `Ok(AddDownloadsResult { gids, failed })`（IPC 定义见契约）。添加后触发一次即时 `poll_once`。
- **添加普通 URL 下载 `add_url_downloads({ urls, dir })`**：后端先把每个字符串按换行/逗号分隔拆分并 trim（前端也可拆好传数组，后端双兼容），逐个校验 `http://` 或 `https://` 开头且 URL 可解析（非 http/https 的如 `magnet:` 首版不支持 -> 记入 `failed` 或整单报 `ERR_TASK_START_FAILED:仅支持 HTTP/HTTPS 直链地址`），`out` 从 URL path 最后一段 percent-decode 并 `sanitize_filename`（若末段为空则用 `"download-" + 短随机`）+ 冲突改名，`sourceKind="url"`，不带云盘 header。
- **暂停 `pause_download({ gid })`**：RPC `aria2.pause`（`params: ["token:..", gid]`）。若任务已处于非 active/waiting/paused 状态，幂等处理：aria2 报错 `GID ... is not found` 或状态不允许时，返回 `ERR_TASK_STATE:任务当前状态不支持暂停`（前端按提示刷新列表即可）。
- **恢复 `resume_download({ gid })`**：RPC `aria2.unpause`。云盘直链若长时间暂停导致 OBS 预签名过期（下载中触发 403/expires）：aria2 内部重试会用同一旧 URI 而失败 —— 因此恢复后若 10s 内进入 `error` 且 `errorCode` 属于过期类（见 §10.5 判定）或 `resume` 时任务已是 `error` 状态 -> 前端应走 `retry_download`；后端也在恢复成功提示里对超期任务自动走 `retry_download` 换链逻辑（规则：若任务当前 `status == "error"` 且 `sourceKind == "cloud"`，调 `resume_download` 内部直接转发 `retry_download` 语义并返回新 gid —— 简单做法：`resume_download` 对 `error` 状态返回明确错误提示「任务已失败，请点击重试以获取最新下载链接」，引导前端调 `retry_download`，职责单一）。
- **删除 `remove_download({ gid, deleteFiles?: bool })`**：
  - 先查该 `gid` 是否在 `tellActive/tellWaiting`（或 RPC `aria2.tellStatus` 查 `status`）：若 `status` 属于 `active`/`waiting`/`paused` -> 调 `aria2.remove(gid)`；调用后再（或延迟 300ms）尝试 `aria2.removeDownloadResult(gid)` 清理已停止结果（已处于 stopped 状态时 `aria2.remove` 会报错，因此**分支处理**：活动三态走 `remove` + 可选 `removeDownloadResult`，`complete`/`error`/`removed` 走 `removeDownloadResult`）。
  - 清理 `gid_meta` 中该 `gid` 并持久化 `downloads.json`。
  - **本地文件安全**：`deleteFiles` 默认 `false` 且首版前端永远传 `false`（命令保留参数但 Rust 端仅当 `deleteFiles == true` 且传入路径经 `symlink_metadata` 非符号链接、确为 `<dir>\<out>` 常规文件时才允许删除 —— 首版为彻底防误删，直接忽略 `deleteFiles` 不删本地文件，并在文档/IPC 注明「仅移除下载记录，不删除本地文件」）。前端确认弹窗提示文案：**「仅移除下载任务记录，不会删除已下载到本地的文件；未完成的临时文件（.aria2 及已下载部分）保留在磁盘上。」**
- **全部暂停 / 全部开始**：`pause_all_downloads()` 对当前缓存中所有 `active` 任务逐个 `aria2.pause`（也可 RPC `aria2.pauseAll` 一次搞定 —— `aria2.pauseAll` 会暂停所有活动任务包括未来 waiting 不自动开始，符合「全部暂停」语义，推荐直接调 `aria2.pauseAll`）；`resume_all_downloads()` 调 `aria2.unpauseAll`（`aria2.unpauseAll` 恢复所有 paused 任务）。这两个一次 RPC 比循环 N 次干净得多。

### 10.5 失败重试与云盘直链过期换链策略（`retry_download({ gid })`）

1. 从 `gid_meta`（或持久化 `downloads.json`）取出该任务的元数据（`sourceKind`、`out` 原始文件名、`dir`、云盘引用 `CloudRef` 或原 URL）；找不到缓存元数据 -> 退回用当前 `DownloadTask` 的 `dir`/`out` 做纯 URL 重试。
2. 若是 `sourceKind == "cloud"`：用 `CloudRef` 调 `client.download_url` **重新解析最新直链**（不沿用 aria2 里已过期的旧 URI）；普通 URL 沿用原 URL（也可再次校验 URL 非空）。
3. **续传三分支（`dir` + 原始 `out` 固定不变）**：
   - 分支 A：`<dir>\<out>.aria2` 控制文件**存在** -> 传 `"continue": "true"`、`"out": out`（原文件名，确保 aria2 读取同一 `.aria2` 控制文件继续多连接断点续传），`"allow-overwrite": "false"`。
   - 分支 B：`.aria2` **不存在**、但部分下载文件 `<dir>\<out>` **存在**（例如 `.aria2` 被外部清理或单连接下载未生成控制文件）-> 传 `"continue": "true"`、`"out": out`、**`"allow-overwrite": "true"`**。理由：aria2 在 `continue=true` 下会检查已有文件长度尝试从文件末尾续传；若因缺控制文件选择重新下载，`allow-overwrite=true` 让它覆盖本地部分文件干净重来，而不会报「文件已存在」（errorCode 13）卡死。绝不静默删除用户已有的部分文件而不告知 —— 保留文件并由 aria2 决定续/重下正是保护已有进度的行为。
   - 分支 C：本地文件与 `.aria2` 都不存在 -> 传 `"continue": "true"`、`"out": out`（若此时加 `allow-overwrite` 无影响，保持与分支 A 一致 `"false"` 即可），全新下载。
4. 先对旧 `gid` 调 `removeDownloadResult`（若旧任务还在 active/error 列表里无法移除结果，忽略该清理错误，不影响新任务添加；旧 error 记录若残留在 `tellStopped` 最多 100 条列表里，把旧 gid 从 `gid_meta` 移除并写入一个 `hidden_gids` 集合 —— 或者直接前端会短暂看到新旧两条，为避免用户困惑，后端把 `hidden_gids`（`HashSet<String>`）在 `poll_once` 过滤掉旧 `gid`，`hidden_gids` 不落盘或随重启自然清理）。把新返回的 `new_gid` 的元数据设为旧元数据（更新 `createdAt` 为 now，保留 `name/dir/out/remotePath`），立即 `poll_once` 并 emit `download://updated`，返回 `Ok(new_gid)`（`Result<String, String>`）。
5. **链接过期错误码自动换链（后台增强，非必须但建议实现简单版）**：轮询发现某云盘任务 `status == "error"` 且 `errorCode` 属于 `"1"`/`"3"`/`"22"`/`"403"` 相关网络/HTTP 状态错误（aria2 errorCode `22` 为 HTTP 状态码非 200 类，其描述或最近错误含 403/Expired）时，**MVP 不自动无限重试**，只在 `errorMessage` 中文友好映射中写明：「下载链接可能已过期（HTTP 403/签名失效），请点击“重试”获取最新直链并断点续传」。把重试决策交给用户点击，避免过期配置导致死循环打满云盘接口。

### 10.6 aria2 字符串数字与错误码友好中文映射

- `de_u64_flexible` 见 §10.2（支持 `"1048576"` 字符串与纯数字 `1048576`）。`progress` 字段是 Rust 算好的 `f64`（0..1），不是 aria2 原生字段（aria2 无 `progress` 键，别让后端向 `keys` 里传 `"progress"` —— 传了 aria2 会返回 `cannot find key` 报错！**必须强调：`keys` 数组只传 aria2 真实存在的键：`gid,status,totalLength,completedLength,downloadSpeed,errorCode,errorMessage,files`！**）。
- 常见 aria2 `errorMessage`/`errorCode` 转中文用户可读提示（`errorMessage` 返回给前端时已是中文包装）：
  - 网络超时/连接失败（code `1`/`2`/`19`）：`网络连接失败或超时，请检查网络后重试`
  - HTTP 403/链接失效（code `22` 且原始描述含 `403`/`403 Forbidden`/`expired`）：`下载直链已过期或鉴权拒绝（HTTP 403），请点击重试换链续传`
  - 文件已存在（code `13`）：`目标目录已存在同名文件且无法续传，请更换目录或文件名`
  - 磁盘空间不足（code `16`）：`磁盘剩余空间不足，无法继续下载`
  - 找不到下载资源/文件不存在（code `3`/`9`）：`下载地址无效或远端资源不存在`
  - 未识别码：`下载出错（aria2 错误码 {code}）：{简短脱敏 message}`

### 10.7 并发数设置立即生效与持久化（上传/下载互不抢占额度）

`settings.json` 中持久化字段（camelCase）：`transfer.downloadConcurrency`（默认 4，范围 `1..=32`）与 `transfer.uploadConcurrency`（默认 2，范围 `1..=16`）。两者完全独立。

**下载并发 `downloadConcurrency`（映射 aria2 全局选项）**：
1. `set_transfer_settings` 收到新值（前端可能只改并发，也可能同时改下载目录/限速；后端合并现有 settings 后统一处理）：先把 `downloadConcurrency` clamp 到 `1..=32`（`uploadConcurrency` clamp 到 `1..=16` —— 采用 clamp 不报错策略，返回值反映实际生效值）。
2. 原子写 `settings.json`（`.tmp` + `sync_all` + 原子替换）持久化保存。
3. 立即生效：调 `ensure_running()` 确保 aria2 引擎运行，然后发 RPC `aria2.changeGlobalOption`（options 为 JSON 对象 `{"max-concurrent-downloads": String(downloadConcurrency)}`）。若 `changeGlobalOption` 失败返回 `ERR_ARIA2_CONNECT`（但 `settings.json` 已保存，下次启动也会生效 —— 错误消息如实写明「设置已保存，但应用到当前引擎失败，可重启下载引擎」），成功后返回值是实际生效后的 `TransferSettings`。
4. 引擎每次启动（首次拉起、崩溃重启、`restart_aria2_engine`）都通过启动参数 `--max-concurrent-downloads=<n>` 并在握手后 `changeGlobalOption` 双重确保当前持久化的并发值被应用。

**上传并发 `uploadConcurrency`（Rust 动态槽位调度循环 + `tokio::sync::watch`）**：
- **不要用** `tokio::sync::Semaphore::new(N)` 然后试图改 permit 数（固定 Semaphore 不能优雅缩小；`forget`/动态加减 permit 易出死锁或超额）。采用**调度循环 + watch 广播「目标并发上限」**的简单可靠模型：
  - `TransferManager` 持有 `running_uploads: Arc<AtomicUsize>`（或调度器局部计数）、上传任务表 `HashMap<String, TaskEntry>`（`status: Queued|Running|Paused|...`）、一个 `watch::channel<UploadSettingsSnapshot>`（含 `upload_concurrency` 和变更代次 `rev`）和一个 `tokio::sync::Notify`（任务状态变化/新任务入队时 `notify_waiters()` 唤醒调度器立即检查，无需等 tick）。
  - 单一个上传调度 task 循环（`tokio::select!` 等待 `notify.notified()` 或 `watch_rx.changed()` 或 `tokio::time::sleep(300ms)` 兜底 tick）：
    - 每轮读取当前 `limit = *watch_rx.borrow()`（或 settings 原子变量里的 `limit`）。
    - `while 当前运行中上传数 < limit`：按 `createdAt` FIFO 找一个 `status == Queued` 的任务，原子地把它标记为 `Running` 并 `tokio::spawn` 执行 `run_upload_task(...)`（worker 结束或失败/暂停退出时通过内部 channel 通知调度器递减运行计数并 `notify_waiters()`）。
    - **增大并发**：`set_transfer_settings` 更新 `watch::Sender::send(new_limit)` + `notify_waiters()`，下一轮 select 立即唤醒，`while` 循环马上补位启动新任务直至达到新 `limit`。
    - **减小并发**：已经 `Running` 的任务不强行中止（保护传输完整性与用户体验），下一轮 `while` 条件 `running < limit` 自然为假不再启动新的 queued 任务；等运行中的任务陆续完成，`running` 降到新 `limit` 以下后恢复新任务启动 —— 这是行业标准平滑降并发语义，在 SPEC/交付说明写清楚。
    - **暂停的上传任务不计入 `running` 占用额度**（worker 进入 paused 等待时上报一次「已挂起」给调度器释放槽位，resume 时重新作为 `Queued` 申请槽位）—— 明确选定语义：暂停任务释放并发槽位，恢复时重新排队获取槽位（避免 paused 任务长期卡死并发坑位）。为实现简洁，也可让 paused worker 用 `Notify` 原地挂起但向调度器释放计数、恢复时先重新 acquire —— 最干净做法是 worker 在分片边界检查暂停状态：若暂停，worker 主动退出并广播 `Paused`，任务状态已设为 `Paused`，不持槽位；`resume_transfer` 把 `Paused -> Queued` 并重置剩余分片扫描点（从下一个未完成分片继续，已 PUT 完成的分片不重复传，内存里保留已完成 partNumber 集合或按分片区间记录）即可。重试失败任务同理重新入队从头扫描（已存在秒传/已传分片由重跑循环按已完成集合跳过；进程重启后不持久化未完成上传分片状态，首版重试从头开始上传，文档写明）。

### 10.8 下载路径设置、校验与磁盘空间检查

- **默认值**：首次无配置时为 `%USERPROFILE%\Downloads\139PanNext`（取 `dirs` 或环境变量 `USERPROFILE` 拼 `Downloads`；优先 `std::env::var_os("USERPROFILE")` 失败再 `SHGetKnownFolderPath` 不需要 —— `USERPROFILE\Downloads` 在中文 Windows 下物理目录也叫 `Downloads`，资源管理器显示名才是中文「下载」，路径可直接用）。首次使用时 `create_dir_all` 创建。
- **`get_download_dir()`**：返回 `settings.transfer.defaultDownloadDir`（若为空则先初始化默认值并保存后返回）。同时 `TransferSettings.defaultDownloadDir` 字段返回同一值，二者严格一致。
- **`validate_download_dir({ path }) -> Result<DownloadDirValidation, String>`**（纯校验函数，不修改持久化设置；除了「不存在则尝试创建」与写探针文件外无副作用）：
  规则按顺序执行，任一失败返回 `Ok(DownloadDirValidation { valid: false, normalizedPath: ..., writable: false, freeBytes: None, error: Some(中文原因) })`（注意：**校验不通过用 `Ok` 结构化返回 `valid:false`** 供设置页内嵌红字提示；而 `set_download_dir` 校验失败返回 `Err("ERR_PATH_INVALID:路径不可用：{原因}")` 或 `ERR_PATH_NOT_WRITABLE:...` —— 分工明确，前端好处理）：
  1. 原始 `path` 为 `None` 或 trim 后为空 -> `error: "路径不能为空"`，`valid:false`。
  2. 规范化：去掉首尾双引号 `"` 和首尾空白字符（`trim_matches(|c: char| c.is_whitespace() || c == '"')`，循环剥离首尾的引号与空白直到不再变化，**保留内部合法空格**如 `"D:\My Files\下载"`）；把 `/` 统一替换为 `\`；若结果是纯盘符根（如 `D:` 补成 `D:\`）。
  3. 逐路径段校验：任何段（含盘符后的各级目录名）若去掉扩展名后的主名命中 Windows 设备保留名（`CON, PRN, AUX, NUL, COM1..COM9, LPT1..LPT9`）-> `error: "路径包含 Windows 保留设备名（{seg}）"`；任何段以 `.` 或 `' '` 结尾（最后一级目录段也不能以点或空格结尾，因为 Windows 会静默剥离导致路径不一致）-> `error: "目录名不能以空格或点号结尾"`。路径长度超过 240 字符提示过长错误。
  4. 规范化绝对路径：不强制要求盘符根是系统盘，但必须是绝对路径（`PathBuf::is_absolute()` 或盘符 `X:\` 开头，拒绝相对路径 `.\foo` 与纯 UNC 不可信拼接；UNC 共享路径 `\\server\share` 允许但探针必须真实可写）。
  5. 若目录不存在：尝试 `fs::create_dir_all(&p)`（捕获 `std::io::Error`：权限不足 -> `error` 写「目录不存在且无法创建：权限不足...」并把 `writable:false`，调用方据此用 `ERR_PATH_NOT_WRITABLE`）；创建成功在返回值里不单独加字段（契约 `normalizedPath` 返回创建后的规范路径即可），但日志注明已创建目录。
  6. 若已存在但 `symlink_metadata` 判断不是目录（`!is_dir()`，且若是符号链接指向目录可允许但路径规范化为目标规范路径 `fs::canonicalize`）-> `error: "指定路径已存在但不是文件夹"`。
  7. **真实写探针测试可写**：在该目录内创建唯一临时文件 `.pannext-wtest-<pid>-<随机8hex>.tmp`（`OpenOptions::new().write(true).create_new(true).open(...)`，`create_new` 防覆盖任何已有同名文件），写入 16 字节测试内容，`sync_all` 后 `drop(file)` 再 `fs::remove_file` 删除**仅这个刚创建的探针文件**（绝不触碰目录里任何其它文件；若 remove 失败记录告警但探针已删尝试 best-effort）。打开/写入失败 -> `valid:false, writable:false, error:"权限不足或目录被占用，无法写入测试文件（{os_err}）"`（含具体原因，映射 `ERR_PATH_NOT_WRITABLE`）。
  8. **剩余空间 `freeBytes`**：`windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW` 查询 `normalizedPath` 的宽字符 NUL 结尾路径（`OsStrExt::encode_wide().chain(once(0))`）：
     ```rust
     let mut free_avail: u64 = 0;
     let ok = unsafe {
         GetDiskFreeSpaceExW(
             wide.as_ptr(),
             &mut free_avail as *mut u64,
             std::ptr::null_mut(),
             std::ptr::null_mut(),
         )
     };
     ```
     `ok != 0` 则 `freeBytes = Some(free_avail)`（`freeBytes` 在 TS 是 `number | undefined`；序列化 `Option<u64>` 为 JSON number，`skip_serializing_if` 或输出 `null` 与 TS `freeBytes?: number` 兼容 —— 输出 `null` 时 TS 类型写 `freeBytes?: number | null` 更安全，契约里写 `freeBytes?: number | null`）。查询失败 `freeBytes = None` 不影响 `valid`（已写探针通过即可判可写）。返回 `valid:true, writable:true, normalizedPath`。
- **`set_download_dir({ path }) -> Result<TransferSettings, String>`**：
  - 内部复用上面同一个校验函数 `validate_dir_inner(&path)`（纯函数复用，保证规则绝不漂移）。`valid` 为 true -> 把规范化后的 `normalizedPath` 写入 `settings.transfer.defaultDownloadDir`，原子写 `settings.json` 持久化，立即生效：同时调用 `aria2.changeGlobalOption({"dir": normalizedPath})` 把 aria2 引擎默认下载目录同步改掉（若 aria2 未运行则下次 `ensure_running` 启动参数 `--dir` 自带新值），返回保存后的 `TransferSettings`。
  - `valid` 为 false：**绝不修改原 `settings.json`、绝不改内存里的旧 `defaultDownloadDir`、不调 `changeGlobalOption`**。错误返回：
    - 权限/可写失败（`writable == false` 且路径本身格式合法）-> `Err("ERR_PATH_NOT_WRITABLE:下载路径不可写，请更换目录或以管理员权限运行（{具体原因}）")`（其中 `{具体原因}` 拼接在中文冒号后，保留 lead 要求的指定中文前缀串原样开头）。
    - 其它非法格式/保留名/非目录 -> `Err("ERR_PATH_INVALID:路径不可用：{具体原因}")`。

### 10.9 上传限速与网络配置（补充原 `transfer.rs` 规格）

- `transfer.rs` 队列：`TransferTask`（字段严格按契约 `id, kind, name, localPath, remotePath, totalBytes, transferredBytes, status, error, speedBps, createdAt, updatedAt`），状态枚举 TS 字符串 `'queued'|'running'|'paused'|'completed'|'failed'|'canceled'`（Rust `#[serde(rename_all="camelCase")]` 注意 `'canceled'` 是单 `l` —— Rust 枚举变体写 `Canceled` 配 `#[serde(rename = "canceled")]`，防写双 `l`）。
- 并发与上限：仅上传走 `transfer.rs`（`kind` 恒为 `'upload'`；下载统一走 aria2 下载管理页，`enqueue_download` 保留兼容契约但内部把任务交给 `add_cloud_downloads` 或明确标记为兼容入口 —— **为避免两套下载队列打架，规定：下载任务统一由 aria2 `download.rs` 管理，`enqueue_download` 作为兼容包装调用 `add_cloud_downloads` 并返回映射说明，下载管理页一律用 `download://*` 与 `*_download*` 命令。** IPC 契约里写清这层关系，防止前端同时用两个队列造成重复下载）。
- 上传 worker 串行执行 §5 分片上传，但在分片 PUT 循环内做 3 件事：
  1. **取消检查**：每片开始前检查 `cancel_watch`，若取消 -> 立即标记 `status = Canceled`（`canceled`）、发事件、释放并发槽位退出（已上传分片留在服务端临时 uploadId 中由云端过期清理，本地无临时垃圾）。
  2. **暂停检查**：若 `pause_flag` 为 true -> 标记 `Paused`、释放槽位退出（记录已完成分片集合 `done_parts` 于内存任务表），`resume_transfer` 时把 `Paused -> Queued` 重新入队并从 `done_parts` 跳过已传分片（`transferredBytes` 保留已传值继续累加）。
  3. **限速**：`maxUploadBps > 0` 时用令牌桶/简单节流器（每读一片数据后按 `bytes_this_part / max_bps` 与实际耗时差值 sleep），确保平均速率不超过设置值。
- 速度 `speedBps`：用最近 3 秒滑动窗口 `(窗口内成功字节增量) / 窗口秒数` 计算，任务非 running 时置 0（paused 也归 0）。事件节流：同一任务进度事件最多每 500ms emit 一次 `transfer://updated`（payload `{ task: TransferTask }`），状态迁移（入队/开始/暂停/完成/失败/取消）**立即 emit 不节流**。`clear_completed_transfers()` 清除 `status` 属于 `completed`/`failed`/`canceled` 的任务并从内存表移除，清完后前端重新调 `list_transfers` 同步（若 `failed` 不想被一键清空 —— 按命令名「clear_completed」语义：默认清除 `completed` 与 `canceled`/`failed` 终态任务，契约里写清清除所有终态任务 `completed/failed/canceled`，或只清 completed：选**清除 `completed` 终态任务，同时提供说明或一并清除终态？** 为免歧义，定义为清除所有非活动终态任务 `completed`/`failed`/`canceled`，并在 IPC 契约里明写）。

## 11. 非功能质量预算（安全 / 性能 / 可靠性 / 备份）

### 11.1 超时预算表（外层 > 内层）

| 场景 | 内层超时 | 外层总预算 | 说明 |
|---|---|---|---|
| 普通签名 API / 路由 / 容量 | connect 15s / 请求 30s | 35s（调用侧包 timeout 防多层叠加） | 单次最多 3 次尝试（0.3/0.6s 退避），极端总上限约 95s；UI 显示加载态不卡死 |
| 邮箱 step1 / SMS / artifact / thirdlogin | connect 15s / 请求 30s | 35s | 认证错误快速返回中文原因 |
| 候选验证（登录窗/CDP 轮询） | 单次请求 15s | 18s | 避免一个坏候选卡死 30s 拖慢其它候选 |
| 分片 PUT 上传 | connect 15s | 每片 300s | 流式读文件分片；3 次 `signed_post` 重试仅作用于 getUploadUrl/complete 等 JSON 控制接口 |
| 文件流式下载（非 aria2 直连辅助） | connect 15s / 单块读空闲 120s | 不设整文件总超时 | 大文件 1GB+ 可持续下载 |
| aria2 JSON-RPC | connect 2s / 请求 4s（轮询 3s） | 调用方 5s | 连接失败归一化为 `ERR_ARIA2_CONNECT` |
| 外部 CDP `call` | WS connect 5s / 单次响应 10s | 15s | reader task 10s oneshot 超时自动清理 pending |
| DPAPI 加解密 / 文件读写 | 同步毫秒级 | 放 `spawn_blocking` 执行 | 防阻塞 tokio 线程 |

### 11.2 性能与并发预算

- 内存：协议 JSON 列表单域百级至万级条目无压力；上传分片用 `ReaderStream` 64KB 缓冲，单上传任务常驻内存增量 < 16MB（不含 HTTP/TLS 缓冲），绝不按分片大小整块分配 512MB。
- UI 性能：首屏 JS gzip <= 180KB（Element/AntD 不引入，直接用 Vue3 + Tailwind/自写 CSS 或轻量组件；`@lucide/vue` 按需 import 图标树摇）；`list_dir` 大目录渲染由前端分页/虚拟滚动或折叠展示（前端范围，IPC 返回全量数组）；`list_dir` 后端目录缓存命中毫秒级返回，写操作/上传成功后清缓存防脏读。
- IPC 事件频率：`transfer://updated` 单任务 <= 2 次/秒（500ms 节流）；`download://updated` 1s 周期且内容 diff 有变才推。

### 11.3 安全基线

- 认证与授权：桌面单机应用，绑定当前 Windows 用户（DPAPI CurrentUser + 应用熵 + `CRYPTPROTECT_UI_FORBIDDEN`）。登录窗口 Webview2 与主窗口 profile 物理隔离（`data_directory`）。远程登录页不授予任何本地 capability。
- 敏感数据清单：`authorization`（含 authToken）、`mail_cookies`（含 `Os_SSo_Sid`、`RMKEY`）、密码、短信验证码、aria2 `rpc-secret`、OBS 预签名 URL 中的签名参数（日志只打 URL host，不打完整带 query 的直链，避免日志泄露临时下载权限）。
- 上传策略（文件边界）：本地路径校验必须是已存在的常规文件（`symlink_metadata` 判断，上传前跟随目标文件但拒绝读取目录作为单文件；递归目录展开时跳过符号链接目录防死循环，设置单批最多展开 5000 个文件防误选根目录拖垮队列）。
- 网络安全：除系统/用户显式开启 API 代理外，云盘 API 与 OBS 默认直连；CDP 与 aria2 RPC 强制 `.no_proxy()` 且只监听 `127.0.0.1`。aria2 `rpc-secret` 每次启动随机生成，不硬编码。

### 11.4 幂等、重试与备份（RPO/RTO）

- **幂等声明**：
  - 登录验证/路由/容量/list 查询：只读，幂等，可重试（已内建最多 3 次网络/5xx 重试）。
  - `mkdir`（`force_rename` 服务端改名语义）、`batchMove`、`batchCopy`、`batchTrash`：在 `signed_post` 内网络/5xx 最多 3 次重试与 Python 金标准一致；命令本身失败返回后前端**不**自动重试，提示用户先刷新目录确认实际结果。
  - `transfer` 重试/`retry_download`：显式用户触发，不做后台自动无限重试（aria2 引擎内部对网络抖动按默认 max-tries=5 处理，保持 aria2 默认）。
- **本地数据 RPO / RTO（桌面单机口径）**：
  - RPO：凭据/设置以「最后一次成功原子写入」为准，崩溃最多丢失最后一次未落盘前的设置变更（秒级）；云端文件本体数据不存本地，RPO=0（云端数据由云盘侧保障，本地绝不作为唯一副本存储）。
  - RTO：凭据文件损坏或换机解密失败 -> 删除隔离坏文件后引导用户 1 分钟内重新登录恢复；aria2 进程崩溃 -> 监督器 1–2s 内自动重启并恢复队列（RTO 目标 < 5s）；应用重装 -> 配置与凭据在 `%APPDATA%\139PanNext` 不随 NSIS 默认卸载强制清除（卸载默认不清用户数据目录），重新安装即可继续使用。
  - 备份范围：本地仅需保护 `settings.json`（可明文备份）与 `credential.bin`（密文绑定原 Windows 用户 SID，跨机备份不可解密，恢复方式是重新登录 —— 这是 DPAPI 的预期安全属性，业务方已确认接受）；对象存储密钥/第三方/定时任务/自启项均不存在（无自启铁律）。恢复路径：用户打开应用 -> 若 `credential.bin` 解密失败自动隔离 -> 点内嵌登录或导入旧配置完成重登（≤3 步）。

## 12. 明确不做（Out of Scope）与端到端验收步骤

### 12.1 Out of Scope（v0.1.0 禁止顺手镀金）

- 不做开机自启、不装 `tauri-plugin-autostart`、不写注册表 Run 键、不建计划任务。
- 不修改/删除/覆盖旧 Python 项目文件与 `~/.cmcc139.json`；不在旧配置目录写任何临时文件。
- 不做自动更新器（updater）、不做应用商店发布、不做 macOS/Linux 包（首期仅 Windows x64 NSIS currentUser）。
- 非 `personal_new` 域的写操作（`mkdir`/`rename`/`move`/`batchTrash`/`upload`）首版明确不支持，调用返回明确中文错误，不伪造成功。
- 下载管理页默认**绝不删除本地已下载文件**（`remove_download` 只移除任务记录）；不支持 BT/磁力/ed2k 链接（`addUri` 仅限 HTTP/HTTPS）。
- 不做云端文件在线预览/视频转码播放、不做秒传 hash 秒传的额外极速分块并发优化（单文件分片串行 PUT 对齐 Python 金标准，保证稳定与可审计）。
- 不给登录窗口开放任何 Tauri 插件命令或本地文件 IPC 权限。

### 12.2 端到端验证步骤（完成定义 = 以下全绿）

1. **跨语言黄金向量对拍**：`cargo test` 运行 `protocol` 单元测试，断言 §2.8 表中 9 个向量逐字节/逐字符相等；另起 Python 脚本用随机生成的 20 组嵌套 JSON（含中文、`<>&`、`!*'()`、`/`、数字字符串、数组字符串）分别调 `client.json_dumps` / `client.sorted_json_stringify` / `client.cal_sign` 与 Rust 测试导出二进制比对，20/20 完全一致。
2. **DPAPI 往返与隔离测试**：写入测试凭据 -> 读 `credential.bin` 二进制断言文件内容里搜不到明文 `pc:`/`authToken` 子串 -> Rust 解密往返一致 -> 错误熵/损坏字节测试返回中文错而不 panic -> `import_legacy_config` 后校验 `~/.cmcc139.json` 的 SHA256 与修改前后完全一致（证明未动旧文件）。
3. **真实账号内嵌登录 + 外部浏览器兜底**：`cargo tauri dev` -> 点「内嵌登录」弹出独立窗口，完成 139 登录后 5s 内捕获 Cookie/Auth -> 真实 `route_policy` 验证通过 -> DPAPI 落盘 -> 登录窗自动关闭 -> `get_status` 返回 `loggedIn:true` 且不含 token 字段；点「外部浏览器登录」拉起独立临时 profile Edge 完成登录，结束后任务管理器确认该临时 Edge 进程已退出且 `%TEMP%\cmcc139-browser-*` 目录已清理。用 `get_security_info` 确认 `storageMode == "dpapi"`。
4. **真实账号五域浏览与写操作**：切换 `personal_new`/`personal`/`family`/`group`/`share` 浏览根目录和二级目录；在 `personal_new` 执行新建文件夹 -> 重命名 -> 移动/复制（多选批量含一项故意构造不存在路径，验证返回 `failed` 数组非空而成功项已生效）-> 移入回收站，验证云端 UI 同步变化且缓存已失效。
5. **真实账号上传专项（含 ≥1GB 文件与失败重试/暂停/并发调整）**：上传 1GB+ 文件观察分片大小 100MiB、PUT 带 Origin/Referer、任务进度递增且 `speedBps > 0`；运行中 `pause_transfer` 后速度归 0、调 `resume_transfer` 继续完成且云端文件大小/SHA 与本地一致；上传中通过 `set_transfer_settings` 把 `uploadConcurrency` 从 2 改到 5 再改回 1，观察排队任务立即补位/不再超额启动，重启应用后 `settings.json` 保留修改后的值。
6. **aria2 下载管理页全链路**：`restart_aria2_engine()` 后 `download://status` 返回 `running`；云盘勾选文件一键添加（观察 `option.header` 只有云盘下载带 Origin/Referer、普通 URL 不带）-> `split=4` 下载完成；暂停/恢复后进度不丢；失败任务（断网或过期直链触发 error）点 `retry_download` 验证重新解析最新直链且基于 `.aria2` 断点续传（已下载字节不清零）；`remove_download` 后列表消失且本地文件仍在；任务管理器确认无多余 `aria2c.exe` 孤儿进程，退出 139PanNext 后所有 `aria2c.exe` 全部退出。
7. **下载路径与并发边界测试**：`validate_download_dir` 依次测空串、带引号路径 `"D:\Test Dir\"`、`CON` 保留名目录、`C:\Windows\System32` 无写权限场景（非管理员）、结尾带点目录 -> 返回结构化中文原因；`set_download_dir` 传非法路径返回 `ERR_PATH_INVALID:` 或 `ERR_PATH_NOT_WRITABLE:` 且再次 `get_download_dir` 确认旧目录未被改动。`downloadConcurrency` 传 `0` / `99` -> clamp 为 `1` / `32` 且 `aria2.changeGlobalOption` 实际生效、重启后保持。模拟杀掉 `aria2c.exe` 进程 -> 收到 `download://status` disconnected 并自动重启恢复，前端手动调下载命令若遇断连返回 `ERR_ARIA2_CONNECT:...` 中文提示。
