# PROJECT_STATE — 139PanNext

- 当前阶段：Phase 3 并行实现与集成前自检中（19:14 已从成员断流/限额/超时中断中恢复三线；19:15 起后端与前端均在持续写盘与跑编译）
- 契约口径更正：`docs/IPC_CONTRACT.md` §3 表格实测为 **48 个唯一业务命令**（非 47），另加 `DESIGN.md` 要求的 `app_version` 共 **49 个** Tauri handler 需注册。
- E2E 离线自检（19:17 完成，真实 PASS）：`run_e2e.py --self-check`（含本地 HTTP 200/Range 206/416/8 并发不串数据）退出码 0；`local_http.py` 4MiB 分块 SHA256、限速与并发实测通过；E2E 引用的字面量 testid 对 DESIGN.md 孤儿 0、对 `src/` 缺失 0；E2E 用到的 21 个命令对契约未知 0、参数不一致 0。详见 `tests/e2e/SELF_CHECK.json`（`summary.allSelfChecksPass`）。
- 档位：全团（Rust 协议 + Tauri 原生 + aria2 内建 + Vue 桌面 UI + 安装分发 + 全功能验收）

## 已完成（路径与证据）
- Git/GitHub：`main` 初始提交 `04962fd`（GPG 签名 `G`）已推送到 `https://github.com/tq4meishijia/139PanNext`（Private）
- 方向契约与设计：`docs/SPEC.md`、`docs/IPC_CONTRACT.md`（47 个命令冻结，含 aria2 扩展与 opener 权限）、`DESIGN.md`（含独立下载管理页与设置弹窗，118 个唯一 testid）
- 测试基线：`scripts/gen_vectors.py` / `scripts/verify_vectors.py` / `tests/vectors/protocol_vectors.json`（218 条，自检 218/218 通过）/ `docs/QA_PLAN.md`
- 内建 aria2：`scripts/ensure-aria2.mjs`（官方 1.37.0 双 SHA256 校验，实测 OK）；`tauri.conf.json` 已配 `externalBin`
- 本地无 VS 编译链：Rust 1.100.1（MSVC）+ `xwin` CRT/SDK + `rust-lld` + 官方 `rc.exe` + `clang --driver-mode=cl` 环境脚本就绪（`C:/tmp/pannext-rust-env.sh`）

## 已独立复验通过
- 前端（19:24 由 lead 独立重跑）：`npm run build` 退出码 0（ensure-aria2 SHA256 OK + vue-tsc 0 错误 + vite build 4.43s；dist JS 281.14KB / gzip 92.23KB，CSS 53.99KB）；`npm run test`（vitest）7 个测试文件 43 条用例 100% 通过；§3 48 命令 + `app_version` 在 `src/api/` 封装齐全（0 缺失）；118/118 testid 落位；emoji / `v-html` 扫描 0 命中。待做：真实 WebView2 L3 联调。

## 进行中（负责人）
- 后端工程师（`mvp-dev-expert-team-backend`）：`src-tauri/**` 全量 Rust 实现 + 单元/向量/真实 aria2 集成测试（19:16–19:24 已陆续落盘 `protocol/auth.rs`、`path_utils.rs`、`settings.rs`、`credential.rs`、`aria2/{errors,rpc,poll,mod}.rs`，正在分块推进）
- 测试工程师（`mvp-dev-expert-team-qa-1`）：离线自检已完成并待命，待 `.exe` 产出后执行真实 WebView2 CDP 全功能 E2E

## 待决策
- 无阻塞决策。内嵌 WebView2 登录窗口的真实账号交互登录将在窗口可打开后请用户配合完成一次。

## 下一步（≤3 条）
1. 【推荐】汇总前后端产物做集成联调，修齐编译/契约差异
2. 跑 `cargo test` + 218 向量对拍 + `npm run build` + `vitest` 全绿后，产出 Release `.exe` 与 NSIS 安装器
3. 运行真实账号全功能 E2E（含 aria2 下载管理/并发/路径/异常恢复）+ 请用户实登内嵌登录窗验证免登与 DPAPI → 通过后再提交推送 `main`、打 `v0.1.0` tag 并交付
