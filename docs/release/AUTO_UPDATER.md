# 自动更新：发布配置与运营清单

适用版本：0.2.1（当前应用版本）及之后的正式版本。平台：Windows x64 / NSIS。

## 1. 现状与安全边界

- 桌面端接入了官方 Rust 插件 `tauri-plugin-updater = "=2.14.1"`，由 `src-tauri/src/updater.rs` 管理。应用不使用该插件的 JS API，前端只调用本应用自己的六个 updater Tauri 命令（`get_update_status`、`get_update_activity`、`check_for_update`、`download_update`、`install_update`、`restart_for_update`），因此不需要新增 capability 权限。
- 用户只在设置/关于中手动点击“检查更新”。没有启动轮询、后台静默安装、强制更新或自启动。
- 更新地址与签名公钥只能来自编译时合并的 `tauri.conf.json`（含构建时由受控 CI 传入的配置覆盖文件）。运行时不读环境变量、不从服务器拉取公钥/地址，也不提供关闭签名校验的选项。
- 当前仓库的 `tauri.conf.json` 故意保持 `pubkey: ""`、`endpoints: []`。在此状态下插件不会联网；界面显示“更新服务未配置”，后端返回 `ERR_UPDATE_NOT_CONFIGURED`。**当前并不能从公网自动更新。**
- 配置完整后只接受 HTTPS 的更新清单与安装包地址；拒绝带用户名/密码的 URL。HTTP 地址即使通过清单检查，也会在下载前与安装前被拒绝，且 HTTP 客户端被限制为仅 HTTPS（包括重定向）。
- 私钥只属于签名/发布环境。仓库、更新清单、应用二进制、日志、命令参数与前端状态中都不应出现私钥、签名口令或托管 token。

## 2. 上线还需提供什么

以下都是发布前置条件，仓库中故意没有真实值：

1. 一对 Minisign 签名密钥；公钥写入受保护的构建配置，私钥加密后只放 CI secret 或离线签名机。
2. 一个由受信证书提供有效 HTTPS 的静态更新站点，例如 `https://updates.example.com/139pannext/latest.json`。证书、域名、CDN/对象存储均尚不存在于仓库。
3. 与当前应用版本对应的正式版本号、说明文字、安装包和有效 `.sig` 签名。
4. CI 发布身份与权限（只能由受保护的分支/环境写入更新站点）。仓库已有 [`.github/workflows/release.yml`](../../.github/workflows/release.yml) 用于构建并发布普通 GitHub Release，但它不生成更新签名、清单，也不上传更新站点；带签名的自动更新发布流水线仍需单独配置。
5. 在真实 Windows 10/11 x64 上验证安装、重启、升级、取消安装和回滚；本仓库修改期间没有执行真实发版。

## 3. 密钥生成与保存

在可信离线机器上运行一次（不要把路径指向工作区）：

```powershell
npm run tauri -- signer generate -w "$env:USERPROFILE\.tauri\139pannext.key"
```

命令会要求设置私钥口令，并生成私有的 `139pannext.key` 与可公开的 `139pannext.key.pub`。两者都不是仓库文件。公钥文件的**全部原文**（Base64 编码的 Minisign 公钥，解码后是两行 `untrusted comment: ...` 和 `RW...`）用于 `PAN_UPDATER_PUBKEY`。

- 私钥文件加密后离线备份，限制读取权限；丢失私钥后旧客户端无法信任新的签名密钥。
- CI 中分别保存 `TAURI_SIGNING_PRIVATE_KEY`（私钥内容）与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（口令）为 secrets。若用 `TAURI_SIGNING_PRIVATE_KEY_PATH`，只应指向 CI 临时恢复的文件。
- `PAN_UPDATER_PUBKEY` 是公钥不是秘密，但属于受信任构建配置，应从受保护 CI 变量注入并审查变更。不要在 issue、PR、日志或发布说明中发布私钥/口令。

## 4. 构建时写入受信更新配置

仓库根目录执行，使用**已核对的真实 HTTPS 地址**。脚本只读取公钥和地址，不读取签名私钥。

```powershell
$env:PAN_UPDATER_PUBKEY = Get-Content -Raw .\139pannext.key.pub
$env:PAN_UPDATER_ENDPOINTS = 'https://updates.example.com/139pannext/latest.json'
npm run updater:prepare-config
npm run updater:release-check -- --config src-tauri/target/release-config/tauri.updater.json
npm run tauri -- build --config src-tauri/target/release-config/tauri.updater.json
```

`updater:prepare-config` 生成未跟踪的 `src-tauri/target/release-config/tauri.updater.json`，仅包含更新配置与 `bundle.createUpdaterArtifacts: true` 覆盖项，不会回写仓库的 `tauri.conf.json`。固定启用 `requireSignedVersion: true`、`allowDowngrades: false`、Windows `installMode: "passive"`。它拒绝不完整配置、HTTP endpoint、带凭据的地址、无效公钥格式或误传私钥标记。**生成的完整配置必须随该次构建使用，不要把它拷回受版本控制的配置。**

