# F07 多账号管理与切换

本文说明 139PanNext 多账号能力的真实行为、存储布局、安全边界与已知限制。实现以 Rust 后端 `src-tauri/src/accounts.rs`、`src-tauri/src/state.rs` 与前端 `src/components/topbar/AccountMenu.vue`、`src/stores/auth.ts` 为准。

## 1. 能做什么

- **保存多个账号**：每个账号独立保存授权、mail cookies、`user_domain_id`、脱敏后的 account 标识，以及域上下文覆盖（`domain_type` / `cloud_id` / `link_id` / `client_type` / `provider_root`）。所有登录入口（内嵌扫码、外部浏览器登录、授权码导入、旧版配置导入、密码登录、mail cookie 登录）成功后都由 `AppState::install_client` 落入同一账号库；旧单账号 `credential.bin` 在启动时自动迁移。
- **查看**：顶栏账号按钮打开账号菜单，列出已保存账号的脱敏标识（手机号 `138****8000`、邮箱 `ab***@example.com` 等）、是否含 mail cookies、当前标记。菜单只显示脱敏文本，不含任何授权或 cookie。
- **切换**：点击非当前账号的“切换”，后端从该账号自己的 DPAPI 密文重新构建全新客户端并切换全部引用。
- **添加**：菜单里“添加其他账号”只打开现有的官方登录对话框（原有扫码/外部浏览器/授权码等流程），不伪造扫码或密码登录。
- **移除**：菜单内点“移除”后出现二次确认面板；确认只删除该账号在本机的 DPAPI 密文凭据和索引条目，不触碰云端数据。
- **退出当前账号**：仍走“退出登录”，语义变为“退出当前账号并仅移除它的本机凭据”，其他已保存账号保留。

## 2. 凭据存储布局

```text
%APPDATA%\139PanNext\
  credential.bin              # 旧版单账号密文；首次启动成功迁移后删除
  accounts\
    index.json                # 非敏感索引：current、各账号 key/脱敏号/状态/时间戳
    acct_<16位十六进制>.bin    # 每个账号一个 DPAPI 加密的 JSON（授权、cookies、域覆盖）
    .lock                     # 跨进程互斥锁文件
```

- **稳定 account_key**：`acct_` + `SHA-256(规范化账号标识)` 的前 16 位十六进制。规范化 = 去首尾空白 + 全部小写；纯手机号/邮箱得到同一个 key，不暴露完整手机号或邮箱。`account` 为空时从 authorization 解析账号（`auth_account`）。所有入口写入的 `account_key` 都只允许 `acct_` + 16 位小写十六进制，其他形式（含路径分隔符、`..`）一律拒绝，避免路径穿越。
- **加密**：账号文件与旧版 `credential.bin` 一样使用 Windows DPAPI（`CryptProtectData` / `CryptUnprotectData`，固定 entropy），磁盘上只有密文；`index.json` 只含 key、脱敏标识、布尔值和时间戳。日志不打印授权或 cookie。
- **原子写与并发**：每个文件写唯一临时文件后重命名；账号库操作由进程内全局线程锁 + 跨进程锁文件 `.lock`（等待上限 5 秒，超时返回 `ERR_ACCOUNT_BUSY`，超过 15 秒的陈旧锁会被清理）串行化。索引损坏时备份为 `index.json.corrupt.*` 并按现存 `.bin` 文件重建；不再存在对应密文的索引项会被丢弃。
- **启动顺序**：`AppState::init` 先读取 settings 得到域覆盖提示，调用 `migrate_legacy_credential`：解密旧 `credential.bin`，若含授权则加密写入 `accounts/<key>.bin` 并把索引 current 指向它，确认落盘后才删除旧文件；随后按索引 current 装载该账号的密文与覆盖，构建 `CmccClient`。迁移失败返回 `ERR_ACCOUNT_MIGRATE`，不会在未落盘前删除旧文件。旧文件既无授权又无任何账号时保持原样，不迁移。
- 兼容导出/导入：旧版配置导入仍经 `import_legacy_config` → `install_client` 写入当前账号库，不写回旧单账号文件。

