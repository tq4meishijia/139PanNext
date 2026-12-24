# 139PanNext

中国移动云盘（139 云盘）Windows 桌面客户端重写版：**Tauri 2 + 全 Rust 协议核心 + Vue 3 现代桌面 UI**，彻底去除 Python 运行时。

> 当前状态：工程骨架初始提交（`0.1.0`）。Rust 协议核心、内嵌登录与桌面业务功能正在实现与真实账号回归中，验收完成后打 `v0.1.0` Release tag。

## 技术栈

- 桌面壳与原生能力：Tauri 2.13（系统 WebView2，安装包目标 10–20MB）
- 协议核心：纯 Rust（`reqwest` + `tokio` + `aes`/`cbc`/`rsa`/`sha1`/`sha2`/`md-5`/`base64`），不使用 Python sidecar
- 前端：Vue 3.5 + Vite 8 + TypeScript 5.9（本地打包，无 CDN，图标使用 `@lucide/vue`）
- 凭据安全：Windows DPAPI（`CryptProtectData` 当前用户绑定加密），密码不落盘
- 安装分发：免安装单文件 `139PanNext.exe` + NSIS 当前用户安装器（开始菜单快捷方式，不写开机自启）

## 目录结构

```text
139PanNext/
├── package.json              # 前端依赖（版本写死）与脚本
├── vite.config.ts            # Vite + Vue + Vitest 配置
├── src/                      # Vue 3 桌面 UI
└── src-tauri/
    ├── Cargo.toml            # Rust 依赖与 release 构建参数
    ├── tauri.conf.json       # Tauri 窗口、安全策略、NSIS 打包配置
    └── src/                  # Rust 入口（协议核心 / 传输队列 / 登录 / DPAPI）
```

## 本地开发（构建链就绪后）

前置要求：Rust `stable-x86_64-pc-windows-msvc`、MSVC C++ 构建工具与 Windows SDK、WebView2 Runtime（Windows 11 自带）、Node 22。

```bash
npm ci
npm run tauri dev      # 开发调试
npm run tauri build    # 产出 Release 单 exe 与 NSIS setup.exe
npm run test           # 前端单元测试
```

## 安全与边界说明

- 仅用于访问使用者本人的中国移动云盘账号，直接连接中国移动官方接口；不做中间人代理、不装自签证书。
- 旧版 Python 客户端位于同级 `cmcc139/` 目录，保持不动，可随时回退。
- 按使用环境纪律：**不写入任何开机自启项**（不写 Run 注册表、不放 Startup 文件夹、不建计划任务）。
