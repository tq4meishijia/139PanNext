# 139PanNext 全功能测试矩阵与验收裁决口径

> 维护角色：QA（严过关，独立验证权）  
> 适用范围：Python `client.py` / `browser_login.py` 协议与登录行为 → 纯 Rust 协议核心重写，以及 Tauri 2 + Vue 3 桌面端与安装分发。  
> 铁律：Python 参考实现只读，绝不修改、绝不调用会写配置或发请求的 `persist` / `login` / `refresh_token` / `init` / 网络方法；测试向量绝不写入真实 token、真实 Authorization、密码、短信验证码或 Cookie 凭据。

---

## 1. 测试产物与复现命令

### 1.1 文件清单

| 路径 | 作用 |
|---|---|
| `scripts/gen_vectors.py` | 只读加载同级 `../cmcc139/client.py` 与 `browser_login.py`（禁止写 `.pyc`），用真实 Python 函数计算期望值并生成 JSON |
| `tests/vectors/protocol_vectors.json` | UTF-8、`ensure_ascii=False`、`indent=2`、以换行结尾；`meta.count` 与实际条数一致；全局 `id` 唯一 |
| `scripts/verify_vectors.py` | 离线/CI 自检：结构、最小条数、必需子操作覆盖、合成凭据检查，并逐条重新调用 Python 函数确认 `expected` 自洽；可选比对 Rust 输出 |
| `docs/QA_PLAN.md` | 分层测试矩阵、跨语言 runner 契约、验收裁决口径、已知边界披露模板 |
| `scripts/test_ai_native.py` | AI 原生 CLI/MCP/Skill 全量回归（186 项报告断言，纯标准库 + 本地 HTTP 夹具） |
| `src-tauri/tests/ai_native.rs` | AI 能力层与 MCP 协议帧 Rust 集成测试（8 项） |

### 1.2 生成、自检、Rust 对拍命令

在项目根目录执行（脚本内部按 `__file__` 定位项目根与 `../cmcc139`，不依赖当前工作目录；也可用环境变量 `CMCC139_REF_DIR` 指定参考目录）：

```bash
python -B scripts/gen_vectors.py
python -B scripts/verify_vectors.py

# Rust example 测试程序：读取 tests/vectors/protocol_vectors.json（默认路径），运行实现并输出 JSON 到构建目录
cargo run --manifest-path src-tauri/Cargo.toml --example vector_runner -- \
  --out target/vector_results.json

python -B scripts/verify_vectors.py --rust-output target/vector_results.json
# 或管道直接复核：
# cargo run --manifest-path src-tauri/Cargo.toml --example vector_runner | python -B scripts/verify_vectors.py --rust-output -

# AI 原生能力全量回归（需先构建调试二进制）
cargo build --manifest-path src-tauri/Cargo.toml --bins
python scripts/test_ai_native.py --report target/ai_native_report.json
```

退出码约定：`0` = 自检通过（且若给定 `--rust-output` 则比对 100% 相等）；`1` = 自检失败或 Rust 对拍存在失败/缺失/多余/重复/格式非法项；`2` = 参数或输入文件不可读取/格式无法解析。比对失败时命令输出 `passed`、`failed`、`missing`、`extra` 统计与前 25 条差异明细，绝不允许把 `FAIL` 改写为“已知问题不阻塞”。

### 1.3 Rust CLI / 测试 runner 契约

`--rust-output` 支持 JSON 数组 `[{"kind","id","actual"}, ...]` 或 `{"results":[...]}`。每个 `(kind, id)` 恰好出现一次，`actual` 与 `expected` **严格 JSON 类型相等**（布尔 `true` 不等于整数 `1`；浮点 `840.0` 不等于整数 `840`；字符串区分大小写与所有转义字符）。

| kind | `input` 字段 | `expected` / Rust `actual` 约定 |
|---|---|---|
| `json_dumps` | `value`（任意 JSON） | 字符串：紧凑 JSON、保留非 ASCII、`<` `>` `&` 分别变为字面 `\u003c` `\u003e` `\u0026`；字符串内的 JSON 文本不展开 |
| `sorted_json_stringify` | `value` | 字符串：递归字典键码点排序；字符串值先尝试严格 JSON 解析并递归展开，失败则按普通 JSON 字符串输出；数组顺序保持 |
| `encode_uri_component` | `value` | 字符串：UTF-8 百分号编码，hex 大写；空格 `%20`（非 `+`）；保留 `!*'()` 与字母数字 `~._-` |
| `cal_sign` | `body`, `ts`, `rand`（16 字符） | 32 位大写 MD5 hex 字符串；按 Python `cal_sign` 计算（对 `encode_uri_component(body)` 的字符排序，不是对原始 body 排序） |
| `crypto` | `op` 区分操作；见下 | 所有密文/明文/填充结果均为小写 hex 字符串 |
| `auth_codec` | `op` ∈ `make_auth` / `auth_account` / `auth_expiry_ms` | 分别为 base64 字符串 / 账号字符串（失败 `""`）/ 整数毫秒或 `null` |
| `merge_cookies` | `existing`, `setCookies` | `merge_cookie_header` 返回字符串；保持首次插入顺序，同名覆盖位置不动 |
| `signed_headers_structure` | `body`, `type`, `client_type`, `authorization`（合成） | 固定对象 `{requiredHeaders, dynamicHeaders:["Mcloud-Sign"], contentTypeExcluded:true}` |
| `login_extract` | `cookies`, `localStorages`（对象数组） | 三元组列表 `[[auth, account, source], ...]`，保留优先级顺序与重复项（`extract_candidates` 本身不去重） |
| `link_expiration_bounds` | `url` | 浮点数 `0.0` 或 `840.0`（全部为时间不变量，不受执行时刻影响） |

`crypto` 输入细分（`keyHex` 为公开协议常量或测试密钥，非用户凭据）：

- `aes_cbc_encrypt_hex` / `share_cbc_encrypt_hex`：`keyHex`, `ivHex`（16B）, `plainHex` → 密文 hex（PKCS7 填充）。空明文也填充完整 16B 块。
- `aes_cbc_decrypt_hex` / `share_cbc_decrypt_hex`：`keyHex`, `ivHex`, `cipherHex` → 去 PKCS7 后明文的**小写 hex**（不是 UTF-8 直出字符串，避免非文本字节歧义）。解密失败应返回错误而非 panic；向量只放合法可解样例。
- `aes_ecb_decrypt_hex`：`keyHex`（KEY_HEX_2）, `cipherHex`（Python cryptography ECB+PKCS7 预先生成）→ 去填充后明文 hex。
- `pkcs7_pad_hex`：`dataHex`, `size`（16）→ 填充后 hex，覆盖长度 `0/1/15/16/17/31/32`。
- 分享链路说明：`client.py` 的 `encrypted_post` 对分享接口同样使用 `SHARE_AES_KEY_HEX` 做 AES-CBC + PKCS7；真实请求明文是 `sorted_json_stringify(body).encode("utf-8")`，线上格式为 `base64(iv(16B) + ciphertext)`；若响应体去掉首尾空白后以 `{` 开头则按明文 JSON 处理，否则 `base64` 解码并以前 16B 为 IV 解密剩余密文。向量固定 IV 以便跨语言精确对拍，线上随机 IV 与外层 base64 封装在 L0 mock HTTP 中另测。

`signed_headers_structure` 的 runner 归一化规则：

