# 139PanNext

中国移动云盘（139 云盘）Windows 桌面客户端重写版：**Tauri 2 + 全 Rust 协议核心 + Vue 3 现代桌面 UI**，运行时彻底去除 Python（Python 仅用于协议测试向量生成与 Playwright E2E 测试脚本）。

> 版本：`0.1.0`（内部四位记法 `0.1.0.0`）。`v0.1.0` tag 按纪律在协议对拍、真实账号全功能 E2E 与 Release 安装包构建全部通过后创建并推送。

## 技术栈

- 桌面壳与原生能力：Tauri 2.13（系统 WebView2、托盘最小化、关闭拦截最小化、拖拽上传事件、任务栏进度），NSIS 当前用户安装器（不写开机自启、不写 Run 注册表）
- 协议核心：纯 Rust（`reqwest` + `tokio` + `native-tls`，`aes`/`md5`/`sha1`/`sha2`/`rsa`），统一 `ERR_<CODE>:<中文消息>` 错误前缀；48 个业务命令 + `app_version` 共 49 个 Tauri 命令
- 内建下载引擎：官方 aria2 1.37.0 作为 Tauri `externalBin` sidecar 随包分发（`scripts/ensure-aria2.mjs` 校验官方双 SHA256）；仅监听 `127.0.0.1` 随机端口 + 随机 `rpc-secret`；通过 Windows Job Object（`KILL_ON_JOB_CLOSE`）保证宿主退出/强杀时自动回收子进程
- 前端：Vue 3.5 + Vite 8 + TypeScript 5.9 + Vitest，本地打包无 CDN，图标使用 `@lucide/vue`，无 emoji 功能图标、无 `v-html`
- 凭据安全：Windows DPAPI（`CryptProtectData`，CurrentUser + UI_FORBIDDEN + 固定 entropy），密文存 `%APPDATA%\139PanNext\credential.bin`；密码与短信验证码仅驻内存；兼容只读导入旧版 `~/.cmcc139.json`（不修改原文件）

## 目录结构

```text
139PanNext/
├── package.json                 # 前端依赖与脚本（build = ensure-aria2 + vue-tsc + vite build）
├── vite.config.ts               # Vite + Vue + Vitest 配置
├── DESIGN.md                    # 桌面 UI 契约（含 118 个固定 data-testid）
├── DECISIONS.md                 # 架构与安全决策台账（D01–D12）
├── PROJECT_STATE.md             # 阶段进度与验收状态
├── docs/
│   ├── SPEC.md                  # Rust 协议与后端实现规范
│   ├── IPC_CONTRACT.md          # 冻结 IPC 契约（§3 48 个业务命令 + 事件 + 权限）
│   └── QA_PLAN.md               # 测试计划
├── src/                         # Vue 3 桌面 UI
│   ├── api/                     # 全部 Tauri invoke 封装（49 命令）
│   ├── stores/                  # 基于 reactive/ref 的模块级状态单例 + *.spec.ts
│   ├── views/ components/       # 文件页、独立下载管理页、上传任务页、登录弹窗（5 种方式）、设置弹窗等
│   └── utils/                   # 纯函数工具与 *.spec.ts
├── src-tauri/
│   ├── Cargo.toml               # Rust 依赖与 release 配置（lto, codegen-units=1）
│   ├── tauri.conf.json          # 窗口/CSP/NSIS currentUser/externalBin 配置
│   ├── capabilities/            # 仅 main 本地窗口授予能力；远程 login 窗口显式隔离
│   ├── binaries/                # aria2c sidecar（由 ensure-aria2.mjs 拉取校验）
│   ├── examples/vector_runner.rs# 218 条协议向量的 Rust 对拍执行器
│   ├── tests/                   # cargo 集成测试（协议 mock / DPAPI / 真实 aria2 引擎）
│   └── src/
│       ├── lib.rs               # 插件、49 命令注册、托盘、事件与优雅退出回收
│       ├── state.rs             # AppState 装配与后台会话维护
│       ├── protocol/            # 签名/加解密/登录提取/HTTP 客户端/认证流程
│       ├── commands/            # session / files / transfer / download / native 命令实现
│       ├── aria2/               # aria2 子进程、JSON-RPC、快照轮询、错误映射
│       ├── transfer/            # 上传队列（动态并发槽位、分片断点、403 换链单次重试）
│       ├── login/               # 内嵌 WebView2 登录窗 + 外部浏览器 CDP 兜底登录
│       ├── credential.rs        # DPAPI 加解密与旧配置只读导入
│       ├── settings.rs          # 设置持久化与越界夹取
│       └── path_utils.rs        # 下载目录写探针校验与文件名清洗
└── tests/
    ├── vectors/                 # 218 条协议测试向量 JSON
    └── e2e/                     # Playwright over CDP 真实 WebView2 窗口 E2E 与本地 HTTP 服务
```

