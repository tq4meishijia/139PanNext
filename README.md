# 139PanNext

中国移动云盘（139 云盘）Windows 桌面客户端重写版：**Tauri 2 + 全 Rust 协议核心 + Vue 3 现代桌面 UI**，运行时彻底去除 Python（Python 仅用于协议测试向量生成与 Playwright E2E 测试脚本）；同时提供无头 CLI 与 MCP Server，供 AI 助手编排 49 项核心能力。

> 版本：`0.2.1`（内部四位记法 `0.2.1.0`）。`v0.1.0` tag 指向 `742834a`（桌面版 v0.1.0 验收基线）；`v0.2.0` tag 指向 `5f33284`（AI 原生 CLI/MCP/Skill 基线，保持不动）；当前 `v0.2.1` 在该基线上合入了可行性评估 A/B 级的 15 项功能（回收站、队列持久化、打包下载、系统通知、全局搜索、分享管理、多账号、自动更新、应用内预览、本机收藏标签、跨进程队列、悬浮窗、多标签、防休眠、缩略图缓存与剪贴板截图上传），实现范围、验证结果与限制见[功能实现交付报告](docs/功能实现交付报告.md)与 [GitHub Release](https://github.com/tq4meishijia/139PanNext/releases/tag/v0.2.1)。

## 核心特性

- **完整云盘工作台**：五个存储域（personal_new / personal / family / group / share）浏览、新建文件夹、重命名、移动/复制、批量移入回收站、获取临时直链、分享链接读取
- **五种登录入口**：内嵌 WebView2 窗口登录（推荐）、外部浏览器 CDP 兜底、Authorization 导入、账号密码（含短信风控）、邮箱 Cookie 快登；另支持旧版 `~/.cmcc139.json` 只读一键导入
- **多账号管理与切换（F07）**：每个账号独立的 DPAPI 密文凭据与域上下文覆盖（授权、mail cookies、user_domain_id、domain/cloud_id 等），旧单账号 `credential.bin` 启动时自动迁移；顶栏账号菜单列出脱敏账号、当前标记、切换、添加其他账号（仍走官方登录流程）与二次确认移除；退出登录只移除当前账号，其他已保存账号保留。切换会重建客户端并清空目录/额度/路由/分享缓存；为避免串号，存在未完成上传（含暂停/失败/取消待清理）或未完成下载（含已暂停）时拒绝切换并给出可操作错误。详见 [`docs/MULTI_ACCOUNT.md`](docs/MULTI_ACCOUNT.md)
- **回收站（F01）**：仅 `personal_new` 域支持回收站列表、还原、彻底删除与清空；后端同步等待服务端异步任务并返回批次结果，永久删除与清空需二次确认。AI 侧新增 `recycle_*` 能力。
- **传输队列持久化与恢复（F02）**：上传/下载任务、进度与历史写入应用数据目录的 `transfer_queue.json`（原子替换、跨进程锁、损坏备份重建）；重启后中断的上传重新排队，未完成下载按持久化元数据重新交给 aria2 续传，已完成历史保留。详见 [`docs/QUEUE_PERSISTENCE.md`](docs/QUEUE_PERSISTENCE.md)
- **文件夹打包下载（F03）**：向官方 `archiveFiles` 申请服务端 ZIP 打包，异步任务轮询（1 秒间隔、总超时 300 秒）拿到直链后进入 aria2 下载队列；下载页显示打包进度，失败可按来源信息重新申请。接口字段来自官方前端静态代码，未在发布包中做真实大目录验收。
- **传输通知与任务栏进度（F04）**：上传/下载进入完成或失败终态时发送系统通知，同一批终态合并、限制频率，通知只含文件名与结果，权限被拒不影响传输；任务栏进度同时反映上传与下载活动。
- **全盘关键词搜索（F05）**：调用服务端搜索接口跨目录分页检索并展示路径；类型筛选只过滤当前页，未宣称支持时间/大小筛选或文件内容检索。
- **我的分享管理（F06）**：支持创建分享（`personal_new`、1–50 项、永久/7 天/1 天、自动或无提取码）、列出我发出/收到的分享、取消分享（1–50 条，逐项汇总部分失败）；不包含他人分享转存。链接与提取码属于敏感信息，不写入日志。
- **自动更新（F08）**：设置中手动检查更新，仅接受 HTTPS 更新清单与 Minisign 签名校验，支持下载、安装与重启。当前仓库故意留空公钥与更新地址，界面显示“更新服务未配置”，后端返回 `ERR_UPDATE_NOT_CONFIGURED`；上线前需按 [`docs/release/AUTO_UPDATER.md`](docs/release/AUTO_UPDATER.md) 配置密钥、清单与发布流程。
- **应用内预览（F11）**：图片、音频、视频、PDF 走受信任域名的临时直链预览，文本/代码最多读取 512 KB；校验地址白名单与大小上限（图片 64 MB、PDF 256 MB、媒体 2 GB），Office 等类型只提示暂不支持并提供下载入口。
- **本机收藏与标签（F13）**：星标、收藏、标签的新增/编辑/删除/筛选，保存在本机 `favorites.json`（按账号与域隔离、原子写入、损坏备份），不写云端、不跨设备同步；云端返回的星标/标签仅只读展示。模块边界见 `src-tauri/src/features/favorites_store.rs` 头部说明。
- **桌面悬浮窗（F18）**：独立小窗汇总传输任务进度与状态，可在主界面开关；使用受限的独立窗口权限，关闭悬浮窗不影响主窗口最小化到托盘。
- **多标签与跨窗口拖拽（F20）**：每个窗口维护独立标签工作区，可新建、切换、重排标签；支持把文件拖到同一应用的另一窗口完成内部操作，跨窗口拖拽使用应用内协调，不是系统文件管理器集成。
- **传输防休眠（F21）**：开启开关且有活动上传或下载时调用 Windows `SetThreadExecutionState` 阻止空闲睡眠/休眠，不要求屏幕常亮、不改电源计划或注册表；全部暂停/完成/取消后恢复。
- **缩略图缓存与剪贴板截图上传（F22）**：图片缩略图落盘缓存（默认上限 256 MB、TTL 30 天、命中刷新 LRU、原子写入、魔数校验、同键并发去重）；可读取剪贴板图片，校验为有效 PNG 且不超过 32 MB 后以自动命名写入应用临时目录并进入统一上传队列。模块细节见 `src-tauri/src/features/thumbnail_cache.rs` 与 `src-tauri/src/features/clipboard_upload.rs`。
- **内建下载引擎**：官方 aria2 1.37.0 sidecar，独立「下载管理」页（名称/进度/速度/状态/大小，云盘文件与手动 URL 添加、暂停/恢复/移除/失败换链重试），移除任务永不删除本地文件
- **传输设置热生效**：下载并发（1–32）与上传并发（1–16）分开设置、立即生效并持久化；默认下载目录支持查看、修改、写探针与剩余空间校验
- **凭据安全**：Windows DPAPI 加密落盘；密码与短信验证码仅驻内存；旧版明文配置只读不覆盖
- **AI 原生入口**：`pannext-cli` 与 `pannext-mcp` 共用同一套 49 项能力目录，与桌面 App 共享 DPAPI 凭据与设置；配套 `skills/pannext/SKILL.md`。F16 在 Windows 上通过仅当前用户可访问的本机命名管道把 23 项任务/传输设置操作附着到运行中的 GUI 单一队列（其余能力不转发，见 [`docs/AI_NATIVE.md`](docs/AI_NATIVE.md) 第 7 节）

## 技术栈

- 桌面壳与原生能力：Tauri 2.13（系统 WebView2、托盘最小化、关闭拦截最小化、拖拽上传事件、任务栏进度），NSIS 当前用户安装器（不写开机自启、不写 Run 注册表）
- 协议核心：纯 Rust（`reqwest` + `tokio` + `native-tls`，`aes`/`md5`/`sha1`/`sha2`/`rsa`），统一 `ERR_<CODE>:<中文消息>` 错误前缀；48 个业务命令 + `app_version` 共 49 个 Tauri 命令
- 内建下载引擎：官方 aria2 1.37.0 作为 Tauri `externalBin` sidecar 随包分发（`scripts/ensure-aria2.mjs` 校验官方双 SHA256）；仅监听 `127.0.0.1` 随机端口 + 随机 `rpc-secret`；通过 Windows Job Object（`KILL_ON_JOB_CLOSE`）保证宿主退出/强杀时自动回收子进程
- 前端：Vue 3.5 + Vite 8 + TypeScript 5.9 + Vitest，本地打包无 CDN，图标使用 `@lucide/vue`，无 emoji 功能图标、无 `v-html`
- 无头入口：Rust 双二进制（`pannext-cli` / `pannext-mcp`），零新增第三方依赖，MCP 2024-11-05 over stdio

## 环境要求与安装

### 环境要求

| 项 | 要求 |
|---|---|
| 操作系统 | Windows 10/11 x64（依赖 WebView2 Runtime 与 Windows DPAPI） |
| Rust | `stable-x86_64-pc-windows-msvc`（`rust-version = 1.85`） |
| MSVC 工具链 | Visual Studio C++ Build Tools 2022 + Windows SDK；无 VS 的纯用户态方案见[构建与测试](#构建与测试) |
| Node.js | 22.x（前端构建与 Tauri CLI） |
| Python | 3.x，仅用于协议向量脚本；E2E 另需 `pip install playwright`（复用系统 WebView2，无需下载 Chromium） |
| 网络 | 首次构建需下载 npm/cargo 依赖与官方 aria2 1.37.0（由 `ensure-aria2.mjs` 双 SHA256 校验） |

### 安装

```bash
npm ci
npm run ensure-aria2        # 校验/恢复 src-tauri/binaries/aria2c-x86_64-pc-windows-msvc.exe
npm run tauri build         # 产出绿色主程序与 NSIS 安装包
```

安装包以当前用户模式安装，快捷方式位于开始菜单 `139PanNext`。绿色分发需把 `pannext.exe` 与 `aria2c.exe` 放在同一目录。

## 配置说明

应用数据在 `%APPDATA%\139PanNext\`（可用环境变量 `PANNEXT_DATA_DIR` 或 CLI `--data-dir` 覆盖，便于隔离测试）：

| 文件 | 内容 | 说明 |
|---|---|---|
| `settings.json` | 存储域、客户端类型、上传/下载并发、默认下载目录、限速、上次账号 | 由应用原子写入；`set_transfer_settings` 支持部分字段更新 |
| `accounts/<account_key>.bin` | 每个已保存账号独立的 DPAPI 密文（Authorization / Cookie / user_domain_id / 账号 / 域覆盖） | 仅当前 Windows 用户可解密；`account_key` 为规范化账号标识的 SHA-256 前 16 位十六进制 |
| `accounts/index.json`、`accounts/.lock` | 非敏感账号索引（当前账号、脱敏号、时间戳）与跨进程锁文件 | 索引损坏时由现存密文文件重建 |
| `credential.bin` | 旧版单账号 DPAPI 密文 | 首次启动成功迁移到 `accounts/` 后删除；迁移完成前不删除旧文件 |
| `~/.cmcc139.json` | 旧版 Python 客户端明文配置 | 仅在用户主动点击「导入旧版配置」时读取 |

MCP 客户端接入示例（把 `<项目路径>` 替换为实际绝对路径）：

```json
{
  "mcpServers": {
    "139pannext": {
      "command": "<项目路径>/src-tauri/target/release/pannext-mcp.exe",
      "args": ["--stdio"],
      "env": { "PANNEXT_DATA_DIR": "<可选：自定义数据目录>" }
    }
  }
}
```

## 快速上手

1. 按[环境要求与安装](#环境要求与安装)安装依赖并构建，或运行 NSIS 安装包。
2. 启动桌面程序：`npm run tauri dev`（开发态）或运行 `src-tauri/target/release/pannext.exe`。
3. 在登录弹窗选择「内嵌窗口登录（推荐）」；已有旧版配置时可直接「导入旧版配置」一键完成登录。
4. 登录后即可浏览云盘、上传/下载文件；下载目录可在「下载与传输设置」中修改并校验。

## 常用命令

在项目根目录执行（Git Bash / PowerShell / cmd 通用）：

| 命令 | 用途 |
|---|---|
| `npm ci` | 安装前端与 Tauri CLI 依赖 |
| `npm run dev` | 仅启动 Vite 前端开发服务器 |
| `npm run tauri dev` | 启动 Tauri 桌面开发窗口 |
| `npm run test` | 前端 Vitest 单元测试（48 项） |
| `npm run build` | `ensure-aria2` 校验 + `vue-tsc` 类型检查 + `vite build` |
| `npm run tauri build` | 构建 Release 主程序与 NSIS 安装包 |
| `cd src-tauri && cargo test --all-targets` | Rust 单元/集成测试（当前 19 个测试目标、418 项用例） |
| `python scripts/test_ai_native.py` | CLI/MCP/Skill 全量回归（209 项，需先 `cargo build --bins`） |
| `python scripts/verify_vectors.py` | 218 条协议向量结构自检 |
| `source scripts/rust-env-xwin.sh` | 无 Visual Studio 时加载本机免 VS 编译环境变量（Git Bash） |

## 使用示例

### 桌面 GUI

- **下载云盘文件**：进入「下载管理」→ 添加云盘文件（或手动 URL）→ 选择保存目录 → 暂停/恢复/重试。
- **上传本地文件**：拖拽文件到主窗口，或点击上传按钮选择本地文件；在「上传任务」页查看进度并控制暂停/恢复/取消。
- **调整并发**：打开「下载与传输设置」，分别设置下载/上传并发与限速，保存后立即生效。

### CLI

```bash
src-tauri/target/release/pannext-cli.exe --help
src-tauri/target/release/pannext-cli.exe ops --compact
src-tauri/target/release/pannext-cli.exe get_status --compact
src-tauri/target/release/pannext-cli.exe list_dir --path / --compact
src-tauri/target/release/pannext-cli.exe add_url_downloads --urls https://example.com/a.zip
src-tauri/target/release/pannext-cli.exe enqueue_upload --localPaths D:\report.docx --remoteDir /docs --wait true
```

> Windows Git Bash 会把独立参数 `/` 改写成 Git 安装目录，传云盘根路径时请写 `MSYS_NO_PATHCONV=1 ... list_dir --path /`，或使用 PowerShell / cmd。

### MCP 与 Skill

MCP 客户端按[配置说明](#配置说明)接入后，先调用 `tools/list` 获取 49 个工具与参数 Schema，再按意图调用 `tools/call`；结果的 `_meta.mode` 标明当前是附着到 GUI 的 `attached` 还是独立进程的 `local`。Skill 见 [`skills/pannext/SKILL.md`](skills/pannext/SKILL.md)，完整参数、退出码、错误映射与 F16 附着边界见 [`docs/AI_NATIVE.md`](docs/AI_NATIVE.md)。

## 目录结构

```text
139PanNext/
├── package.json                 # 前端依赖与脚本（build = ensure-aria2 + vue-tsc + vite build）
├── vite.config.ts               # Vite + Vue + Vitest 配置
├── DESIGN.md                    # 桌面 UI 契约（含 118 个固定 data-testid）
├── DECISIONS.md                 # 架构与安全决策台账（D01–D12）
├── PROJECT_STATE.md             # 阶段进度与验收状态
├── README.md                    # 项目说明与使用指南
├── docs/
│   ├── SPEC.md                  # Rust 协议与后端实现规范
│   ├── IPC_CONTRACT.md          # 冻结 IPC 契约（§3 48 个业务命令 + 事件 + 权限）
│   ├── AI_NATIVE.md             # CLI / MCP / Skill 完整接入说明
│   ├── QA_PLAN.md               # 分层测试矩阵与验收口径
│   └── handoff.md               # 交接单与验收证据索引
├── scripts/
│   ├── ensure-aria2.mjs         # 官方 aria2 1.37.0 下载与双 SHA256 校验
│   ├── gen_vectors.py           # 从旧版 Python 金标准生成协议测试向量
│   ├── verify_vectors.py        # 协议向量结构与 Rust 输出对拍
│   ├── rust-env-xwin.sh         # 本机免 VS 编译环境变量脚本
│   └── test_ai_native.py        # AI 原生能力全量回归（209 项）
├── src/                         # Vue 3 桌面 UI
│   ├── api/                     # 全部 Tauri invoke 封装（49 命令）
│   ├── stores/                  # 基于 reactive/ref 的模块级状态单例 + *.spec.ts
│   ├── views/                   # 文件页等主视图
│   ├── components/              # 顶部栏、侧栏、文件表格、登录弹窗、下载/上传/设置组件
│   ├── styles/                  # 设计 Token 与基础样式
│   ├── types/                   # 前端 TypeScript 类型
│   └── utils/                   # 纯函数工具与 *.spec.ts
├── src-tauri/
│   ├── Cargo.toml               # Rust 依赖、3 个 bin 与 release 配置（lto, codegen-units=1）
│   ├── tauri.conf.json          # 窗口/CSP/NSIS currentUser/externalBin 配置
│   ├── capabilities/            # 仅 main 本地窗口授予能力；远程 login 窗口显式隔离
│   ├── binaries/                # aria2c sidecar（由 ensure-aria2.mjs 拉取校验，gitignore）
│   ├── examples/vector_runner.rs# 218 条协议向量的 Rust 对拍执行器
│   ├── tests/                   # cargo 集成测试（协议 mock / DPAPI / 真实 aria2 / AI 原生）
│   └── src/
│       ├── lib.rs               # 插件、49 命令注册、托盘、事件与优雅退出回收
│       ├── main.rs              # Tauri 桌面入口
│       ├── ai/                  # AI 原生无头能力层（49 项能力目录、参数校验、CLI/MCP 共用）
│       ├── queue_ipc.rs         # F16 队列 IPC：本机命名管道、协议校验/脱敏、附着探测与模式
│       ├── bin/                 # pannext-cli.rs、pannext-mcp.rs 无头入口
│       ├── state.rs             # AppState 装配与后台会话维护
│       ├── protocol/            # 签名/加解密/登录提取/HTTP 客户端/认证流程
│       ├── commands/            # session / files / transfer / download / native 命令实现
│       ├── aria2/               # aria2 子进程、JSON-RPC、快照轮询、错误映射
│       ├── transfer/            # 上传队列（动态并发槽位、分片断点、403 换链单次重试）
│       ├── login/               # 内嵌 WebView2 登录窗 + 外部浏览器 CDP 兜底登录
│       ├── credential.rs        # DPAPI 加解密与旧配置只读导入
│       ├── settings.rs          # 设置持久化与越界夹取
│       └── path_utils.rs        # 下载目录写探针校验与文件名清洗
├── tests/
│   ├── vectors/                 # 218 条协议测试向量 JSON
│   └── e2e/                     # Playwright over CDP 真实 WebView2 窗口 E2E 与本地 HTTP 服务
└── skills/pannext/SKILL.md      # AI Skill（触发条件、工作流、工具选择与示例）
```

## 构建与测试

### 常规环境（已安装 Visual Studio C++ Build Tools 或 Build Tools for Visual Studio 2022）

```bash
npm ci
npm run test                 # 前端 vitest 单元测试
npm run build                # ensure-aria2 SHA256 校验 + vue-tsc 类型检查 + vite 生产构建
npm run tauri dev            # 开发态启动桌面窗口

# Rust 单元/集成测试（当前 19 个测试目标、418 项用例）
cd src-tauri && cargo test --all-targets && cd ..

# 协议向量对拍（生成 target/vector_results.json 后与 Python 参考实现逐条比对）
cd src-tauri && cargo run --example vector_runner -- --out ../target/vector_results.json && cd ..
python scripts/verify_vectors.py --rust-output target/vector_results.json

# 产出 Release 可执行文件与 NSIS 安装包
npm run tauri build
```

产物位置：
- Release 主程序：`src-tauri/target/release/pannext.exe`（同目录 Tauri 会自动放置 `aria2c.exe`，绿色分发需两个文件放在一起）
- NSIS 当前用户安装包：`src-tauri/target/release/bundle/nsis/139PanNext_0.2.1_x64-setup.exe`

### GitHub Release 自动发布

工作流：[`.github/workflows/release.yml`](.github/workflows/release.yml)。向 `origin` 推送符合 SemVer 的版本 tag 后，在 `windows-latest` 上自动执行前端/Rust 单元测试、`npm run tauri build`，并创建或更新对应 GitHub Release，上传 NSIS 安装包、CLI/MCP 可执行文件与 `SHA256SUMS.txt`。

```bash
# 发版前先确保版本号已在 package.json / package-lock.json / Cargo.toml / Cargo.lock / tauri.conf.json 同步
git tag -a v0.2.1 -m "139PanNext v0.2.1"
git push origin v0.2.1

# 重跑已有 tag（不移动 tag）
gh workflow run release.yml --ref main -f tag=v0.2.1
```

工作流只使用 GitHub 自动提供的 `GITHUB_TOKEN`（默认只读，仅发布 job 临时申请 `contents: write`），不读取任何签名私钥；它产出的是未做 Authenticode 代码签名的安装包，也不会自动启用应用内更新服务。

### 本机无 Visual Studio 时的纯用户态编译环境（已验证）

本仓库开发机未安装 VS，使用 `xwin` 展开的 CRT/SDK + `rust-lld` + LLVM `clang`/`llvm-lib` + SDK `rc.exe`。环境变量脚本已归档在 `scripts/rust-env-xwin.sh`（依赖 `/c/xwin-sdk`、`/c/tmp/llvm-toolchain` 与 `/c/tmp/ms-sdk-bin`，其中路径为开发机路径，换机需按[待补充项](#待补充项)调整）：

```bash
source scripts/rust-env-xwin.sh
npx tauri build --debug --no-bundle    # 快速验证可执行文件：src-tauri/target/debug/pannext.exe
npm run tauri build                    # Release + NSIS 安装包
```

### AI 原生能力回归

```bash
cd src-tauri && cargo build --bins && cd ..
python scripts/test_ai_native.py --report target/ai_native_report.json
```

脚本使用纯 Python 标准库与本地 HTTP 夹具，覆盖 49 项 CLI 能力、退出码矩阵、真实下载端到端、MCP 协议帧与工具调用、下载生命周期及 Skill 一致性，共 209 项断言。

### 真实窗口 E2E（Playwright over CDP）

脚本：`tests/e2e/run_e2e.py`（需先 `pip install playwright`，复用系统 WebView2，无需下载 Chromium）。

```bash
# 1) 纯离线自检（不启动窗口、不连云盘）：步骤表 + 本地 HTTP 200/206/416/并发
python tests/e2e/run_e2e.py --self-check

# 2) 完整真实窗口 E2E（A01–A09b + CLEAN）
#    - 自动给 debug 窗口注入 WebView2 远程调试端口（debug 专属；release 编译期剥离）
#    - 通过真实 UI 导入 ~/.cmcc139.json 登录；仅操作自建 /139pannext-e2e-<runid> 云目录
#    - /test/test-1gb.bin 只读取链下载；结束强制 CLEAN、关闭自有窗口并核验 aria2 无残留与旧配置未改
python tests/e2e/run_e2e.py \
  --exe "src-tauri/target/debug/pannext.exe" \
  --evidence-dir "evidence/e2e-run"
# 加 --skip-destructive 可跳过云端写入/上传与 A07 进程强杀（标记 operator skip）
# 加 --strict-no-skip 要求零跳过（交付/CI 复核）；任何 0 步或无实际通过步骤（pass==0）均返回非 0
```

## AI 原生用法（CLI / MCP / Skill）

桌面 GUI 的界面与命令契约保持原样，同时提供无头入口，让 AI 助手用自然语言编排 49 项核心能力（与桌面 App 共享 DPAPI 凭据与设置）。Windows 上若同一数据目录的桌面 GUI 正在运行，CLI/MCP 启动时会附着到 GUI 的单一任务队列；否则保持本进程独立执行：

```bash
cd src-tauri && cargo build --release --bin pannext-cli --bin pannext-mcp && cd ..

src-tauri/target/release/pannext-cli.exe --help                 # 用法与退出码
src-tauri/target/release/pannext-cli.exe ops --compact          # 49 项能力及 JSON Schema（机器可读）
src-tauri/target/release/pannext-cli.exe get_status --compact   # 本地模式示例（JSON 信封含 mode），0=成功
```

MCP 客户端接入（stdio / MCP 2024-11-05，配置同[配置说明](#配置说明)）：

```json
{
  "mcpServers": {
    "139pannext": {
      "command": "<项目路径>/src-tauri/target/release/pannext-mcp.exe",
      "args": ["--stdio"]
    }
  }
}
```

Skill 见 [`skills/pannext/SKILL.md`](skills/pannext/SKILL.md)（复制到 `%USERPROFILE%\.workbuddy\skills\pannext` 即可自动触发）；完整参数、退出码、错误映射与示例见 [`docs/AI_NATIVE.md`](docs/AI_NATIVE.md)。

## 安全与边界说明

- 仅用于访问使用者本人的中国移动云盘账号，直接连接中国移动官方接口；不做中间人代理、不装自签证书。
- 远程登录窗口（`label = "login"`）**不在** `src-tauri/capabilities/default.json` 授权窗口列表中，无法调用主窗口 IPC 或 Tauri 插件。
- 仅 `debug_assertions` 构建且进程设置了 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 时才合并调试参数并为当次进程分配独立 WebView2 `data_directory`；Release 二进制编译期不含此逻辑。
- 旧版 Python 客户端位于同级 `cmcc139/` 目录，保持不动；`~/.cmcc139.json` 只读导入、绝不覆盖，可随时回退。
- **绝不写入开机自启**：不装 autostart 插件、不写 Run 注册表、不放 Startup 文件夹、不建计划任务；「关闭最小化到托盘」仅在手动运行期间生效，托盘「退出」会主动关闭 aria2 并退出进程。
- **任务队列单一所有者（F16）**：Windows 下桌面 GUI 运行时，同一数据目录的 CLI/MCP 经本机命名管道（仅当前用户 DACL）附着，只转发 23 项既有 transfer/download 能力；附着方不创建队列写者、上传调度或 aria2。GUI 端点明确不存在时才走 `local` 独立进程模式；端点不确定、超时或断开时明确报错，绝不静默启动第二套引擎。模式在 CLI 调用 / MCP 进程启动时固定；非 Windows 未实现 Unix socket，仅本地独立执行。其余 26 项能力（包括 `get_status`）不在附着转发清单内，GUI 在线时会返回 `ERR_IPC_UNSUPPORTED`，不能在附着进程执行也不能通过 IPC 传凭据。完整协议、限制与测试见 [`docs/AI_NATIVE.md`](docs/AI_NATIVE.md) 第 7 节。
- CLI/MCP 与桌面 App 共享凭据与设置，但上传/下载任务队列在各自进程内，不跨进程同步；CLI 一次性进程默认同步等待下载完成。
- 多账号边界：不做按账号队列隔离，采用“存在未完成上传/下载则拒绝切换/移除当前账号”的保守策略（仅在各自进程内强制）；CLI/MCP 默认使用索引中的当前账号，长驻 MCP 进程不会热跟随其他进程的切换；限制详见 [`docs/MULTI_ACCOUNT.md`](docs/MULTI_ACCOUNT.md)。

## 常见问题

**Q：构建报「未找到内建 aria2 下载程序」？**
运行 `npm run ensure-aria2` 校验并恢复 `src-tauri/binaries/aria2c-x86_64-pc-windows-msvc.exe`；绿色分发时确保 `aria2c.exe` 与 `pannext.exe` 同目录。

**Q：CLI 返回 `ERR_AUTH` 或 `ERR_AUTH_EXPIRED`（退出码 4）？**
登录态已失效。桌面端重新登录；无头端可执行 `import_legacy_config` 或 `login_with_authorization`，再执行 `refresh_session` 核验。凭据不要写入日志或对话。

**Q：Git Bash 下 `list_dir --path /` 提示「路径不存在：C:/.../PortableGit/」？**
MSYS 把独立参数 `/` 改写成 Git 目录。设置 `MSYS_NO_PATHCONV=1`，或改用 PowerShell / cmd。

**Q：`set_download_dir` 报 `ERR_PATH_INVALID` / `ERR_PATH_NOT_WRITABLE`？**
路径必须为绝对路径、不含非法字符且可写。先用 `validate_download_dir --path <目录>` 查看具体原因与剩余空间。

**Q：`remove_download` 会删掉已下载的文件吗？**
不会。按冻结契约，移除任务只终止 aria2 任务并清理任务记录，永不删除本地文件。

**Q：MCP 客户端看不到工具？**
确认配置为 stdio 启动 `pannext-mcp.exe --stdio`，先发送 `initialize` 再调用 `tools/list`；stdout 仅输出 JSON-RPC 消息，不可混入其他输出。

**Q：无 Visual Studio 能否编译？**
可以，开发机已验证免 VS 方案见上文；`scripts/rust-env-xwin.sh` 中的工具链路径为开发机路径，其他机器需按[待补充项](#待补充项)调整。

## 贡献指南

- 分支与提交：默认分支 `main`；提交使用已配置的 GPG 签名，遵循 `<type>: <简短中文说明>` 格式（如 `fix(aria2): ...`）。
- 改动前先读 [`docs/IPC_CONTRACT.md`](docs/IPC_CONTRACT.md) 与 [`docs/SPEC.md`](docs/SPEC.md)：IPC 命令、字段命名与错误前缀为冻结契约；新增命令需同步更新契约与 `src/api/` 封装。
- 提交前至少通过：`npm run test`、`npm run build`、`cd src-tauri && cargo test --all-targets`、`python scripts/test_ai_native.py`；涉及协议常量时追加 `python scripts/verify_vectors.py --rust-output target/vector_results.json`。
- 文档同步：新增/修改能力时同步更新 [`docs/AI_NATIVE.md`](docs/AI_NATIVE.md) 与 [`skills/pannext/SKILL.md`](skills/pannext/SKILL.md)；不写未实现功能，命令示例须可执行。
- 安全底线：不写开机自启、不落盘明文凭据、不覆盖 `~/.cmcc139.json`、不删除本地下载文件。

## 关键文档索引

- 架构与需求契约：[`docs/SPEC.md`](docs/SPEC.md)
- 前后端命令/事件/权限冻结契约：[`docs/IPC_CONTRACT.md`](docs/IPC_CONTRACT.md)
- AI 原生能力（CLI/MCP/Skill）接入说明：[`docs/AI_NATIVE.md`](docs/AI_NATIVE.md)
- 多账号存储、切换与队列安全边界：[`docs/MULTI_ACCOUNT.md`](docs/MULTI_ACCOUNT.md)
- 本轮功能实现范围、验证记录与限制：[`docs/功能实现交付报告.md`](docs/功能实现交付报告.md)
- 自动更新发布配置与运营清单：[`docs/release/AUTO_UPDATER.md`](docs/release/AUTO_UPDATER.md)
- AI Skill：[`skills/pannext/SKILL.md`](skills/pannext/SKILL.md)
- 视觉与交互设计规范：[`DESIGN.md`](DESIGN.md)
- 决策记录与版本纪律：[`DECISIONS.md`](DECISIONS.md)
- 全功能测试矩阵与验收口径：[`docs/QA_PLAN.md`](docs/QA_PLAN.md)
- 阶段进度与验收状态：[`PROJECT_STATE.md`](PROJECT_STATE.md)
- 交接单与证据索引：[`docs/handoff.md`](docs/handoff.md)

## 待补充项

以下信息当前仓库未提供，按纪律明确标注，不做臆造：

- **开源许可证**：仓库暂无 `LICENSE` 文件与许可证声明，分发与二次开发条款待补充。
- **独立贡献规范文件**：暂无 `CONTRIBUTING.md` 与 `CODE_OF_CONDUCT.md`，上文贡献指南为当前最低口径。
- **CI/CD 配置**：Release 自动构建与发布见 [`.github/workflows/release.yml`](.github/workflows/release.yml)；尚无面向 Pull Request 的独立 CI 工作流。
- **通用免 VS 编译脚本**：`scripts/rust-env-xwin.sh` 为开发机路径，跨机器可复用的自动探测脚本待补充。
- **分发地址**：GitHub Releases（私有仓库，需仓库读取权限）已作为正式分发渠道；尚无独立公网静态下载站或 CDN。
- **交互式真机登录验收**：内嵌 WebView2 登录窗的交互式真机点击登录未由真人操作（详见 [`docs/handoff.md`](docs/handoff.md)）。