1. 用 `input.authorization`、`input.type`、`input.client_type` 构造内存客户端配置（禁止读用户真实配置文件），调用 Rust `signed_headers(input.body)`。
2. 单独校验动态头 `Mcloud-Sign` 存在，形如 `YYYY-MM-DD HH:MM:SS,<16位字母数字>,<32位大写hex>`，且第三段等于同一 `(body, ts, rand)` 的 `cal_sign`。
3. 从完整 headers 移除 `Mcloud-Sign`，放入 `requiredHeaders`；`dynamicHeaders` 填 `["Mcloud-Sign"]`；`contentTypeExcluded` 填 `"Content-Type" not in headers`（布尔值）。由于 `signed_headers` 不应包含 `Content-Type`，正常结果即为 `true`。Rust runner 不得在剥离 `Mcloud-Sign` 后顺手改其他头名或大小写。

---

## 2. 分层测试总策略与裁决规则

### 2.1 测试金字塔与证据门禁

| 层级 | 定位 | 准入/通过标准 | 证据 |
|---|---|---|---|
| L0 Rust 单元与 mock 集成测试 | 纯函数、签名/加解密、HTTP 状态机、重试换链、缓存分页、DPAPI、任务状态机 | `cargo test --all` 全绿，`0 ignored` / `0 skipped`；核心协议模块逐文件行覆盖率 ≥80%，安全/重试/换链状态迁移分支全覆盖 | `cargo test` 输出、`cargo llvm-cov`（或等价工具）逐文件报告 |
| L1 跨语言协议向量对拍 | Python 金标准 vs Rust 纯函数 | 218 条（当前规模，只增不减）`passed == expectedTotal`，`failed/missing/extra/duplicates/invalidEntries == 0`；重复生成字节级一致 | `verify_vectors.py --rust-output` 退出码 0 的原始输出、向量文件 SHA256 |
| L2 真实账号 API 端到端 | 路由/容量/列表/文件 CRUD/批量操作/上传下载/任务控制/分享 | 核心链路 100% 通过；破坏性操作二次确认与数据零误删；服务端权限边界按 §6 口径如实披露 | 脱敏请求摘要（时间、URL 路径、业务 code、耗时）、清理清单、文件哈希校验记录 |
| L3 真实 Tauri WebView2 UI 自动化 | Playwright `connect_over_cdp` 驱动真实桌面窗口 | 主流程与异常恢复全过；键盘可达；视觉/主题/状态矩阵截图齐全；无 P0 视觉违规 | 截图集、Playwright trace、控制台与 IPC 错误日志（脱敏） |
| L4 打包与系统级验收 | NSIS 当前用户安装/卸载、免安装单 exe、自启项与二进制凭据扫描 | 干净环境（无 Python）可运行；卸载无自启残留；二进制无真实 token/密码 | 安装前后注册表/Startup/计划任务快照 diff、strings 扫描报告、SHA256 清单 |

### 2.2 缺陷等级与发布否决口径

- **P0（零容忍，任一存在即禁止交付/打 tag）**：资损/误删用户文件（尤其 1GB 基准文件）、越权读取或泄露 token/密码、明文凭据落盘、登录/下载/上传主链路不可用、核心协议向量任何一条不等、Rust panic/崩溃、破坏既有已绿行为（回归率 >0）、UI 以 emoji 充当功能图标、卸载/安装后新增开机自启项、二进制内嵌真实 token。
- **P1（核心与质量缺陷，交付前必须清零）**：错误提示误导或无重试入口、空态/加载/错误状态缺失或显示“假空列表”、断点续传字节错位、暂停/继续/限速/并发设置不生效、UI 遮挡/截断导致操作不可完成、对比度 <4.5:1、Esc/焦点陷阱失效、紫→粉渐变、`Welcome to`/`Lorem ipsum` 等空洞模板文案残留。只有纯外观级 P2/P3 在登记负责人与期限后可带单交付。
- 评级由 findings 推导：有任一 P0 → 「有阻断问题（拒绝交付）」；P1 ≥1 → 「需返工」；P0/P1 为 0 且无未披露边界 → 「可交付（附边界披露）」。**禁止写“基本没问题”“应该没问题”**。每项结论必须附命令输出、测试编号、截图或日志路径；未执行的项目写「未检查」及原因。

### 2.3 反作弊与基线纪律

1. 测试向量和 `verify_vectors.py` 归 QA 所有。Rust 开发只能修实现；不得改向量 `expected`、不得把失败用例从 runner 输出里省略、不得对失败用例写死 `expected` 返回。若认为 Python 期望本身有误，必须提交最小复现与 Python 源码行号，由 QA 复核后决定是否区分“对齐原行为”与“有意安全增强”（如 Basic 非法 base64 panic，见 §6.5），并同步更新 `notes` 和 L0 专项用例。
2. 每次回归前先跑基线并记录 `cargo test`、L1 对拍、关键 L2/L3 用例结果；改动后逐项对比。任一由 PASS 变 FAIL → 优先回退本次改动，而不是改测试期望。连续 2 轮无进展必须停止叠补丁并上报。
3. CI 静态检查禁止新增 `#[ignore]`、`it.skip`、`describe.skip`、注释掉的断言、`unwrap` 滥用导致的测试假绿；测试配置文件变更单独审查。每个已修复 P0 必须沉淀持久回归测试（Rust 侧对应模块 `#[test]` / `tests/` 集成测试），只增不删。
4. 团队视觉铁律静态扫描：前端源码 emoji 区间扫描零命中（图标统一 `@lucide/vue`），紫色→粉色渐变零命中，模板占位词零命中；视觉截图复核文字图标替代与对比度。

---

## 3. L0：Rust 单元与 mock HTTP 测试矩阵（`cargo test`）

所有 HTTP 外部交互通过本地 mock server（如 `wiremock` / `httpmock` 或注入式 transport trait）驱动，不打真实生产接口；凭据一律使用 `make_auth` 生成合成值。