`npm run updater:check` 是本地无密钥的“当前确实未配置”检查；`npm run updater:release-check` 用于真实发版前，任一条件缺失会非零退出。

带签名的更新发布流程模板/思路（仅说明变量注入，需要单独实现、审查并有受保护发布环境；下述普通 Release workflow 不包含这些步骤）：

```yaml
- name: Prepare trusted updater configuration
  env:
    PAN_UPDATER_PUBKEY: ${{ vars.PAN_UPDATER_PUBKEY }}
    PAN_UPDATER_ENDPOINTS: ${{ vars.PAN_UPDATER_ENDPOINTS }}
    TAURI_SIGNING_PRIVATE_KEY: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY }}
    TAURI_SIGNING_PRIVATE_KEY_PASSWORD: ${{ secrets.TAURI_SIGNING_PRIVATE_KEY_PASSWORD }}
  run: npm run updater:prepare-config
```

随后在同一 job 中运行 release check 和带 `--config` 的 Tauri 构建。不要把 secret 写进命令参数（避免出现在进程列表/构建日志）。

## 5. 版本同步与构建

一次发版的所有版本必须一致：

1. `package.json` 与 `package-lock.json`（`npm version 0.2.1 --no-git-tag-version` 可同时更新）。
2. `src-tauri/tauri.conf.json` 的 `version`。
3. `src-tauri/Cargo.toml` 的 `[package].version` 与 `src-tauri/Cargo.lock` 中 `name = "pannext"` 的版本。

当前版本是 `0.2.1`。`updater:release-check` 会核对 `package.json`、`package-lock.json`（根字段与 `packages[""]`）、`tauri.conf.json`、`Cargo.toml` 和 `Cargo.lock`。版本号使用 SemVer；Tauri 会拒绝比当前版本低的清单版本（`allowDowngrades: false`）。发布包不包含私钥，签名由环境变量中的私钥完成。

构建后检查实际输出目录 `src-tauri/target/release/bundle/nsis/`。预期文件包括 `139PanNext_0.2.1_x64-setup.exe` 和 Tauri 生成的对应 `.sig`；以实际构建输出名为准。若自动生成的 `.sig` 缺失，停止发布，不要手工伪造。手工签名仅用于经审查的恢复流程：`npm run tauri -- signer sign --app-version 0.2.1 -f <私钥文件> <安装包>`（通过环境提供口令）；它应在隔离发布环境进行。

## 6. HTTPS 清单与静态托管

`latest.json` 是唯一的动态入口，推荐每个版本一个不可变目录，由 `latest.json` 原子指向新版本：

```json
{
  "version": "0.2.1",
  "notes": "修复若干问题。\n更新前请保存工作。",
  "pub_date": "2026-12-26T00:00:00Z",
  "platforms": {
    "windows-x86_64": {
      "signature": "<把真实 .sig 文件全文填入此处，不是私钥>",
      "url": "https://updates.example.com/139pannext/0.2.1/139PanNext_0.2.1_x64-setup.exe"
    }
  }
}
```

- `platforms` 的平台键必须是 Tauri 的 `windows-x86_64`（本项目只发布 Windows x64 NSIS）。不要自行改成 `windows-x64` 或 `win64`。
- `signature` 是安装包的 Minisign 签名内容；`url` 是安装包本身的 HTTPS 地址，不是 `latest.json` 地址。安装包和签名必须匹配同一版本和同一私钥。
- `version`、产物文件名与清单必须对应本次已签名的不可变版本。不要把 `latest.json` 缓存在 CDN 边缘；建议清单 `Cache-Control: no-cache`，带版本目录的二进制与签名设长期不可变缓存。清单与二进制均必须由有效证书的 HTTPS 提供，不能有带账号/token 的 URL。
- 可用以下脚本从实际 `.sig`、说明文本生成清单并做格式/版本检查：

```powershell
npm run updater:manifest -- --version 0.2.1 `
  --url "https://updates.example.com/139pannext/0.2.1/139PanNext_0.2.1_x64-setup.exe" `
  --signature-file .\139PanNext_0.2.1_x64-setup.exe.sig `
  --notes-file .\release-notes.txt --out .\latest.json `
  --published-at "2026-12-26T00:00:00Z"
```

生成后上传清单与同一目录的安装包、`.sig`（若托管清单需附 `.sig`，签名文件本身不是私钥）。脚本校验的是格式、HTTPS、版本与发布工具约束，**真正的密码学验签和安装只由受信任客户端内的 updater 插件完成**。上传前从新的浏览器会话检查 HTTPS 证书、清单可公开读取以及 URL 可直接下载，再在干净测试机验证升级。

## 7. 实现策略：任务提醒、确认与重启

