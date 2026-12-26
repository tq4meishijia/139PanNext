# 第三方组件与许可声明

本文件是 [LICENSE](LICENSE) 的补充，不修改任何第三方组件的许可证。核对日期：2026-12-26；版本依据：已提交的 [src-tauri/Cargo.lock](src-tauri/Cargo.lock) 与前端的生产依赖关系。仓库自身的专有声明不代表第三方组件的许可，也不覆盖随发布件分发的 `aria2c.exe`。

## 1. 随应用分发的二进制：aria2

| 项目 | 说明 |
| --- | --- |
| 组件 | [aria2](https://github.com/aria2/aria2) 1.37.0 官方 Windows 64 位构建产物 `aria2c.exe`，作为独立 sidecar 下载引擎随应用分发 |
| 许可证 | GPL-2.0-or-later；上游 `src/Context.cc` 同时声明允许与 OpenSSL 链接的特别例外 |
| 对应源代码 | [aria2 release-1.37.0](https://github.com/aria2/aria2/tree/release-1.37.0) |
| 官方归档 | [aria2-1.37.0-win-64bit-build1.zip](https://github.com/aria2/aria2/releases/download/release-1.37.0/aria2-1.37.0-win-64bit-build1.zip)（含 `COPYING`、`LICENSE.OpenSSL` 与 `AUTHORS`） |

`aria2c.exe` 不是本项目原创代码，也不按 [LICENSE](LICENSE) 授权。向他人分发包含该二进制的安装包或压缩包时，项目维护者需要按 GPL 的要求提供对应源代码的获取方式、随附许可证文本，并保留上游版权和致谢声明。本仓库在此提供上游源码、归档与许可信息的链接，作为公开发布时的声明依据；**仓库文档的存在不等于已构建的发布件自动包含这些通知，发布前仍需核对每个发布件是否实际附带。**

## 2. Rust 直接依赖

下表依据锁定版本所记录的原生许可证标识整理，仅列本项目直接依赖，不代表完整的传递依赖闭包。

| 组件 | 锁定版本 | 许可证标识 | 上游项目 |
| --- | --- | --- | --- |
| aes | 0.8.4 | MIT OR Apache-2.0 | [RustCrypto/block-ciphers](https://github.com/RustCrypto/block-ciphers) |
| base64 | 0.22.1 | MIT OR Apache-2.0 | [marshallpierce/rust-base64](https://github.com/marshallpierce/rust-base64) |
| chrono | 0.4.46 | MIT OR Apache-2.0 | [chronotope/chrono](https://github.com/chronotope/chrono) |
| cipher | 0.4.4 | MIT OR Apache-2.0 | [RustCrypto/traits](https://github.com/RustCrypto/traits) |
| futures | 0.3.34 | MIT OR Apache-2.0 | [rust-lang/futures-rs](https://github.com/rust-lang/futures-rs) |
| hex | 0.4.3 | MIT OR Apache-2.0 | [KokaKiwi/rust-hex](https://github.com/KokaKiwi/rust-hex) |
| indexmap | 2.15.0 | Apache-2.0 OR MIT | [indexmap-rs/indexmap](https://github.com/indexmap-rs/indexmap) |
| md5 | 0.7.0 | Apache-2.0/MIT | [stainless-steel/md5](https://github.com/stainless-steel/md5) |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 | [Amanieu/parking_lot](https://github.com/Amanieu/parking_lot) |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | [servo/rust-url](https://github.com/servo/rust-url) |
| rand | 0.8.8 | MIT OR Apache-2.0 | [rust-random/rand](https://github.com/rust-random/rand) |
| regex | 1.13.2 | MIT OR Apache-2.0 | [rust-lang/regex](https://github.com/rust-lang/regex) |
| reqwest | 0.12.28 | MIT OR Apache-2.0 | [seanmonstar/reqwest](https://github.com/seanmonstar/reqwest) |
| rsa | 0.9.10 | MIT OR Apache-2.0 | [RustCrypto/RSA](https://github.com/RustCrypto/RSA) |
| semver | 1.0.28 | MIT OR Apache-2.0 | [dtolnay/semver](https://github.com/dtolnay/semver) |
| serde | 1.0.230 | MIT OR Apache-2.0 | [serde-rs/serde](https://github.com/serde-rs/serde) |
| serde_json | 1.0.157 | MIT OR Apache-2.0 | [serde-rs/json](https://github.com/serde-rs/json) |
| sha1 | 0.10.7 | MIT OR Apache-2.0 | [RustCrypto/hashes](https://github.com/RustCrypto/hashes) |
| sha2 | 0.10.9 | MIT OR Apache-2.0 | [RustCrypto/hashes](https://github.com/RustCrypto/hashes) |
| tauri | 2.13.1 | Apache-2.0 OR MIT | [tauri-apps/tauri](https://github.com/tauri-apps/tauri) |
| tauri-build | 2.8.1 | Apache-2.0 OR MIT | [tauri-apps/tauri](https://github.com/tauri-apps/tauri)（构建期依赖） |
| tauri-plugin-clipboard-manager | 2.5.0 | Apache-2.0 OR MIT | [tauri-apps/plugins-workspace](https://github.com/tauri-apps/plugins-workspace) |
| tauri-plugin-dialog | 2.9.0 | Apache-2.0 OR MIT | [tauri-apps/plugins-workspace](https://github.com/tauri-apps/plugins-workspace) |
| tauri-plugin-notification | 2.8.1 | Apache-2.0 OR MIT | [tauri-apps/plugins-workspace](https://github.com/tauri-apps/plugins-workspace) |
| tauri-plugin-opener | 2.7.3 | Apache-2.0 OR MIT | [tauri-apps/plugins-workspace](https://github.com/tauri-apps/plugins-workspace) |
| tauri-plugin-updater | 2.14.1 | Apache-2.0 OR MIT | [tauri-apps/plugins-workspace](https://github.com/tauri-apps/plugins-workspace) |
| thiserror | 2.0.24 | MIT OR Apache-2.0 | [dtolnay/thiserror](https://github.com/dtolnay/thiserror) |
| tokio | 1.55.0 | MIT | [tokio-rs/tokio](https://github.com/tokio-rs/tokio) |
| tokio-tungstenite | 0.24.0 | MIT | [snapview/tokio-tungstenite](https://github.com/snapview/tokio-tungstenite) |
| tokio-util | 0.7.20 | MIT | [tokio-rs/tokio](https://github.com/tokio-rs/tokio) |
| url | 2.5.9 | MIT OR Apache-2.0 | [servo/rust-url](https://github.com/servo/rust-url) |
| windows-sys | 0.59.0 | MIT OR Apache-2.0 | [microsoft/windows-rs](https://github.com/microsoft/windows-rs) |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | [RustCrypto/utils](https://github.com/RustCrypto/utils) |

Rust 的传递依赖及其精确版本记录在 `Cargo.lock`。上表是主要直接依赖的许可标识，完整的传递依赖声明和许可证正文应在分发二进制前由锁文件生成并核对。

## 3. 前端生产依赖闭包

前端构建产物使用 Vue，界面图标来自 Lucide。下表列出生产依赖闭包中的包（包含因 `vue` 包引入的编译器相关依赖），许可证元数据取自安装版本。开发/测试专用工具不计入随应用分发的运行时代码。

- **MIT**：`@babel/helper-string-parser` 7.29.20、`@babel/helper-validator-identifier` 7.29.20、`@babel/parser` 7.29.21、`@babel/types` 7.29.20、`@jridgewell/sourcemap-codec` 1.6.0、`@types/estree` 1.0.11、`@vue/compiler-core` 3.5.48、`@vue/compiler-dom` 3.5.48、`@vue/compiler-sfc` 3.5.48、`@vue/compiler-ssr` 3.5.48、`@vue/reactivity` 3.5.48、`@vue/runtime-core` 3.5.48、`@vue/runtime-dom` 3.5.48、`@vue/server-renderer` 3.5.48、`@vue/shared` 3.5.48、`csstype` 3.2.4、`estree-walker` 3.0.3、`magic-string` 1.5.3、`nanoid` 3.3.20、`postcss` 8.5.35、`vue` 3.5.48。
- **ISC**：[Lucide](https://github.com/lucide-icons/lucide) 的 `@lucide/vue` 1.96.0、`picocolors` 1.1.1。
- **BSD-2-Clause**：`entities` 7.0.1。
- **BSD-3-Clause**：[source-map-js](https://github.com/7rulnik/source-map-js) 1.3.0。
- **Apache-2.0 OR MIT / MIT OR Apache-2.0**：[Tauri](https://github.com/tauri-apps/tauri) 前端依赖 `@tauri-apps/api` 2.13.0，以及 `@tauri-apps/plugin-clipboard-manager` 2.5.0、`@tauri-apps/plugin-dialog` 2.9.0、`@tauri-apps/plugin-notification` 2.8.1、`@tauri-apps/plugin-opener` 2.7.3；插件包与其 Rust 侧同属 [tauri-apps/plugins-workspace](https://github.com/tauri-apps/plugins-workspace)。

开发与测试期使用但不随应用运行时代码分发的工具包括 [Playwright](https://github.com/microsoft/playwright)（Apache-2.0）、`@types/node`（MIT）以及由 `package.json` 的 `devDependencies` 声明的 Vite、TypeScript、Vitest、esbuild、vue-tsc 和 `@tauri-apps/cli`。完整版本由 `package-lock.json` 锁定。

## 4. 仅作为参考、不属于本仓库分发代码的项目

- [OpenList](https://github.com/OpenListTeam/OpenList) 的中国移动云盘驱动是前序 `cmcc139` 协议梳理的上游参考资料，其许可证为 AGPL-3.0；本仓库未包含其代码，也不将其列为运行时依赖。
- 旧版 `cmcc139` 仅作为协议行为对照与致谢对象；现有资料未显示其公开仓库或已知许可证，因此这里不为其指定链接或许可证。

## 5. 维护本文件

新增、升级或移除依赖，或改变发布方式（例如开始/停止随包分发 `aria2c.exe`）时，应同步核对本文件。发布前应在目标平台用锁文件生成完整的第三方组件清单，附上实际随发布件分发的许可证文本，并验证安装包内容。此文件是工程合规记录，不替代针对具体分发方式的专业法律意见。