| 编号 | 功能域 | 测试设计（Given / When / Then）与断言 |
|---|---|---|
| U-01 | 向量内嵌自测 | Rust 集成测试直接 `include_str!("../../tests/vectors/protocol_vectors.json")` 遍历执行全部向量并断言与 `expected` 完全相等；任一失败输出 `kind/id` 与 diff。`cargo test` 不依赖外部 Python 解释器。 |
| U-02 | 签名头静态与动态 | `personal_new` / `family` × `web` / `pc` 组合：`x-SvcType` 分别为 `"1"`/`"2"`；`X-Yun-Client-Info` 对 `web` 含 `\|9\|`、对 `pc` 含 `\|13\|`；静态头与 L1 向量一致；`Content-Type` 不在 `signed_headers` 内（由 `signed_post` 添加 `application/json`）；`Mcloud-Sign` 用返回的 ts/rand 调 `cal_sign` 自验通过。注意锁定 Python 怪癖：`x-DeviceInfo` 始终是 `\|\|9\|...` 而 `X-Yun-Client-Info` 才随 `client_type` 变化。 |
| U-03 | 请求体编码 | `signed_post` 默认 body 为 `{}` 时发送 `C.json_dumps` 紧凑字节；body 传入字典含 `<>&` 时按 `\u003c` 等转义后字节做签名，发送字节与签名字节逐字节一致。 |
| U-04 | 路由缓存命中 | mock 首次 `route/qryRoutePolicy` 返回 personal/family/group 主机；连续两次访问个人目录只触发 **1 次**路由请求；返回中缺少 `personal` 地址时报中文错误“路由策略未返回 personal 主机地址”（或契约等价明确错误），不得缓存空主机。 |
| U-05 | 路由缓存失效 | 显式刷新路由、配置账号/type 切换、或宿主机失效后的指定刷新路径会清空旧缓存并重新拉取新 host；并发 10 个请求同时 miss 路由时不得产生缓存数据竞争或写入半初始化 host（如设计 single-flight 则断言路由请求数为 1；若非 single-flight 需保证最终值一致且无脏写）。 |
| U-06 | 分页 cursor（新版个人云） | `/file/list` 第 1 页返回 `nextPageCursor="cur2"` + 100 项，第 2 页断言请求体 `pageInfo.pageCursor=="cur2"`、`pageSize==100` 且返回 `nextPageCursor=""`；合并结果顺序与总数正确；空页 + 空 cursor 立即终止。 |
| U-07 | 分页终止与防死循环 | mock 连续返回非空 cursor 或 family `totalCount>0` 不推进：设置页数/游标无进展保护（或对齐最大合理边界）并以明确错误终止，绝不在测试中超时挂死。legacy 个人云按 `startNumber/endNumber/nodeCount` 翻页，`nodeCount` 为 `null` 时按 0 容错结束。family/group 分页在 `totalCount` / `nodeCount` 为 `null` 时安全退出。 |
| U-08 | `data:null` 容错 | 列表、下载 URL、quota、上传 create 响应分别给 `{"code":"0000","data":null}`：列表返回空集合（不 panic）、quota 数值默认 0、缺少下载直链报明确错误、上传 create 缺少必要字段时报明确业务/协议错误而非解引用崩溃。 |
| U-09 | `size:null` 与字段容错 | 列表项 `size:null`、`contentSize:null` 映射为 `0`；`thumbnailUrls:null` 或空数组时 `thumb==""`，非空时取最后一个 `url`；`type=="folder"` 才判 `is_dir=true`（其他值 false）。缺少 `fileId`/`name` 必填键时返回结构化解析错误或跳过策略（以冻结 API 契约为准），绝不 panic；文件夹 `size` 按产品契约处理。 |
| U-10 | 业务 code 非成功抛错 | 参数化覆盖 `code` 为 `"0000"`、`"0"`、`"S_OK"`（成功）与 `"1001"`、`1002`（数值 code 转字符串比较）等非成功码；断言非成功抛错且优先带 `message` 其次 `desc`。`success:false` 即使 `code="0000"` 也必须抛错；HTTP 400/403/500 非 200 抛错；HTTP 200 非 JSON 抛“响应非 JSON”类错误并截断原始片段（禁止包含 token 的请求头）。 |
| U-11 | 5xx / 网络异常有限重试 | `signed_post` 对 HTTP 500/502/503 最多尝试 3 次（间隔退避），前两次失败后第三次成功则返回结果；连续 3 次失败最终抛错且请求总数恰好 3。连接超时/中断按同一上限重试；业务错误码（4xx 或非成功 JSON code）不做盲目重试。写操作 `/file/complete` 等若重试需验证服务端幂等或错误提示。 |
| U-12 | 上传分片规划与 SHA256 | 0B 文件产生恰好 1 个 `partSize=0` 的分片任务；≤30GiB（含恰好 `30*1024^3` 边界）分片大小 `100MiB`，严格 `>30GiB` 时为 `512MiB`（对齐 Python 第 1015 行边界）；`partNumber` 从 1 递增，`partOffset` 累加正确；`partInfos` 首批只取前 100 个，`getUploadUrl` 后续批次请求与返回按 `partNumber` 排序；`contentHash` 为文件全量 SHA256 hex 小写。 |
| U-13 | 分享加密请求封装 | mock `encrypted_post`（分享）：固定随机源或可注入 RNG 使 IV 确定，断言 POST 请求体是合法 base64、解码后前 16B 为 IV、后续密文按 SHARE key 可解出 `sorted_json_stringify(body)`；服务端分别返回明文 JSON 文本、`base64(iv+cipher)` 密文、HTTP 非 200、长度 <16B 解码体、非 0000 code，断言分支行为与错误提示正确。 |
| U-14 | 403 RequestExpired 换链成功 | 上传第 1 个分片：首次 PUT 返回 HTTP 403 且 body 含 `RequestExpired`（或 `Request has expired`）；随后调用 `/file/getUploadUrl`（断言携带同一批次 `partInfos`、fileId、uploadId），取新 URL 重新 PUT 同一分片成功；后续分片继续使用新映射；`/file/complete` 恰好调用 1 次且返回成功。非过期原因 403（body 无过期标识）直接报错，不换链重试。 |
| U-15 | 二次 403 RequestExpired 报错 | 首次 PUT 403 `RequestExpired` → 换链成功 → 第 2 次 PUT 仍 403 `RequestExpired`：立即失败并返回“换链后仍过期”中文错误；不发起第 3 次盲目 PUT，绝不调用 `/file/complete`，任务状态为 failed 且保留可重试上下文。 |
| U-16 | 预签名链接有效期裕量 | 除 L1 固定边界外，L0 通过注入时钟（clock trait）测试：`签发时间+有效期-当前时间-60s` 大于 0 返回剩余秒数；小于 0 截断为 `0.0`；恰好 60s 裕量临界值；缺参/非法日期回退 `840.0`。生产缓存只在剩余有效期充足时使用，临界过期触发换链。 |
| U-17 | 下载续传与原子落盘（本地 mock） | 下载流中断时目标旁保留 `.part`，原最终文件不被半截内容覆盖；Range 请求 `bytes=<已下载字节>-` 且服务端 206 时追加字节并校验总大小/哈希；服务端忽略 Range 回 200 时截断 `.part` 从 0 重下（不叠加错误尾部）；完成后原子重命名替换目标文件；请求带 `Origin: https://yun.139.com` 与 `Referer: https://yun.139.com/`。 |
| U-18 | DPAPI 加解密与无明文 | Windows 实机（非 mock）调 `CryptProtectData`（CurrentUser 绑定）：同一密文可解密还原原始字节；密文文件与内存序列化结果中**不包含**明文的 ASCII/UTF-16LE 字节或其 base64 子串（≥16 字节窗口扫描）；篡改任意字节后解密返回干净错误而非旧数据；坏文件不会静默当作已登录。密码、短信验证码绝不进入持久化字段或 DPAPI 文件结构。 |
| U-19 | 凭据迁移不覆盖旧文件 | 给定含有效合成凭据的临时 `~/.cmcc139.json` 副本（通过重定向 HOME/路径参数隔离）：迁移一次后 `%APPDATA%\139PanNext\` 下生成 DPAPI 加密存储；旧 `~/.cmcc139.json` 字节、mtime 完全不变；后续启动优先读新存储；新存储损坏时报错提示重登，不静默覆盖。 |
| U-20 | 登录候选安全增强（Python 已知崩溃点） | 直接给 Rust `extract_candidates` 输入 `"Basic %%%invalid%%%"`、`"Basic aGVsbG8"`（缺 padding）、非 UTF-8 合法 base64、URL-encoded `authorization`：断言返回空候选且**绝不 panic**。Python `browser_login.py:144` 的 Basic 分支缺少 try/except 会抛 `binascii.Error`，Rust 此处要求安全增强返回空（L1 向量只含 Python 不崩溃的非法 base64 用例，两条契约分别验证）。 |
| U-21 | 任务状态机与队列并发 | 任务状态迁移覆盖 Queued→Running→Paused→Running→Completed、Running→Canceling→Canceled、Running→Failed→Queued(retry)；非法迁移（如 Completed 后再 Pause）被拒绝且状态不变；并发修改任务表无死锁；同时运行任务数上限严格受并发设置约束；暂停后不再派发新分片 PUT。 |
| U-22 | 协议加密边界错误 | 非 16 字节块整数倍的密文解密、空密文解密、PKCS7 填充字节为 0 或超长的解包：返回 `Err`，绝不 panic。CBC/ECB 密钥长度分别为 16/24/32 合法集，非法长度返回明确错误。 |

---

## 4. L1：跨语言向量对拍执行口径

当前 218 条向量分布（由脚本真实生成，`verify_vectors.py` 强制最低数量与全覆盖）：

| kind | 条数 | 关键覆盖点 |
|---|---:|---|
| `json_dumps` | 20 | 空对象/数组、嵌套、中文 emoji、引号反斜杠换行键、`<>&` 与 `<script>`、布尔/null/0/负数/大整数、`/` `%` `+`、`"true"`/`"123"` 字符串不展开 |
| `sorted_json_stringify` | 30 | 乱序嵌套键、Unicode 码点中文键、数组保序、字符串 JSON 怪癖（`123`/`-12`/`true`/`null`/`[1,2]`/对象/双层编码/`"x"`/`"001"`/前后空白），普通字符串 |
| `encode_uri_component` | 17 | 空格 `%20`、`!*'()`、`/`、` :?&#=+@ `、`~._-`、UTF-8 中文/emoji、控制字符/NUL、已编码 `%`、长中文空格 `&` 文件名 |
| `cal_sign` | 22 | 空 body、`{}`、中文、`<>&`、特殊字符大杂烩、数字键乱序、固定多组 ts 与 16 位 rand、长报文、emoji |
| `crypto` | 46 | KEY_HEX_1 与 `bytes(range(24))` 的 CBC 加解密（空/16B 倍数/非倍数/中文/全字节域）、KEY_HEX_2 ECB 解密、SHARE key CBC 加解密、PKCS7 边界 |
| `auth_codec` | 25 | `make_auth` 常规/邮箱/特殊账号；`auth_account` 合法与异常；`auth_expiry_ms` 4/5 段 pipe token、过去时间、0、非数字、浮点字符串、非 base64、段数不足、空白数字 |
| `merge_cookies` | 12 | 覆盖保序、空 value 忽略且不清空旧值、Path/HttpOnly 属性剥离、多 `=` 值、同名大小写敏感、重复 existing 键 |
| `signed_headers_structure` | 6 | `personal_new`/`family` × `web`/`pc`，多种 JSON/中文/`<>&` body；静态全头精确比对 + 动态签名独立校验 |
| `login_extract` | 26 | Basic/裸 base64/URL-encoded authorization、ORCHES-C-TOKEN/AUTHORIZATION、logininfo 单层/双层/URL 编码、SIMPLIFY/ENCRYPT、auth_token 两种账号组合、无账号不产候选、邮箱/手机号、非法 base64、多源优先级与跨源配对怪癖 |
| `link_expiration_bounds` | 14 | 过去时间+正/零/负 TTL → `0.0`；无 query、缺参数、格式错误、键大小写不符、fragment 冒充 query、首参数优先 → 固定结果 |
| **合计** | **218** | 所有 `id` 全局唯一；生成器重复执行 SHA256 不变 |

