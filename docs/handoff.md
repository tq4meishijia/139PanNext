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
- `README.md`、`DECISIONS.md`、`PROJECT_STATE.md`
- `docs/SPEC.md`、`docs/IPC_CONTRACT.md`、`docs/QA_PLAN.md`、`DESIGN.md`

## 验收证据
- 真机 E2E 18/18 报告：`C:/tmp/pannext-e2e/full-r4/report.json`（日志 `C:/tmp/pannext-e2e/full-r4.log`，截图/证据同目录）
- E2E 离线自检：`tests/e2e/SELF_CHECK.json`
- Rust/前端本地回归记录：`PROJECT_STATE.md`「独立复验结果」段
- 向量基线：`tests/vectors/protocol_vectors.json`、`scripts/verify_vectors.py`、`src-tauri/examples/vector_runner.rs`
- Release 构建日志：`C:/tmp/pannext-release-build-r2.log`

## 未竟事项（如实记录）
- 内嵌 WebView2 登录窗的交互式真机登录未由真人操作；本轮全功能回归通过「从旧版配置一键导入 → DPAPI 凭据 → 真实云盘接口」完成
- 未做公网分发、未写任何开机自启项（按 D06 硬约束）
