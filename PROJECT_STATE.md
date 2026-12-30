# PROJECT_STATE — 139PanNext

- 当前阶段：Phase 5 交付完成（`v0.1.0` tag 于 `742834a`）+ Phase 6 AI 原生改造完成（`v0.2.0` tag 于 `5f33284`，见 `docs/handoff.md`）+ 15 项桌面功能合入并发布为 `v0.2.1` + Fluent 2 界面统一与公开发布合规完善发布为 `v0.2.2`（GitHub Release 由 Actions 构建，见 `README.md` 与 `.github/workflows/release.yml`）
- 档位：全团（Rust 协议 + Tauri 原生 + aria2 内建 + Vue 桌面 UI + 安装分发 + 全功能验收 + AI 原生无头入口）
- 契约口径：`docs/IPC_CONTRACT.md` §3 表格实测 **48 个唯一业务命令** + `DESIGN.md` 要求的 `app_version` = **49 个 Tauri handler**，前后端逐项对齐（0 缺失、0 多余）。

## 已完成（路径与证据）
- Git/GitHub：初始提交 `04962fd` 已推送私有仓库；实现提交 `09944dc`（前端）、`4421c4a`（后端）、`a1208d0`（启动/Job Object/CDP 修复）、`3027d6a`（README/工具链脚本）、`2eb014a`（E2E 判据）、`14441e9`（秒传/缓存/批量条修复）
- 公开与合规（2026-12-26）：完成公开前敏感信息清理与路径脱敏，补齐 `LICENSE`、`THIRD_PARTY_NOTICES.md`、`CONTRIBUTING.md`、`SECURITY.md`；仓库由私有调整为公开，记录见 [`docs/PUBLIC_RELEASE_CHECK.md`](docs/PUBLIC_RELEASE_CHECK.md)
- 契约与设计：`docs/SPEC.md`、`docs/IPC_CONTRACT.md`、`DESIGN.md`（118 个唯一 testid 全部落位，孤儿 0）、`DECISIONS.md`（D01–D12）、`README.md`
- 测试基线：`scripts/gen_vectors.py`、`scripts/verify_vectors.py`、`tests/vectors/protocol_vectors.json`（218 条，Python 与 Rust 双向 218/218 PASS）
- 内建 aria2：`scripts/ensure-aria2.mjs`（官方 1.37.0 双 SHA256 校验）、`src-tauri/binaries/aria2c-x86_64-pc-windows-msvc.exe`、`tauri.conf.json` `externalBin`；Windows Job Object `KILL_ON_JOB_CLOSE` 保证宿主强杀后无孤儿
- 本机免 VS 编译链：`scripts/rust-env-xwin.sh`（同源 `/c/tmp/pannext-rust-env.sh`；xwin CRT/SDK + rust-lld + clang + llvm-lib + rc.exe）
- AI 原生能力层：`src-tauri/src/ai/`（40 项能力目录 + 参数校验 + 错误码映射）、`pannext-cli`/`pannext-mcp` 双 bin、`skills/pannext/SKILL.md`、`docs/AI_NATIVE.md`；桌面 GUI 与 49 个 Tauri handler 零改动
- 文档与回归：`README.md` 全量完善（安装/配置/上手/命令/示例/FAQ/贡献/待补充项），`docs/QA_PLAN.md` 与 `docs/IPC_CONTRACT.md` §6 过时描述已修正；`scripts/test_ai_native.py` 186/186 PASS

## 独立复验结果（由 lead 亲自执行）
- Rust：`cargo test --all-targets` **31/31 PASS**（v0.1.0 基线 23 项 + AI 原生 8 项）；`cargo run --example vector_runner` + `verify_vectors.py --rust-output` 218/218 PASS
- AI 原生：`python scripts/test_ai_native.py` **186/186 PASS**（40 项能力逐项、退出码矩阵、CLI 真实下载、MCP 协议帧与 40 工具、下载生命周期、Skill 一致性）
- 前端：`npm run build` 退出码 0（vue-tsc 0 错误，dist JS 281.14KB / gzip 92.23KB）；`npm run test` **7 文件 43/43 PASS**；emoji / `v-html` 扫描 0
- 真实窗口 E2E：`tests/e2e/run_e2e.py --exe src-tauri/target/debug/pannext.exe` 第 4 轮 **18/18 PASS、0 失败、0 跳过、退出码 0**（`C:/tmp/pannext-e2e/full-r4/report.json`）；含真实账号 UI 导入登录、110MiB 分片上传（55.67 MiB/s）、1GB 基准下载（61.4s）、暂停/恢复 SHA256、aria2 强杀自动恢复（旧 PID 32120 → 新 PID 24436）、并发热生效、非法路径拒绝、DPAPI 安全审计、主题与批量操作、CLEAN 0.4s 无残留；`~/.cmcc139.json` SHA256 未变、残留 `aria2c` 0、stderr 无 panic
- Release 构建：`npm run tauri build` 退出码 0；`src-tauri/target/release/pannext.exe`（8.7MiB，独立运行 6s 无崩溃/无报错）、`src-tauri/target/release/aria2c.exe`（5.4MiB）、`src-tauri/target/release/bundle/nsis/139PanNext_0.1.0_x64-setup.exe`（4.57MiB，currentUser 安装，无自启）

## 待决策
- 无阻塞项。按 D08「前端第一版中途确认」已跳过（用户要求做好全功能测试后交付）。
- AI 原生改造按兼容新增能力定为 Minor 递增 `0.2.0`（四位记法 `0.2.0.0`），已同步 `package.json`/`package-lock.json`/`Cargo.toml`/`Cargo.lock`/`tauri.conf.json` 并打 `v0.2.0` tag。
- 15 项功能合入后因 `v0.2.0` 已指向较早基线且不移动既有 tag，下一补丁版本定为 `0.2.1`（四位记法 `0.2.1.0`），五个版本声明同步；发版由 `.github/workflows/release.yml` 在 tag 推送时自动完成。
- `v0.2.1` 之后的 Fluent 2 界面刷新、公开发布合规文档与 CI 修正均保持兼容性，按补丁版本发布为 `0.2.2`（四位记法 `0.2.2.0`），五个版本声明同步；发版由 `.github/workflows/release.yml` 在 tag 推送时自动完成。

## 下一步（≤3 条，均为可选后续）
1. 用户实际安装 NSIS 包后，可手动体验「内嵌 WebView2 登录窗」的完整交互式登录（本轮用已验证的旧配置一键导入 + DPAPI 免登完成全功能回归，内嵌登录窗真机点击登录路径尚未由真人操作）
2. 分发渠道为 GitHub Releases（公开仓库）：`v0.2.1` 与 `v0.2.2` 由 Actions 从 tag 源码重建并上传安装包、CLI/MCP 与校验值；后续发版只需同步版本号并推送新 tag。
3. 持续治理：许可证与贡献/安全文档已补齐；仍需人工处理通用免 VS 编译脚本、代码签名、自动更新托管、公开隐私政策，以及发布件内实际附带第三方许可证文本与完整依赖清单（详见 `README.md` 和 `docs/PUBLIC_RELEASE_CHECK.md`）。