QA 已完成的生成/核验自测证据（非 Rust 实现验收结果）：生成两次文件 SHA256 完全相同；`verify_vectors.py` 自检 `PASS`（218/218 重算相等）；使用临时副本注入「改 1 个 actual、删 1 条、加 1 条 extra、整型改布尔型、篡改向量文件 expected」5 类变异，核验脚本全部返回退出码 1。Rust 开发完成后仍须实际跑 §1.2 命令并贴输出。

---

## 5. L2：真实账号 API 端到端测试矩阵

### 5.1 账号、凭据与数据安全准备

- 凭据来源：用户本人已登录的 `~/.cmcc139.json` 只读导入一次（迁移测试在临时 HOME 下进行）或由桌面内嵌登录获得。QA 与自动化脚本**不打印、不写入日志/截图/测试报告** `Authorization`、Cookie（含 `RMKEY`）、密码与短信码。所有脱敏摘要只保留业务 `code`、HTTP status、耗时、远端文件 ID（必要时部分打码）与文件大小。
- 所有新建远端目录和文件统一命名前缀 **`139pannext-e2e-<timestamp>-...`**（如 `139pannext-e2e-20261225T100000-fixture`），登记到当次测试清单（fileId、原始路径、类型、创建时间、SHA256）。测试完成后**全部移入回收站（batchTrash）并输出清理清单**，核对清单内每一项状态均为“已入回收站”；若某项清理失败，单独列“残留项与手动处理路径”，不得宣称清理完成，也绝不碰清单外文件。
- **1GB 基准文件绝对保护规则**：`/test/test-1gb.bin` 是用户网盘既有测试文件。
  - 默认只做**只读**操作：列表解析、取下载直链、带 Range 分段下载并校验区间字节、链路过期换链。
  - **绝不对它调用删除/移入回收站接口。**
  - 如验收项明确要求重命名或移动演练（非默认必做），必须先记录原始 `fileId`、`name`、父目录 `parentFileId` 与完整路径 `/test/test-1gb.bin`，使用 `try ... finally` 保证**改名后立刻改回原名、移动后立刻移回原父目录**；演练结束立即重新 resolve `/test/test-1gb.bin`，断言路径存在、`fileId` 与 `size` 未变。优先用新建的 `139pannext-e2e-*` 临时文件代替它做改名/移动验证。

### 5.2 端到端用例矩阵