## 3. 切换时机与重置范围

`switch_account(account_key)` 在成功前依次检查：登录流程进行中 → `ERR_ACCOUNT_LOGIN_BUSY`；账号不存在 → `ERR_ACCOUNT_NOT_FOUND`；目标无授权 → `ERR_ACCOUNT_EMPTY`；已是当前账号且在线则幂等返回；存在未完成任务 → `ERR_ACCOUNT_TASKS_ACTIVE`（见第 4 节）。通过后从密文装配全新 `SessionData`，构造新 `CmccClient`（清空目录缓存 `dir_cache`、额度缓存 `quota_cache`、个人/家庭/群组 hosts、分享会话），并把路由缓存 `route_url`、`quota_url` 复位为默认常量，再替换 `AppState.client`、上传管理器、aria2 管理器的云端客户端及登录管理器 base client，同时更新两处 `account_key`，最后持久化索引 current 与 settings 的账号级域覆盖。切换后前端 `registerAccountViewSync` 注册的回调会重置并重新加载文件列表、回收站、搜索、预览、收藏与菜单等账号相关视图，并重新拉取额度。

## 4. 队列安全边界（保守策略，未做按账号队列隔离）

本项目**没有**实现按账号隔离上传/下载队列。为防止 A 账号的任务被 B 账号凭据继续发送，采取“存在未完成任务则拒绝切换/添加其他账号/移除当前账号”的策略：

- **会阻止切换的上传任务**：所有状态不是 `Completed` 的记录，即 `Queued`、`Running`、`Paused`、`Failed`、`Canceled`。失败/取消记录仍可能被“重试”复用，所以必须由用户先重试完成、取消并移除记录或清空记录。
- **会阻止切换的下载任务**：内存中状态为 `Active`、`Waiting`、`Paused` 的任务（已暂停也阻止）。`Complete`、`Error`、`Removed` 不阻止。
- **拒绝时的错误**：`ERR_ACCOUNT_TASKS_ACTIVE:无法切换账号：当前仍有 N 个未完成的上传任务（含已暂停/失败/取消待清理）、M 个未完成的下载任务（含已暂停）。为避免把该账号的任务用另一个账号的凭据继续，请先在传输列表中等待任务完成，或取消并移除任务、清空已完成/失败记录后再试。` 动作文案对应“切换账号 / 移除当前账号 / 移除当前账号”等，前端直接展示该信息。
- **登录/添加其他账号**：`install_client` 对已有其他账号且需要切换时同样调用该检查，存在未完成任务时拒绝并保留原客户端。
- **任务记录带 `account_key`**：持久化的上传记录 `PersistedUpload`、下载记录 `PersistedDownload` 与 `DownloadMeta` 均新增 `account_key` 字段（`#[serde(default)]`，旧队列文件反序列化为空串），入队/恢复时写入当前账号 key。下载失败重试或恢复若发现记录所属 `account_key` 与当前账号不一致，返回 `ERR_ACCOUNT_MISMATCH`（该下载任务属于另一个已保存账号，不能在当前账号下继续；请先切换到原账号），不跨账号续传。UI 并不按账号过滤历史任务列表；切换前要求清理到没有待处理任务，因此异账号遗留记录通常只在旧数据或跨进程场景出现。

### 已知限制（请如实看待）

