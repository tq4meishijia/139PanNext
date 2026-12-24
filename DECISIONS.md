# DECISIONS — 决策台账

| 编号 | 决策 | 依据 | 备注 |
|---|---|---|---|
| D01 | 采用方案 C：Tauri 2.13 壳 + 全 Rust 协议核心 + Vue 3 Web UI，彻底去掉 Python | 用户在调研报告后明确「选择方案C重写」 | 协议参考金标准 `../cmcc139/client.py`（已真实账号验证） |
| D02 | 本地仓库与 GitHub 仓库均命名 `139PanNext`，远端 `https://github.com/tq4meishijia/139PanNext`（Private），默认分支 `main` | 用户明确指令 | 初始提交立即创建并推送；初始版本 `0.1.0`（MS 四位记法 `0.1.0.0`） |
| D03 | `v0.1.0` tag 在协议对拍 + 真实账号全功能测试 + Release 安装包构建全部通过后再打并推送 | 用户长期版本纪律 + 避免 tag 指向空骨架 | 大版本未达 1.0 因属于首次重写的首个候选发布线 |
| D04 | 新桌面版独立目录 `139PanNext/` 开发，旧 `cmcc139/` Python CLI 与网页版完全不动 | 调研报告默认项 + 可回滚原则 | 凭据读取兼容 `~/.cmcc139.json` 导入一次后转 DPAPI 存储 |
| D05 | 凭据改用 Windows DPAPI（`CryptProtectData`，CurrentUser）加密落盘；密码与短信验证码只驻内存，绝不落盘 | 调研报告默认项 + 用户安全纪律 | 存储于 `%APPDATA%\139PanNext\`（不覆盖旧版 `~/.cmcc139.json`） |
| D06 | 绝不实现/写入开机自启（不装 autostart 插件、不写 Run 注册表、不建计划任务）；安装器仅当前用户模式 | 用户长期铁律优先于调研报告「可选自启」描述 | 托盘最小化仅做手动运行时行为 |
| D07 | 内嵌 WebView2 登录窗口为主（`profile_identifier` 隔离、读 Cookie/localStorage/请求头 Authorization），外部浏览器 CDP 抓取逻辑用 Rust 重写保留为一键兜底 | 调研报告 §3 与风险对策 | 保留密码/短信风控、Authorization 导入、Cookie 快登为辅助方式 |
| D08 | 跳过「前端第一版中途停下来等确认」闸门 | 用户明确说「做好全功能测试后交付」（专家规则允许的跳过条件） | 交付说明中如实声明「前端未做中途确认（按你的要求跳过）」 |