| 编号 | 场景 | 步骤与验收点 |
|---|---|---|
| E2E-01 | 路由与容量 | 完成初始化路由（personal/family/group host 获取）与 quota 查询；`total/free/used` 单位换算为字节合理（`0 ≤ free ≤ total`，`used = total - free` 容差 1MB 内）；`user_domain_id` 缺失时给明确提示而非发无效请求。 |
| E2E-02 | 新版个人云目录与路径解析 | `list_dir("/")`、逐层 `resolve` 到已知子目录、返回字段（id/name/size/is_dir/updated）类型正确；路径不存在时返回“路径不存在”中文错误，中间段是文件时报“不是目录”。目录缓存命中时第二次进目录不发重复 list 请求，mkdir/rename/move/upload/remove 后缓存失效能看到最新列表。 |
| E2E-03 | 小文件全生命周期 CRUD | 在专用测试目录 mkdir 子目录 → 上传 0B 文件、非 16 倍数文本（含中文名/空格/`&`）、已知 SHA256 的二进制文件 → 列表出现且大小正确 → rename 改名 → 新路径可 resolve，旧路径报不存在。 |
| E2E-04 | 移动与复制（含批量） | 新建 3 个 `139pannext-e2e-<ts>-*` 小文件，先单文件 `move`（复制分支 `copy=True` 与移动分支 `copy=False`）到子目录：复制后源与目标并存且内容哈希一致；移动后源消失目标出现。批量移动/批量复制同一批 `fileIds` 传给 `/file/batchMove` / `/file/batchCopy`（L0 断言请求体数组多元素，L2 验证真实批量结果）。 |
| E2E-05 | 删除进回收站（含批量） | 对新建的多个测试文件触发批量删除/移入回收站：非个人云新版类型在前端直接禁用并提示仅支持范围，后端 `_need_personal_new` 拒绝（mock 验证）；`personal_new` 请求 `/recyclebin/batchTrash` 的 `fileIds` 一次包含全部选中 ID；完成后列表不再显示这些项，二次确认弹窗列明对象名称和“移入回收站”语义。 |
| E2E-06 | 1GB 文件只读链路核验 | 对 `/test/test-1gb.bin` 取 `download_url`（`cdnSwitch && cdnUrl` 优先分支与非 cdn `url` 分支按实际响应判断），使用 Range 读取头部 4MiB、中部 4MiB、尾部 4MiB；服务端 206 时响应体长度恰为请求区间大小、尾部 Content-Range 总长度为文件实际大小。全程不执行 rename/remove（若专门演练改名/移动，严格按 §5.1 `finally` 恢复与复核）。 |
| E2E-07 | 分片上传与秒传分支 | 构造本地约 205MiB 已知 SHA256 的临时文件 `139pannext-e2e-<ts>-205mb.bin` 上传：产生至少 3 个 100MiB 分片、跨 100 分片批次接口在 L0 已测，`partNumber` 顺序正确，上传完成 `/file/complete` 成功且远端 size/哈希正确；同一内容在同目录改名前重复上传观察 `exist`（秒传/已存在）或 `rapid_upload`（`partInfos is None`）返回分支并如实记录服务端实际行为。测完将该测试文件入回收站。 |
| E2E-08 | 断点续传（真实链路受控中断） | 下载大文件（优先使用自有新建测试大文件；用 1GB 文件仅做只读副本下载到本地），通过本地拦截代理或主动取消在 ≥32MiB 后中断，确认 `.part` 大小 >0；触发重试/继续后首个新请求带正确 `Range` 偏移，最终文件字节数与全量 SHA256 和源文件一致；模拟服务端对 Range 返回 200 时客户端安全重下不拼错文件。 |
| E2E-09 | 暂停 / 继续 / 取消 | 上传或下载任务 Running 时点击暂停：任务状态变为 Paused 而非 Failed，进度百分比与已传字节停止增长，不产生未捕获网络异常弹窗；继续后从已完成分片/字节附近继续（统计后端字节计数或代理请求区间，不得悄悄从零全量重来）。取消 Running 任务：在合理超时内停止所有活动分片请求，状态变 Canceled；对临时 `.part` 的保留/清理行为符合产品明示规则，远端不产生未确认完成的可见半成品文件（或失败清理逻辑明确披露）。 |
| E2E-10 | 失败重试与上传换链 | 在可控代理中注入一次 PUT 500/连接重置：任务按策略重试后成功，界面展示重试次数或恢复过程。注入一次上传 URL 过期 403 `RequestExpired`：观察到重新请求上传 URL 后 PUT 成功；连续两次注入过期则任务 Failed、错误提示含换链后仍过期、点击“重试”可重新走完整任务并成功。 |
| E2E-11 | 限速生效验证 | 在任务设置中设限速（如 2 MiB/s），传输大小 ≥64MiB 的测试负载持续 ≥25s：排除启动/收尾各 3s 瞬时窗口后，滚动窗口平均吞吐落在设定值的 ±15% 以内（如 [1.7, 2.3] MiB/s），修改限速值后 10s 内新速率随设定改变；UI 显示速度与实测数量级一致（允许 MB/MiB 单位差换算）。 |
| E2E-12 | 并发设置生效验证 | 通过本地 mock 下载/上传 endpoint（在 4 个分片请求上加可观测延迟）或代理连接跟踪测量在途 PUT/Range 请求峰值：并发设为 1 时峰值 ==1，设为 2 时峰值 ≤2 且能达到 2，改回 4 后峰值 ≤4；降低并发后新派发请求受新上限约束。并发任务总数限制与单文件分片并发上限按产品契约分别核对并在报告中写明测量口径。 |
| E2E-13 | 上传大小限制与 `client_type` | `client_type="web"` 与 `"pc"` 的请求头差异按 L1/U-02 核对；前端/后端单文件上限校验（web 50GB、pc 500GB 的产品说明口径）通过本地小成本边界模拟或纯函数测试验证，不需要真实上传 50GB 文件。 |
| E2E-14 | 个人云类型切换与不支持写操作 | 切换 type 后根目录 ID 正确（`personal_new` 为 `/`、`personal` 为 `root` 等），目录缓存不串 type；非 `personal_new` 类型调用 mkdir/rename/move/remove/upload 时前端禁用或给出明确中文范围错误，不向服务端发错接口。 |
| E2E-15 | 测试残留清点 | 测试结束导出本轮所有 `139pannext-e2e-<timestamp>-` 前缀对象清单，逐项执行移入回收站并复查原目录为空；输出表格：序号、名称、fileId（可部分打码）、大小、清理结果、清理时间。未清理项为 0 方可签核清理步骤。 |

---

## 6. L3：真实 Tauri WebView2 UI 自动化（Playwright CDP）

### 6.1 启动与连接方法（真实 WebView2，不用普通 Chromium 冒充）

1. 选择空闲回环端口（示例 19229，脚本动态探测空闲端口并只绑 `127.0.0.1`）。在启动桌面进程前设置环境变量：
   - PowerShell：`$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=19229"`
   - Bash：`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=19229" npm run tauri dev`（Release 验收时直接启动 Release 单 exe，方法相同）。
