# F03 文件夹打包下载 — 接口证据核对（静态前端 JS）

> 证据等级：**官方生产前端公开静态资源**（`https://yun.139.com/` 首页 HTML 引用的 `static/js/app.bb3a2ae2.js` 及异步 chunk），
> 2026-12-26 匿名 `curl` 获取，未携带任何登录态、Cookie、真实账号数据；**未做真机/真账号联调**。
> 以下偏移为压缩前 bundle 内的字符偏移，官方重新发版后可能变化。

## 1. 结论（本实现采用的请求链路）

| 步骤 | 方法与地址 | 请求体 | 响应取值 |
| --- | --- | --- | --- |
| 发起打包 | `POST {personal_host}/file/archiveFiles` | `{"fileIds":[...],"name":"<zip 文件名>"}` | `data.url`（ZIP 直链，可能为空）、`data.taskId` |
| 轮询任务（仅当无 `url` 而有 `taskId`） | `POST {personal_host}/task/get`，每 1000ms | `{"taskId":"..."}` | `data.taskResult.taskInfo.status`；`Succeed` → `JSON.parse(data.taskResult.extraData).url`；`Failed` → `taskInfo.code`；无 status → 继续 |

- `personal_host` 即现有 `CmccClient::init_hosts()` 从路由策略拿到的个人云 API 基址（已含 `/hcy`）；签名/加密头复用 `signed_post`（与 `/file/list`、`/file/getDownloadUrl` 相同管线）。
- `fileIds` 顺序：官方适配器先放目录 ID（`catalogList[].ID`），再放文件 ID（`contentList[].contentID`）。
- 官方对个人云（非 PDS）发送的 `name` 为空串；本实现对 `name` 发送清洗后的 `"<文件夹名>.zip"` / `"<首项>等N项.zip"`。该字段在适配器中透传为 `name`，服务端是否强制/会影响返回 ZIP 内部结构**未实测**；不改用未核实的其它字段（如 `recursive`、`zipFileName`、`catalogList` 等旧请求形状，它们会被适配器改写掉）。
- 官方个人云分支通常直接使用 `data.url`（仅 PDS 用户且 moduleType 4/5 才轮询）；本实现两种返回都兼容：有 `url` 立即用，否则用 `taskId` 轮询 `/task/get` 至终态，并自行加 5 分钟超时与取消（官方 JS 无超时）。

## 2. 证据摘录

### 2.1 旧路由 → 新接口映射（app.js，`mt` 映射表，偏移 ≈131880）
```js
[`${u["a"]}/personalCloud/uploadAndDownload/${u["h"]}/downloadZipPkgReq,`,
 {url:Object(h["c"])()+"/file/archiveFiles",request:function(e){return Q(e)},response:function(e){return L(e)}}]
```
任务查询（同表）：
```js
[Object(h["c"])()+"/task/get,",
 {url:Object(h["c"])()+"/task/get",request:function(e){return e},response:function(e){return M(e)}}]
```
（`h["c"]()` 为个人云 API 前缀；另有 safebox 变体 `downloadZipPkg` 也映射到 `/file/archiveFiles`，以及家庭/相册 `familyAdapter/andAlbum/openApi/archiveFiles` 等独立接口，不用于 personal_new。）

### 2.2 请求适配器 Q（app.js ≈108040）
```js
function Q(e){const t=[];return e.data.catalogList.forEach(e=>{t.push(e.ID)}),
e.data.contentList.forEach(e=>{t.push(e.contentID)}),e.data={fileIds:t,name:e.data.zipFileName},e}
```
→ 最终请求体恰好两个字段：`fileIds`、`name`。

### 2.3 响应适配器 L（app.js ≈108140）
```js
const a=e.data.data; a&&(t.data.downloadURL=a.url,t.data.taskId=a.taskId)
```
→ `data.url` 为直链，`data.taskId` 为任务 ID。

### 2.4 任务查询响应适配器 M
```js
if(t.success) t.data.taskResult=e.data.data
```
→ `/task/get` 的业务数据里 `taskResult` 为任务对象（`taskInfo.status`、`taskInfo.code`、`extraData`）。

### 2.5 下载调用方（chunks/chunk-092727f0.cbc27adb.js，≈87793–90500）
```js
let h={catalogList:s,contentList:i,zipFileName:o,recursive:1};
...（单文件夹且无文件时先探测空目录，空 → toast "Download failed, folder is empty"；aid 码 9625/1809011617/1909011556/1909011529 亦归为为空/零大小）
Object(L["k"])(h,this.isSafeCatalog,this.moduleType).then(i=>{ if(i.success){
  if(!isPDSUser || moduleType not 4/5 || i.data.downloadURL)
     ... Object(a["p"])(i.data.downloadURL,0,n,"")       // 直接下载 data.downloadURL
  else { let e=i.data.taskId, o=setInterval(()=>{ Object(B["g"])({taskId:e}).then(e=>{ if(!e.success) 停止;
     if(e.data&&e.data.taskResult&&e.data.taskResult.taskInfo&&"Succeed"===status){
        let i=JSON.parse(e.data.taskResult.extraData); ... i.url ... clearInterval(o) }
     else if("Failed"===status){ clearInterval(o); taskInfo.code → 错误提示 } }) }, 1000) }
}})
```
- 直链字段：直接分支读 `i.data.downloadURL`（响应适配器 L 已把 `data.url` 写入此处）；轮询分支读 `extraData` JSON 的 `url`（非 `downloadURL`）。
- 官方前端提示“受网络波动及浏览器影响，可能需要5分钟左右”，故本实现默认超时 300s。

### 2.6 另有一条独立链路（不属于 personal_new，未采用）
同一 chunk 内 `moduleType===1` 分支走 `7c93` 模块 export b → `5852` 模块 `g/f`：
`{familyAdapter}/andAlbum/openApi/archiveFiles`、`{familyAdapter}/andAlbum/openApi/getTask`，
请求带 `accountUserId`（来自名为 UD_ID 的 cookie）、`cloudId`、`path`，响应读 `data.downloadUrl` / `data.taskInfo`。
该链路用于带 `cloudId` 的家庭云（`pageFrom: familyFile`）路径；个人云走 2.1–2.5 的映射链路，故本实现不发送 `accountUserId/cloudId/path`。

## 3. 未验证 / 风险
- 未用真实账号调用 `/file/archiveFiles`：请求是否被服务端完全接受、`name` 对 ZIP 内顶层目录命名的影响、配额/会员限制文案、任务实际耗时均未知，需真机验证。
- 任务状态仅识别官方前端出现的 `Succeed` / `Failed`（大小写不敏感匹配），其它状态按“生成中”继续等待直至超时。
- 业务错误码原样透传（`ERR_API:打包下载失败：<msg/desc/code>` 或 `ERR_ARCHIVE_FAILED:...`）；仅对官方 JS 标注为空目录/零大小的 9625、1809011617、1909011556、1909011529 追加“文件夹为空或内容大小为 0”提示。
- 若接口实际失败，只会得到明确 `ERR_ARCHIVE_*`/`ERR_API` 错误，不会生成空壳 ZIP，也不会删除任何本地文件。

## 4. 复现方式
```bash
curl -sS -A "Mozilla/5.0" https://yun.139.com/ -o yun.html
# 取出其中 static/js/app.*.js 与 static/js/chunk-*.js 匿名下载后，对关键字 archiveFiles / downloadZipPkgReq / taskResult 检索上下文
grep -o '.\{600\}downloadZipPkgReq.\{200\}' app.js
```