## 构建与测试

### 常规环境（已安装 Visual Studio C++ Build Tools 或 Build Tools for Visual Studio 2022）

前置：Rust `stable-x86_64-pc-windows-msvc`、MSVC C++ 工具链与 Windows SDK、WebView2 Runtime（Windows 10/11 已内置）、Node 22。

```bash
npm ci
npm run test                 # 前端 vitest 单元测试
npm run build                # ensure-aria2 SHA256 校验 + vue-tsc 类型检查 + vite 生产构建
npm run tauri dev            # 开发态启动桌面窗口

# Rust 单元/集成测试与 218 条协议向量对拍
cd src-tauri && cargo test --all-targets && cd ..
# 对拍向量（生成 target/vector_results.json 后与 Python 参考实现逐条比对）
cd src-tauri && cargo run --example vector_runner -- --out ../target/vector_results.json && cd ..
python scripts/verify_vectors.py --rust-output target/vector_results.json

# 产出 Release 可执行文件与 NSIS 安装包
npm run tauri build
```

产物位置：
- Release 主程序：`src-tauri/target/release/pannext.exe`（同目录 Tauri 会自动放置 `aria2c.exe`，绿色分发需两个文件放在一起）
- NSIS 当前用户安装包：`src-tauri/target/release/bundle/nsis/139PanNext_0.1.0_x64-setup.exe`

### 本机无 Visual Studio 时的纯用户态编译环境（已验证）

本仓库开发机未安装 VS，使用 `xwin` 展开的 CRT/SDK + `rust-lld` + LLVM `clang`/`llvm-lib` + SDK `rc.exe`：

脚本已归档在 `scripts/rust-env-xwin.sh`（与 `/c/tmp/pannext-rust-env.sh` 同源，依赖 `/c/xwin-sdk`、`/c/tmp/llvm-toolchain` 与 `/c/tmp/ms-sdk-bin`）：

```bash
source scripts/rust-env-xwin.sh
npx tauri build --debug --no-bundle    # 快速验证可执行文件：src-tauri/target/debug/pannext.exe
npm run tauri build                    # Release + NSIS 安装包
```

### 真实窗口 E2E（Playwright over CDP）

脚本：`tests/e2e/run_e2e.py`（使用隔离解释器 `C:/tmp/cmcc139-setup/venv-e2e/Scripts/python.exe`，内含 playwright）。

```bash
# 1) 纯离线自检（不启动窗口、不连云盘）：步骤表 + 本地 HTTP 200/206/416/并发
C:/tmp/cmcc139-setup/venv-e2e/Scripts/python.exe tests/e2e/run_e2e.py --self-check

# 2) 完整真实窗口 E2E（A01–A09b + CLEAN）
#    - 自动给 debug 窗口注入 WebView2 远程调试端口（debug 专属；release 编译期剥离）
#    - 通过真实 UI 导入 ~/.cmcc139.json 登录；仅操作自建 /139pannext-e2e-<runid> 云目录
#    - /test/test-1gb.bin 只读取链下载；结束强制 CLEAN、关闭自有窗口并核验 aria2 无残留与旧配置未改
C:/tmp/cmcc139-setup/venv-e2e/Scripts/python.exe tests/e2e/run_e2e.py \
  --exe "C:/Users/Administrator/agents/workbuddy/2026-12-23-22-56-27/139PanNext/src-tauri/target/debug/pannext.exe" \
  --evidence-dir "C:/tmp/pannext-e2e/run"
# 加 --skip-destructive 可跳过云端写入/上传与 A07 进程强杀（标记 operator skip）
```

## 安全与边界说明

- 仅用于访问使用者本人的中国移动云盘账号，直接连接中国移动官方接口；不做中间人代理、不装自签证书。
- 远程登录窗口（`label = "login"`）**不在** `capabilities/default.json` 授权窗口列表中，无法调用主窗口 IPC 或 Tauri 插件。
- 仅 `debug_assertions` 构建且进程设置了 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 时才合并调试参数并为当次进程分配独立 WebView2 `data_directory`；Release 二进制编译期不含此逻辑。
- 旧版 Python 客户端位于同级 `cmcc139/` 目录，保持不动；`~/.cmcc139.json` 只读导入、绝不覆盖，可随时回退。
- **绝不写入开机自启**：不装 autostart 插件、不写 Run 注册表、不放 Startup 文件夹、不建计划任务；「关闭最小化到托盘」仅在手动运行期间生效，托盘「退出」会主动关闭 aria2 并退出进程。

## 关键文档索引

- 架构与需求契约：`docs/SPEC.md`
- 前后端命令/事件/权限冻结契约：`docs/IPC_CONTRACT.md`
- 视觉与交互设计规范：`DESIGN.md`
- 决策记录与版本纪律：`DECISIONS.md`