2. 等待 `http://127.0.0.1:<port>/json/version` 可达后，Node/Python Playwright 执行 `chromium.connect_over_cdp("http://127.0.0.1:<port>")`。遍历返回的 `contexts()` → `pages()`，选择应用主窗口页面（生产构建通常为 `http://tauri.localhost` / `tauri://localhost` 或项目 Tauri 配置中的 dev URL），不要误连开发者工具页或外部登录窗口。
3. 内嵌登录使用独立 WebView2 窗口（D07：`profile_identifier` 隔离）：通过 CDP `/json/list` 或 Playwright context `page` 事件发现并切换到该窗口句柄；窗口关闭后断言句柄销毁。外部浏览器 CDP 兜底窗口（Python 方案改为 Rust 抓取）同样验证关闭/超时后浏览器子进程与临时 profile 被清理。
4. 注意桌面测试配置目录：默认 `%APPDATA%\139PanNext\` 可能在 dev 与 Release 间共享。测试前备份现有设置（不含打印凭据），或使用支持测试数据目录隔离的构建配置；测试结束后恢复原配置，绝不覆盖用户真实 DPAPI 凭据。结束后清除环境变量并退出应用，确认无残留 `139PanNext.exe` / 多余 WebView2 进程。

### 6.2 UI 自动化矩阵（每项关键步骤截图 + trace）

| 编号 | 场景 | 自动化步骤与断言 |
|---|---|---|
| UI-01 | 登录弹窗四页签切换与校验 | 打开登录弹窗，依次点击四个页签（按最终实现冻结文案核对：内嵌网页登录、Authorization 导入、Cookie 快登、账号密码/短信风控），断言每页只有对应表单可见，重复来回切换不报错。Authorization 输入框不明文回显完整 token 到可见文本/日志（type=password 或有遮罩与显隐切换）；填入伪造无效 token 提交，显示中文认证失败提示，弹窗不关闭、不显示假登录成功，界面与控制台均不出现完整 token。 |
| UI-02 | 内嵌网页登录与外部兜底 | 内嵌页签加载 139 官方登录页（域名白名单校验：只允许 `139.com` / `10086.cn` 相关可信子域，非白名单外链拒绝在登录 WebView 内执行脚本跳转并交系统浏览器处理）；抓取到请求头 Authorization 后自动验证并关闭弹窗（mock/真实账号验证按环境执行）；点击“外部浏览器抓取”兜底入口能启动受控流程，取消后浏览器进程被清理。 |
| UI-03 | 密码 + 短信风控流 | 错误密码/触发风控码（用 mock IPC 或拦截响应注入短信风控场景）→ 弹出短信验证码输入提示与已发送手机号脱敏展示；输错验证码返回明确中文提示；密码与验证码不被写入 `localStorage` / IndexedDB / 日志文件，弹窗关闭后输入框密码清空。 |
| UI-04 | Cookie 快登失败恢复 | 缺少 `RMKEY` 或 `Os_SSo_Sid` 的 Cookie 字符串提交 → 明确提示缺少哪类凭据，不闪退、不清空用户正在输入的其他字段。 |
| UI-05 | 文件 CRUD 与删除二次确认 | 选中一个新建的测试文件点删除：确认框显示**具体文件名**与“移入回收站（可恢复）”语义；按 Esc 和点“取消”均关闭且 **0 次**删除 IPC 调用；重新打开点“确认”恰好触发 1 次删除 IPC 并刷新列表（先用 mock IPC 精确计次，再在测试目录做真实删除）。新建/重命名输入空名、含 `/` 非法字符、超长名时字段旁提示且不发出请求。 |
| UI-06 | 多选 / 搜索 / 排序 | Ctrl/⌘ 点选、Shift 范围选、全选按钮（明确“当前页”还是“全部已加载”范围）后工具栏显示选中数 N，批量操作 payload 项数恰为 N；搜索输入即时过滤名称（清空恢复），匹配中文不区分英文大小写（按产品规则）；按名称/大小/修改时间升降序切换排序正确，文件夹与文件分组规则前后一致；0 结果展示带“清除搜索/返回”动作的空态而非白屏。 |
| UI-07 | 右键菜单与边界定位 | 在文件行右键出现上下文菜单（打开/下载/重命名/移动/复制/分享或详情/移入回收站，按实现菜单核对），菜单项与当前选中态联动；在窗口右边缘与下边缘触发菜单时不超出视口不被裁切；点击外部、按 Esc 关闭菜单且焦点回到触发项。菜单图标全部为 Lucide 矢量图标，无 emoji。 |
| UI-08 | 上传/下载任务面板全状态 | 注入/执行 Queued、Running（百分比与速度实时更新且进度 ∈[0,100]）、Paused（继续按钮可用）、Completed（可打开所在目录或文件定位）、Failed（展示中文原因与“重试”按钮）、Canceled 状态；暂停/继续/取消/重试按钮只在合法状态启用；任务面板收起再展开任务列表不丢；失败原因含 403/过期时不展示原始 token URL 的敏感签名参数。 |
| UI-09 | 分享模式 | 切换分享模式输入单个 `link_id`、`link_id#password`，以及逗号/空格/分号分隔的多个链接：解析数量正确；提取码错误显示对应中文提示；无登录态时仅在接口给 `presentURL` 时可下载直链，否则给“分享下载需要登录账号”提示；登录态按优先级回退 `cdnDownloadUrl` → `redrUrl` → `downloadURL` → `presentURL`（L0 mock 覆盖顺序，L3 验证列表与点击下载链路）。未提供真实外链时真实分享列表项标「未检查—待用户提供 link_id」，仅验收 mock 界面态。 |
| UI-10 | 主题切换与持久化 | 切换浅色/深色主题：背景、正文、边框、状态徽章同步切换，无白块图片或不可读深色按钮；截图保存；重启应用后主题保持用户选择。正文与背景对比度抽样实测 ≥4.5:1（大号字 ≥3:1），非文本控件边界/焦点指示 ≥3:1。 |
| UI-11 | 纯键盘主流程导航 | 只用 Tab / Shift+Tab / Enter / Space / Esc 走完：打开登录弹窗→切页签→输入→关闭；主列表聚焦文件→打开右键菜单（ContextMenu/Shift+F10）→取消对话框。要求焦点可见（不被 `outline:none` 吃掉）、模态框焦点困在框内且关闭后焦点回到触发按钮、图标按钮有 `aria-label` 或可读文本。 |
| UI-12 | 异常文件名与 XSS 防护 | 列表渲染文件名 `<script>window.__xss=1</script>`、`<img src=x onerror=window.__xss=1>`、`" autofocus onfocus=alert(1) x="`、超长 200 字中英文混合 + emoji（测试构造数据或 mock）：页面以纯文本显示源码字符，不执行脚本（`window.__xss` 未定义、无 alert），长名省略号 + hover/title 可查看全名且行布局不撑破。前端禁用 `v-html` 渲染远端文件名。 |
| UI-13 | 多窗口尺寸与状态矩阵截图 | 窗口尺寸至少覆盖 `1024×768`（最小可用桌面尺寸）、`1280×800`、`1920×1080`，另测产品支持的最窄宽度；每个尺寸在浅色/深色下截主界面；单独触发加载骨架/加载态、空目录空态、接口错误态（保留已有数据并提供重试，不得清空成假空列表）、超长文件名态。检查无横向滚动条、无按钮重叠/截断，弹窗贴边不裁切。 |
| UI-14 | 视觉合规与模板味检查 | 代码正则扫描 + 截图人工复核：emoji 作为功能图标 = 0（P0）；紫→粉渐变 = 0；`Welcome to` / `Lorem ipsum` / `Sign up today` / 生产环境 mock 演示行 = 0；单页 AI 模板签名特征 ≤2；按钮图标语义一致。若执行环境支持，另跑专家包 `visual_metrics_check.py`、`design_contract_check.py`、`dom_probe.py --check` 并记录原始结果；未跑的 9 条浏览器实测项在交付说明逐条点名，不以“跳过”冒充通过。 |

截图存档建议（构建产物目录，不进源码包）：`target/qa-screens/<timestamp>/l3-main-1024-dark.png`、`...-1280-light.png`、`...-1920-light.png`，以及登录四页签、删除确认框、任务面板各状态、空/错/长文件名、分享模式各一张；报告中记录每张图对应测试编号与真实窗口尺寸。

---

## 7. L4：打包、安装/卸载与系统安全验收

前置：Rust MSVC stable + VS Build Tools 2022 + WebView2 Runtime 构建环境就绪；执行 `npm ci`、`npm run build`（含 `vue-tsc` 与 Vite）、`npm run tauri build`。记录 `139PanNext.exe`（免安装单文件）和 NSIS `*setup.exe` 的 SHA256、大小、文件版本信息。安装包目标体积参考 10–20MB；若超出记录实测值与原因（不以目标名义造假）。

### 7.1 干净环境免安装验收（L4-PORTABLE）

1. 在**无 Python、无 Node**（确认 PATH 中 `python --version` / `python.exe` 均找不到，必要时临时移出系统 Python 目录并用干净 PATH 环境变量启动）的 Windows 测试环境/干净临时目录，仅复制 `139PanNext.exe` 一个文件（不复制源码、DLL 目录或 Python sidecar）。
2. 直接双击或通过干净 shell 启动：程序正常出现主窗口、能完成内嵌 WebView2 初始化与核心列表加载，不弹“缺少 python.exe / 找不到 client.py”错误。通过进程监控工具（Process Monitor / PowerShell `Get-CimInstance Win32_Process` 按 ParentProcessId 查询）确认整个运行期间**未拉起 `python.exe` / `pythonw.exe`**。
3. 检查凭据与配置文件生成位置在 `%APPDATA%\139PanNext\`（或代码明确约定的用户数据目录），**不写入 exe 所在目录**，不修改同级旧 Python 项目的 `~/.cmcc139.json` 或 `cmcc139/` 文件。
4. 最小化到托盘仅手动保持进程运行（D06）：从托盘右键选择“退出”后，`139PanNext.exe` 与属于本实例的 WebView2 子进程全部退出，不后台残留常驻进程。

### 7.2 NSIS 安装 / 快捷方式 / 卸载与零自启验收（L4-NSIS）

安装模式必须为 `currentUser`（D06、PROJECT_STATE 已锁定），默认不要求管理员提权。

1. **安装前快照**（保存为文本/JSON 供 diff）：
   - 注册表 Run 键：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`、`HKLM\Software\Microsoft\Windows\CurrentVersion\Run`（含 Wow6432Node 视图）全部值名与数据。
   - 启动文件夹：用户 `shell:startup` 与公共 `shell:common startup` 的文件清单（含隐藏文件/lnk）。
   - 计划任务：`Get-ScheduledTask` 导出任务路径+名称+操作列表；自启动类型 Windows 服务基线。