1. **仅进程内强制**：冲突检查读取的是当前进程的 `UploadManager` / `Aria2Manager` 内存任务。桌面 App 的切换受完整保护；但另一个长驻进程（如 MCP 服务）中正在进行的任务不在本进程视野内，无法被本进程拒绝。跨进程只靠 `account_key` 标记、索引 current 与 `.lock` 做尽力而为的一致性，不构成强隔离。
2. **CLI / MCP 默认使用当前账号**：CLI 每次为新进程，启动时按索引 current 装载账号，因此跟随在桌面 App 中切换后的当前账号；长驻 MCP 进程只在启动时装载一次，不会自动热切换到别的进程后来修改的 current，需要重启或重新登录才生效。本次未给 46 个 AI 能力新增 `--account` 参数，能力名称保持不变。
3. **没有按账号分队列**：切换前必须让队列处于“无未完成项”状态；已完成的上传历史与已完成的下载历史保留在本地队列文件中，不参与校验。
4. **移除当前账号的回退**：删除前选取其他账号中最近使用/更新的、可解密且仍有授权的一个，删除当前账号后自动切换过去；没有可用回退账号则进入未登录态并清空全部内存缓存。删除其他账号不影响当前会话。

## 5. 命令与 IPC

Rust（`src-tauri/src/commands/session.rs`，已在 `lib.rs` 注册）：

| 命令 | 参数 | 返回 |
|---|---|---|
| `list_accounts` | 无 | `AccountSummary[]`（`accountKey`、`accountMasked`、`isCurrent`、`hasMailCookies`、`updatedAtMs`、`lastUsedAtMs`） |
| `switch_account` | `accountKey` | 切换后的 `AppStatus` |
| `remove_account` | `accountKey` | 移除后的 `AppStatus` |

`AppStatus` 新增 `accounts` 与 `currentAccountKey`（序列化驼峰）。`get_status`、`switch_account`、`remove_account` 返回值都带最新账号列表；前端 `authApi.listAccounts / switchAccount / removeAccount` 与 `useAuthStore` 的 `switchAccount(key)`、`removeAccount(key)`、`accounts`、`currentAccountKey` 封装了这些调用与错误展示。

AI 侧：`refresh_session` 只把轮换后的授权写回当前账号自己的密文凭据（`persist_client_to_current_account`），不会写回旧单账号文件；`login_with_authorization` 保存/切入凭据对应账号并受登录中与未完成任务检查约束；`logout` 只退出并移除当前账号，其他已保存账号保留。能力总数与名称不变（46 项）。

## 6. 测试覆盖

- Rust 集成测试 `src-tauri/tests/f07_multi_account_test.rs`（11 项）：多文件 DPAPI 存取与脱敏、key 规范化/拒绝非法 key、旧 `credential.bin` 迁移并删除旧文件、并发保存、切换清空目录/额度/路由/分享等缓存并装载目标域上下文、活动及暂停任务拒绝切换且客户端保持不变、移除非当前/当前账号回退/最后账号进入未登录、`logout` 仅移除当前、异账号下载记录拒绝续传。
- Rust 单元测试在 `accounts.rs`（key、索引损坏重建、锁超时等）与既有队列持久化测试（`account_key` 兼容旧文件）。
- 前端：`src/stores/authAccounts.spec.ts`、`src/components/topbar/AccountList.spec.ts`、`src/utils/accountScoped.spec.ts` 及既有 `authTransfers.spec.ts`，覆盖切换成功刷新状态、活动任务报错保留原状态、忙碌防重复点击、移除回退、移除最后账号、退出保留其他账号的回调、脱敏列表与当前标记、忙碌禁用、重置视图。

## 7. 尚未在真机验证的部分

- 没有使用两个真实云盘账号完成“登录 A → 添加 B → 往返切换 → 真实上传/下载任务跨越切换”的端到端真机验证；自动化测试使用临时数据目录与合成授权/会话数据。真实官方登录流程本身保持原实现未改动。
- 未在真实桌面窗口内人工点击验证账号菜单外观；前端通过 Vitest（逻辑/SSR 渲染/源码契约）与 `vue-tsc`、`vite build` 验证，后端通过 Rust 编译、单元与集成测试验证。
- 跨进程运行时的一致性（桌面 App 与 MCP/CLI 同时活动）仅为尽力而为，未经多进程压力测试。