- 检查成功后只保存新版本信息（版本、纯文本说明、发布日期），不下载、不安装。用户先点击“下载更新”，下载并验签完成后点击“安装更新”；下载不会打断当前传输，安装前才读取活动任务。
- 活动任务来源：上传队列中 `running`/`queued` 的传输任务，以及 aria2 队列中 `active`/`waiting` 的下载。已暂停/已完成/失败任务不计入阻断。
- 若有活动任务，前端给出“稍后 / 暂停任务并继续 / 仍然继续安装”确认，列出上传/下载数量。选择“暂停任务并继续”时调用现有 `pause_transfer` / `pause_download`，**只暂停当时在活动的任务**；不删除任务、不清空队列，更新完成或失败后可由用户继续传输。如果暂停后仍有活动任务则中止安装并显示原因；安装命令在启动安装程序前后端仍以 `ERR_UPDATE_ACTIVE_TASKS` 拒绝，不绕过队列状态。
- 没有活动任务时仍需一次明确的“继续安装”确认。下载与安装期间对话框不可关闭，拒绝重复下载/安装（`ERR_UPDATE_BUSY` / `ERR_UPDATE_BUSY_READY` / `ERR_UPDATE_PENDING_RESTART`）。
- 下载只接受插件产生的真实进度事件（字节、可选总大小、百分比）；不支持取消下载，界面不提供假取消。关闭/失败不会自动重试或重新安装。
- 验签通过后进入“待安装”，用户确认后后端才启动安装程序。Windows 使用 passive NSIS，安装器接管（可能先关闭当前应用）；插件在该阶段通常结束进程，因此**不会伪造“已安装待重启”成功状态**。若平台/安装器返回且仍需重启，界面提供“立即重启”按钮，点击后先重新读取活动任务并再次确认，再调用 `restart_for_update`；后端同样复查活动任务，以 `ERR_UPDATE_ACTIVE_TASKS` 拒绝未经确认的中断，非待重启状态以 `ERR_UPDATE_NOT_READY` 拒绝。
- 确认的含义是“继续安装/重启，并接受截止执行时仍活动的传输被中断”。后端在真正启动安装程序或调用重启前重新读取队列：当前有活动任务且没有确认时拒绝。若用户在提示后选择了继续，但在命令到达前又有新任务启动，这些新任务也属于该次继续授权的范围，不会再次弹窗；界面展示的上传/下载数量只是确认时的快照。要保证不打断传输，请选择“暂停任务并继续”，该路径会暂停确认时列出的任务并重新读取队列，只有后端返回零活动任务才会继续。
- 失败保留已安装的旧版本，并返回可读错误码供重试；网络/签名/安装失败不改变当前运行版本。

## 8. 发布前核对清单

1. [ ] 私钥只在受控 secret/离线存储；仓库无 `.key`、token、私钥标记；构建输出也不含私钥。
2. [ ] 版本四处同步，`PAN_UPDATER_*` 为真实受信值，`npm run updater:release-check` 通过。
3. [ ] NSIS 包和 `.sig` 产出成功；在不联网泄露私钥的环境中核对签名。若对摘要执行 `Get-FileHash -Algorithm SHA256`，只用于完整性票据，不能代替 Minisign 验签。
4. [ ] 上传不可变产物与 `latest.json`，检查 TLS 证书、缓存头和清单 URL/平台键。建议先在暂不公开的预发布站点测试再切主清单。
5. [ ] 在干净 Windows 测试机从旧版本升级到新版本：检查更新 → 说明纯文本 → 活动任务提示/暂停/稍后 → 下载真实进度 → 验签失败可重试 → 安装 → 重启后版本确认。记录结果；没有执行就保持“未验证”。
6. [ ] 无活动任务路径、有上传任务路径、有下载任务路径、网络断开、签名错误、重复点击各回归一次。

## 9. 暂停发布与回滚

- **暂停发布**：替换更新站点 `latest.json` 为上一份已验证清单或将其从发布渠道下线（保留明确的 404/维护页也可以让客户端显示检查失败；不要返回 200 HTML）。不会影响已安装或正在使用的旧版，也不要在客户端静默重试。
- **撤回有问题的版本**：把 `latest.json` 回退到上一个已签名、已测试的版本；如仍允许旧版本接收更新，确保旧客户端当前版本高于其清单版本（`allowDowngrades: false` 会拒绝低版本清单）。不能简单在清单中降低版本让所有客户端降级。
- **安全回滚**：发布一个版本号更高的修复版，使用已受信公钥重新签名。已升级到有问题的版本通常需要用户从可信下载渠道重新安装已知良好版本；不要伪造旧签名、重放签名或关闭验签。若怀疑密钥泄露，使用新的受信公钥发布过渡构建并由用户通过离线可信渠道升级，旧公钥不会因清单变化而失效。
- 每次回滚记录原因、时间、影响版本、清单哈希与验证结果；回滚前后都核对 HTTPS 与真实 `.sig`。

## 10. 验证边界

仓库内可自动验证的是：Rust 状态机/校验/错误映射/活动任务阻断/防重入与插件注册的编译单测、前端状态与交互测试、Vue 类型检查和构建、配置/清单脚本的无真实发布验证。**尚未验证**：真实发布签名密钥的生成/保管与 CI 注入、真实 HTTPS 托管与证书、实际签名 Windows 安装包的下载/验签/安装/重启/升级回滚。不得把这些写成已通过，也不要将占位地址当作正式更新服务。
