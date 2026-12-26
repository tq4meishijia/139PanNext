# 安全策略

## 报告漏洞或泄漏

请优先使用 GitHub 仓库页的 **Security → Vulnerability reporting / Report a vulnerability** 私密渠道（取决于仓库是否已启用该功能）。请勿在公开 Issue 中附带漏洞细节或可利用载荷。

如果私密报告入口尚未开放，请仅通过公开 Issue 联系维护者 [@tq4meishijia](https://github.com/tq4meishijia)，说明需要私下渠道而不披露问题内容。若涉及正在被利用的凭据泄漏，请同时采取撤销或轮换凭据等自救措施；不要在公开页面泄露正在使用的秘密。

## 适用范围

- 认证与授权绕过、令牌/Cookie 泄漏、密钥提取或错误日志暴露；
- 本地文件越界访问、更新包签名与校验绕过、任意代码执行、命令注入；
- 打包后门、恶意依赖或发布件校验信息错误；
- 用户数据、手机号、邮箱、授权令牌或设备指纹的非预期披露。

对第三方的网络 API、套餐或计费争议本身，请直接联系对应服务提供方；但如果本客户端的设计放大了相关风险，仍欢迎报告。

## 请提供

问题影响、复现步骤、受影响平台与版本、必要的脱敏日志。请使用合成账号或脱敏数据演示；不要附带真实令牌、Cookie、密码、手机号或私钥。

## 运行与分发注意事项

- 本项目不是官方中国移动客户端，不提供官方支持或可用性保证；第三方接口可能随时变更或要求额外验证。
- 正式公开的 Release 应具备可核验的构建来源与校验值。若某些版本尚未提供，请仅从本仓库 [GitHub Releases](https://github.com/tq4meishijia/139PanNext/releases) 获取，并确认校验值。
- `aria2c.exe` 来自 aria2 官方发布归档，是独立组件，其许可与来源见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。不要使用来源不明的 aria2 二进制。
- 真实凭据请保存在操作系统的安全存储中，不要提交到仓库或上传到 Issue。发现误提交时请参考 [docs/PUBLIC_RELEASE_CHECK.md](docs/PUBLIC_RELEASE_CHECK.md)，在移除文件的同时撤销并轮换凭据。
