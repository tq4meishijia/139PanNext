# PROJECT_STATE — 139PanNext

- 当前阶段：Phase 0/1 工程初始化与方向定案（初始骨架 `v0.1.0` 已提交本地）
- 档位：全团（跨 Rust 协议重写 + Web 前端 + 原生凭据/登录 + 安装分发 + 全功能验收）

## 已完成（路径）
- `package.json` / `vite.config.ts` / `tsconfig.json`：锁定 Vue 3.5.48 / Vite 8.4.5 / TS 5.9.3 / @tauri-apps/api 2.13.0
- `src-tauri/Cargo.toml` / `tauri.conf.json`：版本 `0.1.0`，`productName=139PanNext`，NSIS `currentUser` 安装模式
- 本地 Git 仓库 `main` 分支初始化

## 进行中
- 后台安装 Rust `stable-x86_64-pc-windows-msvc` 与 VS Build Tools 2022 `VCTools`（`C:\tmp\cmcc139-setup` 安装日志）
- 等待用户在浏览器完成 GitHub 设备授权后创建 `tq4meishijia/139PanNext`（Private）并推送 `main` 初始提交

## 待决策
- 无阻塞业务决策（用户已拍板方案 C、仓库名 139PanNext、直接做完并全功能测试后交付）

## 下一步（≤3 条）
1. 【推荐】并行产出 Rust 协议核心 + Tauri 后端与 Vue 3 桌面 UI（严格按冻结的 IPC 契约）
2. 用 Python `client.py` 做跨语言签名/加解密对拍 + `cargo test` 全绿
3. 真实账号全功能回归（含 1GB 文件专项、UI 自动化、内嵌登录实测）→ Release exe + NSIS → 推送 `main` 与 `v0.1.0` tag
