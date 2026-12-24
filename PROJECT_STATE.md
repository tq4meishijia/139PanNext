# PROJECT_STATE — 139PanNext

- 当前阶段：Phase 5 交付完成（`v0.1.0` 验收全绿，见 `docs/handoff.md`）
- 档位：全团（Rust 协议 + Tauri 原生 + aria2 内建 + Vue 桌面 UI + 安装分发 + 全功能验收）
- 契约口径：`docs/IPC_CONTRACT.md` §3 表格实测 **48 个唯一业务命令** + `DESIGN.md` 要求的 `app_version` = **49 个 Tauri handler**，前后端逐项对齐（0 缺失、0 多余）。

## 已完成（路径与证据）
- Git/GitHub：初始提交 `04962fd` 已推送私有仓库；实现提交 `09944dc`（前端）、`4421c4a`（后端）、`a1208d0`（启动/Job Object/CDP 修复）、`3027d6a`（README/工具链脚本）、`2eb014a`（E2E 判据）、`14441e9`（秒传/缓存/批量条修复）
- 契约与设计：`docs/SPEC.md`、`docs/IPC_CONTRACT.md`、`DESIGN.md`（118 个唯一 testid 全部落位，孤儿 0）、`DECISIONS.md`（D01–D12）、`README.md`
- 测试基线：`scripts/gen_vectors.py`、`scripts/verify_vectors.py`、`tests/vectors/protocol_vectors.json`（218 条，Python 与 Rust 双向 218/218 PASS）
- 内建 aria2：`scripts/ensure-aria2.mjs`（官方 1.37.0 双 SHA256 校验）、`src-tauri/binaries/aria2c-x86_64-pc-windows-msvc.exe`、`tauri.conf.json` `externalBin`；Windows Job Object `KILL_ON_JOB_CLOSE` 保证宿主强杀后无孤儿
- 本机免 VS 编译链：`scripts/rust-env-xwin.sh`（同源 `/c/tmp/pannext-rust-env.sh`；xwin CRT/SDK + rust-lld + clang + llvm-lib + rc.exe）

## 独立复验结果（由 lead 亲自执行）
- Rust：`cargo test --all-targets` **23/23 PASS**（2 单元 + 5 秒传解析 + 1 真实 aria2 下载控制 + 8 协议 L0 mock + 1 218 向量集成 + 6 DPAPI/路径/登录解析）；`cargo run --example vector_runner` + `verify_vectors.py --rust-output` 218/218 PASS
- 前端：`npm run build` 退出码 0（vue-tsc 0 错误，dist JS 281.14KB / gzip 92.23KB）；`npm run test` **7 文件 43/43 PASS**；emoji / `v-html` 扫描 0
- 真实窗口 E2E：`tests/e2e/run_e2e.py --exe src-tauri/target/debug/pannext.exe` 第 4 轮 **18/18 PASS、0 失败、0 跳过、退出码 0**（`C:/tmp/pannext-e2e/full-r4/report.json`）；含真实账号 UI 导入登录、110MiB 分片上传（55.67 MiB/s）、1GB 基准下载（61.4s）、暂停/恢复 SHA256、aria2 强杀自动恢复（旧 PID 32120 → 新 PID 24436）、并发热生效、非法路径拒绝、DPAPI 安全审计、主题与批量操作、CLEAN 0.4s 无残留；`~/.cmcc139.json` SHA256 未变、残留 `aria2c` 0、stderr 无 panic
- Release 构建：`npm run tauri build` 退出码 0；`src-tauri/target/release/pannext.exe`（8.7MiB，独立运行 6s 无崩溃/无报错）、`src-tauri/target/release/aria2c.exe`（5.4MiB）、`src-tauri/target/release/bundle/nsis/139PanNext_0.1.0_x64-setup.exe`（4.57MiB，currentUser 安装，无自启）

## 待决策
- 无阻塞项。按 D08「前端第一版中途确认」已跳过（用户要求做好全功能测试后交付）。

## 下一步（≤3 条，均为可选后续）
1. 用户实际安装 NSIS 包后，可手动体验「内嵌 WebView2 登录窗」的完整交互式登录（本轮用已验证的旧配置一键导入 + DPAPI 免登完成全功能回归，内嵌登录窗真机点击登录路径尚未由真人操作）
2. 若后续新增云盘 API 域，按 `docs/IPC_CONTRACT.md` 冻结流程扩命令版本
3. 如需分发公网，按 GitHub 私有仓库权限与安装包哈希核验发布