2. 静默或交互式 NSIS 安装：默认路径正常，过程中无强制重启、无捆绑软件；开始菜单（当前用户 `%APPDATA%\Microsoft\Windows\Start Menu\Programs`）生成 139PanNext 快捷方式（及卸载项）。检查快捷方式目标路径、工作目录指向已安装 `139PanNext.exe` 且图标正常。
3. 从开始菜单快捷方式启动：版本号与构建产物一致，核心功能可运行；然后正常关闭窗口并确认退出行为符合产品说明（最小化到托盘时通过“退出”彻底退出）。
4. 运行后再跑第 1 步全部快照并 diff：新增 Run 值、新增 Startup 快捷方式、新增登录/自启计划任务、新增自动启动服务 **全部必须为 0**。
5. 通过系统“应用和功能”或自带卸载程序卸载：安装目录二进制与卸载程序清除、开始菜单应用快捷方式消失、Run/Startup/计划任务快照与安装前 diff 依旧为 0。若卸载器保留 `%APPDATA%\139PanNext\` 用户数据/DPAPI 凭据，必须在交付说明明确“保留用户数据”策略并经确认；**无论如何绝不留任何自启残留**。

### 7.3 二进制硬编码凭据扫描（L4-SECRETS）

1. 在测试机上读取当前真实测试账号的 token/Authorization 到内存变量（绝不打印明文），对以下目标做原始字节扫描（ASCII/UTF-8 与 UTF-16LE 两种编码形式）：
   - Release 构建的免安装 `139PanNext.exe`；
   - NSIS 安装后目录里的主 exe 与随包资源文件（NSIS 安装包本身压缩后不能直接靠 strings 判全，因此必须扫**安装解包后的全部二进制与资源**）；
   - 安装器与前端打包 JS/CSS 静态资源。
2. 断言：当前测试账号的真实 Authorization 字符串、真实 base64 token、登录密码、`RMKEY`/Cookie 值命中次数为 **0**。通用模式扫描 base64 候选（连续 base64 字符长 40+），解码后若以 `pc:` 开头且第三段 token 长度 ≥20 且不含合成标记 `synth`（不区分大小写），列出文件偏移并人工复核为**真实凭据 → P0 立即阻断**；扫描脚本自身输出只写哈希前缀与偏移，不写凭据明文。
3. 说明：协议常量 `KEY_HEX_1` / `KEY_HEX_2` / `SHARE_AES_KEY_HEX` 属于客户端公开协议参数，允许存在，不能与“硬编码用户 token”混为一谈。同时检查构建产物不依赖开发机绝对源码路径 `C:\Users\Administrator\agents\...` 运行（若 panic 调试字符串含构建路径仅作信息项记录，若代码运行时尝试打开该路径则阻断）。

---

## 8. 安全、性能与可访问性专项底线

### 8.1 桌面端安全基线（任一凭据泄露项均为 P0）

| 检查域 | 验收标准 | 测试方式 |
|---|---|---|
| 静态存储加密 | Authorization 持久化仅 DPAPI CurrentUser 密文；密码与短信码只驻内存不落盘、不进日志；文件位于 `%APPDATA%\139PanNext\`，ACL 不授予其他普通用户读权限（检查文件 DACL 或用户目录私有权限） | 文件字节扫描 + ACL 查看 + U-18/U-19 |
| 日志与错误脱敏 | 网络错误、业务错误 JSON、IPC 报错、控制台日志不打印完整请求 `Authorization`、`Cookie`、token URL 的敏感 query（或签名链接整体打码）。分享直链下载失败日志只记录 host + path 或参数键名 | 故意触发 401/403/非 JSON 响应，扫描所有日志文件含真实 token 为 0 |
| WebView2 XSS 与 CSP | 远端文件名/分享名一律文本插值；检查 `tauri.conf.json` CSP：禁止远程 CDN 脚本、禁止 `unsafe-eval`（`unsafe-inline` script 亦不应放行）；连接外域仅限协议所需域，图片加载策略不泄露 token 查询参数 | 静态审查 + UI-12 注入 + 拦截 CSP 违规 console |
| Tauri IPC 与能力权限 | capabilities 只开放实际用到的最小权限；IPC 命令参数做类型/长度/枚举校验，远端路径不拼进本地 shell 命令执行；打开本地目录或外链只允许明确安全的 scheme（`https:`）与系统路径 API | 代码审查 + 畸形 IPC 参数模糊测试不 panic |
| 内嵌登录隔离与导航 | D07 隔离 `profile_identifier`；登录窗口不把非白名单页面导航留在带抓取权限的上下文；关闭登录窗口后 Cookie/缓存按设计清理或隔离；CDP 调试端口只监听 `127.0.0.1` 且退出后关闭 | 导航到外部测试页验证拦截 + 端口连接检查 |
| 凭据导入与明文临时文件 | 下载 `.part` 与临时文件不含凭据；导入旧 JSON 后无需把明文 token 写进新临时副本再删（直接内存解密迁移）；绝不覆盖旧配置 | 监控临时目录与句柄 + U-19 |
| 供应链与依赖 | `npm ci` 锁文件安装成功，`npm audit --omit=dev --audit-level=high` 高危为 0（若存在传递依赖误报需逐条给出依据并记录裁决，不得直接删配置）；`cargo audit`（环境有该工具时）执行并贴结果，未安装则写「未检查—工具未安装」 | 命令原始输出 |

### 8.2 性能预算（报 P95，不只报平均值）

| 指标 | 预算 | 测量方法 |
|---|---|---|
| Release 冷启动到主界面可交互 | ≤3.0s（5 次中位与 P95 报告） | Playwright 记录进程启动到主列表/空态可操作时间戳 |
| 列表/配额 API P95（已路由、非上传下载 CDN） | <500ms（排除服务端整体故障窗口；样本 ≥20 次 warm 请求） | 注入 transport 计时并保存每次耗时序列，Python/脚本计算 P95 |
| 大目录渲染 | 10,000 条目内存数据不崩溃；若使用虚拟滚动则 DOM 中同时存在的行节点 ≤200，滚动无明显白屏；未虚拟滚动则必须如实记录 DOM 节点数与卡顿帧 | L0 构造数据 + Playwright 注入 mock IPC 列表后滚动测量 |
| 本地搜索/过滤响应 | 1 万条本地过滤 P95 <100ms（在 WebView2 内用 performance.now 采样 20 次） | 页面内脚本计时或 Playwright trace |

Lighthouse 面向公开网页，不适合作为 Tauri 登录态桌面窗口唯一指标；用 WebView2 内 `performance.getEntriesByType("navigation")`、长任务（Long Tasks API）与 IPC 计时替代并在报告中写明测量环境。

### 8.3 可访问性底线

Tab 完整走通登录、列表选择、删除取消、任务暂停/重试、设置主题；原生或等价 `button`/`role` 语义；所有输入有 `<label>` 或 `aria-label`；对话框 `role="dialog"` + 标题关联；错误提示可被辅助技术读取（非仅颜色变化）；正文字号 ≥13px（桌面信息密度）且正文对比度 ≥4.5:1；焦点环清晰可见；不用颜色作为区分成功/失败唯一信号。失败项按 P1 处理（导致功能完全无法键盘操作升 P0/P1 按影响定级，主流程不可键盘完成至少 P1 阻断交付）。

---

## 9. 已知服务端/权限边界与金标准怪癖披露口径

### 9.1 四项强制边界（不能当代码 bug，也不能掩盖）

| # | 边界 | 无外部补充条件时的验收口径（判定通过的最低条件） | 必须写进交付报告的披露原文要点 | 有补充条件时的加测项 |
|---|---|---|---|---|
| ① | `personal` 旧版个人云本账号服务端返回「无接口权限」 | 界面**明确展示中文权限错误提示**（保留服务端“无接口权限”语义或原 message），应用不崩溃、不弹未捕获异常、**不显示成“文件夹为空”的假空列表**，也不提供看似成功却失败的写入按钮（写按钮禁用或点击后明确拒绝） | 「旧版个人云（type=personal）在本账号下被服务端返回“无接口权限”，已验证权限错误的中文展示、不崩溃与非假空列表；该域目录数据与文件写入链路因服务端权限未做验证，未宣称通过。」 | 若换有权限账号/服务端放开，重跑 `list_personal_legacy` 分页、`downloadRequest` 以及可用写接口矩阵 |
| ② | `family` / `group` 需要 `cloudID`（当前未提供有效 cloudID） | 未提供 cloudID 时：验证必填参数校验（前端提示需填写 cloudID 或明确禁用依赖项并解释，后端不发缺参垃圾请求或收到服务端参数错误后转成人话）；已配置但内容为空时展示明确空态/引导，不崩溃 | 「家庭云/共享群（family/group）因未提供有效 cloudID，仅完成参数校验、错误与空态提示验证，真实列表/上传下载/移动删除数据链路未实测。」 | 用户提供可用 cloudID 后，在专用测试目录创建 `139pannext-e2e-*` 跑读取、下载、权限允许范围内的写入与回收，测完清理并列出清单 |
| ③ | 真实外部分享链接 `link_id` 需用户提供有效链接 | 未提供有效外链：L0 mock 验证分享 CBC 加解密（同一 SHARE key）、`sorted_json_stringify` 请求体结构、`base64(iv+ct)` 封包/解包、`share_list` 与 `share_download_url` 各回退 URL 分支、`presentURL` 与登录态分支参数结构；UI 用 mock 验证分享模式交互。不得用自造假 linkID 请求失败后声称分享功能已实测 | 「真实外部 139 分享链接列表与直链下载未做线上实测（未提供有效 link_id）；分享协议加解密、参数结构与回退逻辑已通过 mock/L1 测试。提供有效外链（含提取码格式 link_id#password）后补测。」 | 用户提供有效 `link_id`（及密码）后实测 `getOutLinkInfoV6` 根目录与子目录 `pCaID`、目录合并去重规则、无密码/错密码/有密码、`presentURL` 与 `dlFromOutLinkV3` 真实下载 Range |
| ④ | `/test/test-1gb.bin` 为用户既有基准文件 | 默认只读；若做改名/移动演练则立即改回原名/移回原位，测试后路径、fileId、size 完全不变；**永不删除/移入回收站**。任何导致该文件丢失或留在错误位置的行为直接判 P0 | 交付报告中单独附一行「1GB 基准文件终态核验：`/test/test-1gb.bin` 存在、fileId/size 未变、未删除」及所用只读 Range 区间结果 | — |

### 9.2 Python 金标准怪癖与有意安全增强（写进交付说明避免误判）

1. `sorted_json_stringify` 会把**任何字符串值**先当 JSON 解析：`"123"`→数字 `123`、`"true"`→布尔 true、`"null"`→null，甚至嵌套字符串也递归展开；而 `"001"` 因 JSON 前导零非法保持字符串 `"001"`。`json_dumps` **不做**这种展开。Rust 不可图省事把两个函数合并成一个序列化器。
2. `signed_headers` 中 `X-Yun-Client-Info` 的 `||13|`（pc）/`||9|`（web）随 `client_type` 变，而 `x-DeviceInfo` 硬编码 `||9|` 不变；向量锁定此原行为。
3. `login_extract` 对 `authorization` 不做 URL-decode（URL-encoded base64 原行为通常不识别），而 `logininfo` 经 `_json_field` 会 `unquote` 且最多支持双层 JSON 字符串解析；账号先取一个共享值，再循环多个来源的 token 与该账号配对（跨源配对怪癖已进向量）。若产品决定增强 URL-encoded `authorization` 识别或修正跨源配对，必须作为「产品确认后的有意偏离」单独立项并改测试契约，不能在对拍里悄悄改期望。
4. **Python 原缺陷的安全增强**：`browser_login.py` 第 144 行对带 `Basic ` 的值直接 `base64.b64decode(...)` 无 try/except，padding 非法会抛异常。Rust 实现必须捕获所有 base64 解码错误并返回空候选（U-20），不得为追求“和 Python 一模一样”而复刻 panic。
5. `merge_cookie_header` 对 Set-Cookie 空 value 忽略（旧值不被清空），但 existing 里空 value 键会保留；字典同名覆盖不改变首次插入位置。Rust `HashMap` 迭代无序，**必须用 IndexMap/Vec+位置表或有序结构**保证 Cookie 输出顺序稳定，否则 L1 字符串精确比对会随机失败。

---

## 10. 最终交付质量报告模板与裁决流程

QA 在 Phase 4 出具 `QA-REPORT.md`（或主交付报告对应章节），每一项粘贴真实命令输出与文件路径：

| 指标 | 报告值 | 放行标准 |
|---|---|---|
| `cargo test --all` | 通过数/总数，ignored 数（必须 0） | 100% 通过，0 ignored |
| L1 跨语言向量 | `passed / failed / missing / extra / duplicates / invalidEntries` | 218 全过，其余全 0，退出码 0 |
| 回归率 | 基线 PASS 而本轮 FAIL 的旧行为数 | 0（非零先回退） |
| 测试反作弊 | 新增 `#[ignore]` / 删测试 / 弱化断言 / 改向量期望 | 0 未解释变更；向量 SHA256 与 QA 发布版一致 |
| P0 / P1 未清缺陷 | 数量与 ID 列表 | P0 = 0；P1 = 0（仅登记豁免的非阻断 P2/P3 可遗留） |
| 核心协议逐文件覆盖率 | 按文件列出行覆盖与未覆盖分支（不能只报总均值） | 协议核心 ≥80%，安全/重试/换链分支全覆盖 |
| 安全扫描 | 明文存储检查、日志脱敏、二进制 strings、npm/cargo audit | 真实 token/密码 0 命中；高危依赖清零或逐条正式裁决 |
| 自启项与残留进程 | Run / Startup / 计划任务 diff、退出后进程表 | 全部 0 新增；退出后 0 残留进程 |
| 1GB 基准文件 | 最终存在性、fileId、size | 未删除且与原值一致 |
| 测试清理清单 | `139pannext-e2e-<ts>-` 每项移入回收站结果 | 残留未清理 0；若有残留显式列出位置 |
| 四项已知边界 | 已实测 / 仅 mock / 未检查 状态与披露原文 | 100% 如实披露，绝不写成“全量线上实测通过” |
| 前端未中途确认披露 | 按 DECISIONS.md D08 | 如实写明「前端未做中途确认（按你的要求跳过）」 |

裁决签字条件：QA 不修改业务实现；所有阻断缺陷回传主理人安排开发修复后重跑完整基线（不是只重跑单条用例）；`v0.1.0` tag 与推送必须在上述门禁全部达成后才执行（对齐 DECISIONS.md D03）。任何未执行项统一标「未检查」并写明原因（如缺有效 cloudID、缺外链 link_id、无干净 Windows 沙箱等），不得用截图数量或单条手测替代覆盖声明。
