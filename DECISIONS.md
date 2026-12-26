# DECISIONS — 决策台账

| 编号 | 决策 | 依据 | 备注 |
|---|---|---|---|
| D01 | 采用方案 C：Tauri 2.13 壳 + 全 Rust 协议核心 + Vue 3 Web UI，彻底去掉 Python | 用户在调研报告后明确「选择方案C重写」 | 协议参考金标准 `../cmcc139/client.py`（已真实账号验证） |
| D02 | 本地仓库与 GitHub 仓库均命名 `139PanNext`，远端 `https://github.com/tq4meishijia/139PanNext`（创建时为 Private；2026-12-26 按公开设置调整为 Public，见 [`docs/PUBLIC_RELEASE_CHECK.md`](docs/PUBLIC_RELEASE_CHECK.md)），默认分支 `main` | 用户明确指令 | 初始提交立即创建并推送；初始版本 `0.1.0`（MS 四位记法 `0.1.0.0`） |
| D03 | `v0.1.0` tag 在协议对拍 + 真实账号全功能测试 + Release 安装包构建全部通过后再打并推送 | 用户长期版本纪律 + 避免 tag 指向空骨架 | 大版本未达 1.0 因属于首次重写的首个候选发布线 |
| D04 | 新桌面版独立目录 `139PanNext/` 开发，旧 `cmcc139/` Python CLI 与网页版完全不动 | 调研报告默认项 + 可回滚原则 | 凭据读取兼容 `~/.cmcc139.json` 导入一次后转 DPAPI 存储 |
| D05 | 凭据改用 Windows DPAPI（`CryptProtectData`，CurrentUser）加密落盘；密码与短信验证码只驻内存，绝不落盘 | 调研报告默认项 + 用户安全纪律 | 存储于 `%APPDATA%\139PanNext\`（不覆盖旧版 `~/.cmcc139.json`） |
| D06 | 绝不实现/写入开机自启（不装 autostart 插件、不写 Run 注册表、不建计划任务）；安装器仅当前用户模式 | 用户长期铁律优先于调研报告「可选自启」描述 | 托盘最小化仅做手动运行时行为 |
| D07 | 内嵌 WebView2 登录窗口为主（`profile_identifier` 隔离、读 Cookie/localStorage/请求头 Authorization），外部浏览器 CDP 抓取逻辑用 Rust 重写保留为一键兜底 | 调研报告 §3 与风险对策 | 保留密码/短信风控、Authorization 导入、Cookie 快登为辅助方式 |
| D08 | 跳过「前端第一版中途停下来等确认」闸门 | 用户明确说「做好全功能测试后交付」（专家规则允许的跳过条件） | 交付说明中如实声明「前端未做中途确认（按你的要求跳过）」 |
| D09 | 内建 aria2 1.37.0 下载引擎（官方静态 `aria2c.exe` 作 Tauri `externalBin` 随安装包分发，SHA256 双重钉死校验，缺失时 `scripts/ensure-aria2.mjs` 自动下载恢复） | 用户追加需求「集成内建的 aria2 下载器」 | 仅监听 `127.0.0.1` 随机端口 + 随机 `rpc-secret`；前端不接触 secret；退出自动关闭子进程；日志不回显 secret |
| D10 | 新增独立「下载管理页面」，与「上传任务」分开；支持名称/进度/速度/状态/大小展示，添加（云盘文件+手动 URL）、暂停、恢复、删除（默认保留本地文件）、失败换链重试 | 用户追加需求 | 设计规范已并入 `DESIGN.md`；aria2 错误码映射中文提示 |
| D11 | 下载并发（1–32）与上传并发（1–16）分开设置、立即热生效并持久化；默认下载路径可查看/修改/浏览/校验（含真实写探针与剩余空间），校验不过不落盘 | 用户追加需求 | 下载并发走 `aria2.changeGlobalOption(max-concurrent-downloads)`；上传并发走 Rust 调度循环读取最新配置；统一原子写 `%APPDATA%\139PanNext\settings.json` |
| D12 | 统一错误前缀格式 `ERR_<CODE>:<中文可读消息>`（含 `ERR_ARIA2_CONNECT`、`ERR_PATH_INVALID`、`ERR_PATH_NOT_WRITABLE`、`ERR_TASK_START_FAILED`），前端据此展示表单红字/内嵌 Banner/Toast | 用户追加需求「补充必要的异常提示」 | 异常消息绝不包含 rpc-secret、Authorization、token 或完整敏感 Cookie |
