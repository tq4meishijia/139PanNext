# 139PanNext 交接单（v0.1.0）

## 交付产物
- NSIS 当前用户安装包：`src-tauri/target/release/bundle/nsis/139PanNext_0.1.0_x64-setup.exe`
- Release 绿色主程序：`src-tauri/target/release/pannext.exe`
- 内建下载引擎（绿色运行需与主程序同目录）：`src-tauri/target/release/aria2c.exe`
- SHA256（2026-12-24 20:48 实测）：
  - `pannext.exe`：`3de34fed7dea0180dadc141e3d1537d490eda3598a3d213e21726c253d5a998a`
  - `aria2c.exe`：`be2099c214f63a3cb4954b09a0becd6e2e34660b886d4c898d260febfe9d70c2`
  - `139PanNext_0.1.0_x64-setup.exe`：`915179ceab025ea9d875cab21e970813b80c24ce5d61e2131de68b6e63011941`

## 契约与说明
- [`README.md`](../README.md)、[`DECISIONS.md`](../DECISIONS.md)、[`PROJECT_STATE.md`](../PROJECT_STATE.md)
- [`docs/SPEC.md`](SPEC.md)、[`docs/IPC_CONTRACT.md`](IPC_CONTRACT.md)、[`docs/QA_PLAN.md`](QA_PLAN.md)、[`DESIGN.md`](../DESIGN.md)
- `v0.1.0` tag 指向 `742834a`；AI 原生改造（版本 `0.2.0`）对应 `v0.2.0` tag

## 验收证据
- 真机 E2E 18/18 报告：`C:/tmp/pannext-e2e/full-r4/report.json`（开发机本地路径；日志与截图同目录）
- E2E 离线自检：[`tests/e2e/SELF_CHECK.json`](../tests/e2e/SELF_CHECK.json)
- Rust/前端本地回归记录：[`PROJECT_STATE.md`](../PROJECT_STATE.md)「独立复验结果」段
- 向量基线：[`tests/vectors/protocol_vectors.json`](../tests/vectors/protocol_vectors.json)、[`scripts/verify_vectors.py`](../scripts/verify_vectors.py)、[`src-tauri/examples/vector_runner.rs`](../src-tauri/examples/vector_runner.rs)
- Release 构建日志：`C:/tmp/pannext-release-build-r2.log`（开发机本地路径）

## 未竟事项（如实记录）
- 内嵌 WebView2 登录窗的交互式真机登录未由真人操作；本轮全功能回归通过「从旧版配置一键导入 → DPAPI 凭据 → 真实云盘接口」完成
- 未做公网分发、未写任何开机自启项（按 D06 硬约束）

## AI 原生改造交接（2026-12-25）
- 架构与接入说明：[`docs/AI_NATIVE.md`](AI_NATIVE.md)
- Skill：[`skills/pannext/SKILL.md`](../skills/pannext/SKILL.md)（已同步复制到 `~/.workbuddy/skills/pannext/SKILL.md`）
- 无头能力层与入口：[`src-tauri/src/ai/`](../src-tauri/src/ai/)、[`pannext-cli.rs`](../src-tauri/src/bin/pannext-cli.rs)、[`pannext-mcp.rs`](../src-tauri/src/bin/pannext-mcp.rs)
- 测试：[`src-tauri/tests/ai_native.rs`](../src-tauri/tests/ai_native.rs)（8 项）与 [`scripts/test_ai_native.py`](../scripts/test_ai_native.py)（186 项全量回归；Rust 全量 31/31、前端 43/43、218 向量全过）
- 未竟事项：无；真实账号只读验证中 `~/.cmcc139.json` 的短期 token 被云端判为非法（同桌面 App 行为），无头通道需重新登录或刷新会话。

## 文档审阅与修正（2026-12-25）
- [`README.md`](../README.md) 补全核心特性、环境要求与安装、配置说明、快速上手、常用命令、使用示例、常见问题、贡献指南与待补充项；修正 `v0.1.0` tag 状态、开发机硬编码路径与不可直接执行的 CLI 示例。
- [`docs/QA_PLAN.md`](QA_PLAN.md) 修正不存在的 `--bin vector_runner` 命令并登记 AI 原生测试；[`docs/IPC_CONTRACT.md`](IPC_CONTRACT.md) §6 更新为「已落地」；[`PROJECT_STATE.md`](../PROJECT_STATE.md) 同步 Phase 6 与测试基线。
- 待补充项集中在 `README.md` 末尾（许可证、CONTRIBUTING、CI、通用免 VS 脚本、公网分发地址、交互式真机登录验收；该条记录 2026-12-25 当时状态，后续变化见下方）。

## 合规与公开设置（2026-12-26）
- 新增 [`LICENSE`](../LICENSE)（专有软件许可，未授予开源许可）、[`THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md)、[`CONTRIBUTING.md`](../CONTRIBUTING.md)、[`SECURITY.md`](../SECURITY.md) 与 [`docs/PUBLIC_RELEASE_CHECK.md`](PUBLIC_RELEASE_CHECK.md)。
- 公开前已移除仅本地的真实账号测试证据、探针配置与日志，并对跟踪文件中的开发机路径脱敏；Git 历史中仍保留旧路径字符串，未发现真实令牌。详细范围与残余风险见公开前检查记录。
- 仍需人工处理：发布件内的第三方许可证全文与完整传递依赖清单、`aria2c.exe` 的 GPL 再分发配套材料、代码签名、自动更新托管、公开隐私政策与私下安全报告渠道的可用性。
