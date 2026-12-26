# F02 上传/下载队列持久化与恢复

本文描述队列持久化模块（`src-tauri/src/features/`）的文件格式、并发与容错契约、上传/下载恢复语义，以及后续 F16（跨进程队列共享）的扩展点。

## 1. 文件位置

全部位于应用数据目录（`app_data_dir_path()`，与 `settings.json` 同级）：

| 文件 | 说明 |
| --- | --- |
| `transfer_queue.json` | 队列状态（schema `schemaVersion = 1`），唯一真实来源 |
| `transfer_queue.log` | 可读运行日志（WARN/ERROR），已脱敏，超过 256 KB 轮转为 `transfer_queue.log.1` |
| `transfer_queue.lock` | 跨进程写锁文件（不是锁内容，靠 Windows `share_mode(0)` 独占句柄互斥） |
| `.transfer_queue.json.tmp-<pid>-<seq>-<attempt>` | 原子写临时文件，正常不会残留；失败时清理 |
| `transfer_queue.json.corrupt-<ts>-<n>` | 损坏/截断/写前发现损坏时的原文件备份（保留不删） |
| `transfer_queue.json.unsupported-v<N>-<ts>-<n>` | 来自更高 schema 版本的原文件备份（保留不删） |

未接入 `QueueStore` 时（`UploadManager::new` / `Aria2Manager::new` 的既有用法，如部分独立单测）行为与旧版一致：只在内存维护，不落盘。

## 2. 数据格式（schema v1）

```jsonc
{
  "schemaVersion": 1,
  "revision": 42,            // 每次成功写盘 +1（取磁盘 revision 与内存 revision 的较大值 +1）
  "updatedAt": 1790000000000,
  "uploads": [
    {
      "id": "…", "kind": "upload", "name": "a.bin",
      "localPath": "C:/x/a.bin", "remotePath": "/docs",
      "totalBytes": 1024, "transferredBytes": 512,
      "status": "queued",     // TransferStatus 原值：queued|running|paused|completed|failed|canceled
      "error": null,          // 落盘前脱敏
      "createdAt": 0, "updatedAt": 0
    }
  ],
  "downloads": [
    {
      "gid": "…",              // 仅作历史/归档条目的展示 ID；aria2 重启后不可复用
      "sourceKind": "cloud",   // cloud|url
      "remotePath": "/videos/movie.mkv",
      "cloudItem": { "id": "…", "name": "movie.mkv", "size": 4096, "isDir": false, "…": "…" },
      "cloudDomain": "personal",
      "url": "https://…",      // 重新 addUri 所需直链（云盘为临时签名 URL），原样保存、绝不写日志
      "dir": "D:/downloads", "out": "movie.mkv",
      "createdAt": 0,
      "status": "paused",      // active|waiting|paused|complete|error|removed
      "paused": true,          // 暂停意图（status == paused 时为 true）
      "completedBytes": 2048, "totalBytes": 4096,
      "errorCode": null, "errorMessage": null,   // errorMessage 落盘前脱敏
      "updatedAt": 0
    }
  ]
}
```

约定：

- 持久化结构（`PersistedUpload` / `PersistedDownload`）**独立于运行时类型**，不保存 `speed_bps`、`part_done`、`session`、`inflight`、下载速度等瞬时字段；`serde(default)` 允许字段缺失。
- 缺失 `status` 的下载条目按 `removed` 处理（不会被当作活跃任务重新下载）；缺失 `sourceKind` 按 `url` 处理；缺失 `gid` / 重复 `gid`（或空 `id` / 重复 `id` 的上传）逐条跳过并计数。
- 历史上限 `max_history`（默认 200，`QueueStoreOptions` 可注入）：上传保留全部未完成（`queued/running/paused`）+ 最近 N 条终态（`completed/failed/canceled`，按 `updatedAt`、`createdAt` 倒序）；下载保留全部 `active/waiting/paused` + 最近 N 条 `complete/error/removed`。`removed` 下载不进入快照。保留下来的条目维持原有相对顺序。

## 3. 写入：原子性、串行化、节流与合并

- **原子写**：序列化 → 同目录唯一临时文件（`create_new`）→ `write_all` → `sync_all` → 关闭 → `fs::rename` 覆盖目标（Windows 共享冲突时退避重试 6 次）。任何一步失败都会删除临时文件并保留旧文件；Unix 上额外对父目录 `fsync`。
- **同进程串行**：`QueueStore` 内部 `Mutex<StoreInner>` 串行化所有“修改 + 落盘”；`UploadManager` / `Aria2Manager` 各自持有 `persist_gate`，把「生成快照 + `replace_*`」作为一个整体串行，避免旧快照后写覆盖新快照。
- **跨进程锁**：写盘期间持有 `transfer_queue.lock`：Windows 用 `OpenOptionsExt::share_mode(0)` 独占打开（进程崩溃自动释放，无陈旧锁问题）；其他平台为 `create_new` 锁文件（超过 30 s 视为陈旧清理）。等待上限 `lock_timeout_ms`（默认 5000），超时返回 `ERR_QUEUE_LOCK_TIMEOUT:…`，不写盘、保留脏区。
- **按分区合并（read-merge-write）**：持锁后重读磁盘最新版本。若磁盘 `revision` 更新，以磁盘为基线，仅覆盖本进程标记为脏的分区（`uploads` / `downloads`），其余分区采用磁盘值；`revision` 取 `max(磁盘, 内存) + 1`。因此多个 `QueueStore` 实例（或 F16 的多个进程）各写各的分区不会互相丢更新。
- **拒写保护**：磁盘是更高 schema 版本 → 返回 `ERR_QUEUE_STORE:…版本 vN 高于当前支持的 v1…` 拒绝覆盖；磁盘读取失败（权限/占用）→ 视为不可读而非损坏，放弃本次写入并记录日志，绝不把原文件改名覆盖；磁盘内容损坏（写入前发现）→ 备份为 `corrupt-*` 后以内存视图重建。
- **节流**：`PersistUrgency::Now`（入队、状态迁移、暂停/恢复/取消、重试、完成、清空历史、恢复归一化、退出/重启前）立即落盘；`PersistUrgency::Throttled`（进度类：分片进度、aria2 轮询中的进度/速度变化）仅在距上次成功写盘 ≥ `min_progress_interval_ms`（默认 2000 ms）时落盘，否则只更新内存快照并保留脏区。后台任务 `spawn_flush_task`（1 s 检查一次，放到 `spawn_blocking` 执行 IO）把被节流的脏区最终落盘；应用退出钩子在 `shutdown_clean()` 之后调用 `queue_store.flush_pending()`。每次状态迁移类写入不承担额外重试循环，失败时保留脏区由后台任务/下一次写入重试，错误日志 30 s 内同类去重。
- **写盘失败**：`inner.state` 保持最新内存视图，脏区不清除，`Open` 阶段失败最多退化为纯内存队列；返回 `Err("ERR_QUEUE_STORE:…")` 或 `ERR_QUEUE_LOCK_TIMEOUT:…`，不会 panic。

## 4. 加载与容错

`QueueStore::open(path)` 返回 `(Arc<QueueStore>, QueueLoadReport)`，任何情况都不阻塞启动、不 panic：

| 磁盘状态 | `QueueLoadStatus` | 行为 |
| --- | --- | --- |
| 不存在 | `fresh` | 建立空队列并写入 `revision = 1` |
| 合法 v1 | `loaded` | 加载；坏条目/重复条目逐条跳过并计入 `skipped_uploads/skipped_downloads`，写 WARN 日志 |
| JSON 非法 / 截断 / 顶层非对象 / 缺 `schemaVersion` / 版本号非整数 | `corrupt_rebuilt { backup }` | 原文件改名备份为 `*.corrupt-<ts>-<n>`，写 WARN 日志，重建空队列（v1） |
| `schemaVersion ≠ 1` | `unsupported_version { found, backup }` | 原文件备份为 `*.unsupported-v<N>-<ts>-<n>`，写日志，绝不覆盖原内容，重建空队列（v1）；后续若磁盘再次出现更高版本，写入方拒绝覆盖（见上） |
| 读取失败（权限/占用等） | `read_failed` | 以空队列启动，**保留原文件**；之后若可读，写盘时以磁盘最新版本为基线合并（不会被空内存覆盖） |

`QueueLoadReport.warnings` 与 `transfer_queue.log` 内容一致且均已脱敏；`AppState.queue_load_report` 暴露本次启动结果供诊断。

## 5. 脱敏

`features::queue_store::redact_sensitive` 用于所有日志与持久化的错误文本（上传 `error`、下载 `errorMessage`）：

- `http(s)://…` 链接（含签名 URL、下载直链）→ `<已脱敏链接>`；
- `cookie / set-cookie / authorization / proxy-authorization / access_token / refresh_token / token / password / passwd / pwd / secret / signature / sign / upload_url / download_url / uploadUrl / downloadUrl` 的 `key=value` 或 `key: value`（可带 `Bearer`/`Basic` 前缀）→ `key=<已脱敏>`；
- 其余可读中文错误文案原样保留。

注意：下载任务的 `url` 字段为恢复所必需，原样保存在 `transfer_queue.json` 中（可能是带签名的临时链接），但不会出现在日志、错误消息或 IPC 新增字段里；文件位于用户应用数据目录。

## 6. 上传恢复语义

`AppState::init` 中：`QueueStore::open` → `uploads.attach_queue_store` → `uploads.restore_from_queue_store()`（在 `spawn_scheduler` 之前），随后 `install_app` 启动调度器。

`recover_upload_task`（纯函数）映射：

| 持久状态 | 恢复后 | 处理 |
| --- | --- | --- |
| `running` | `queued` | aria2/上传运行态不能跨进程保持；`transferred_bytes = 0`、`speed_bps = 0`；`part_done` 为空、`session = None`、`inflight = 0`（`part infra` 为内存态，远端 upload session 已失效），由调度器重新走完整分片上传；不伪报已完成 |
| `queued` | `queued` | 同上，自动续传 |
| `paused` | `paused` | 保持暂停语义；进度归零、清空错误；不自动启动，用户点恢复后从 0 重新上传 |
| `failed` | `failed` | 保留（脱敏后的）错误，不自动重试；可被用户手动 `retry`（重置后重新入队） |
| `canceled` | `canceled` | 不复活、不自动重启；保留可手动重试/清理 |
| `completed` | `completed` | `transferred_bytes = total`；历史保留（受 `max_history` 限制），不重新上传，可被 `clear_completed` 清理 |

- 空 `id`、空 `local_path` 或空 `remote_path` 的记录不恢复（`is_valid_persisted_upload`）。
- 恢复完成后若恢复了任务，立即 `Persist(Now)` 把归一化后的状态写回，避免下次启动重复套用旧的 `running`/进度。
- `UploadManager` 落盘钩子：`enqueue`、`set_status_internal`（暂停/恢复/取消/进入 running）、`finish_status`、`retry`、`clear_completed`、`restore_from_queue_store` → `Now`；分片成功、`emit_progress_throttled` → `Throttled`。`clear_completed` 只移除 Completed/Failed/Canceled（Paused 等未完成保留）。

## 7. 下载恢复语义

`Aria2Manager::start_locked` 在 aria2 RPC ready、状态置为 Running、启动轮询之后调用 `recover_after_ready`。恢复期间 `recovering = true`：轮询跳过、`collect_and_compare` 抑制事件与落盘，恢复完成后置 `recovering = false`、统一 `refresh_and_emit()` 并 `persist_downloads(Now)` 一次（不会为每个归档任务派发假完成事件）。

`plan_download_recovery`（纯函数）映射：

| 持久状态 | 动作 | 细节 |
| --- | --- | --- |
| `active` / `waiting` | `Readd { paused: false }` | 用持久化元数据重新 `addUri`（`out`、`dir`、`continue=true`、`auto-file-renaming=false`、`allow-overwrite = !<out>.aria2 存在`），已存在 `.aria2` 控制文件时 aria2 续传 |
| `paused`（或 `paused: true`） | `Readd { paused: true }` | 以 `pause: "true"` 添加并保持暂停，不消耗流量；用户恢复后继续/续传 |
| `complete` | `Archive { Complete }` | 仅重建历史展示（`progress=1`、`completed=total`、`speed=0`），不重新下载、不产生完成事件 |
| `error` | `Archive { Error }` | 保留 `errorCode` /（脱敏后的）`errorMessage`；可点击重试（`retry_download` 需要 `metas` 中有条目，恢复时为归档条目补回 `metas`） |
| `removed` | `Drop` | 直接丢弃，不复活 |

恢复实现要点（`recover_from_store`）：

- 先查询当前运行 aria2 仍认识的 GID（`live_aria2_gids`，active/waiting/stopped）。`metas` 只保留存活 GID 的条目；持久队列中 GID 仍存活的条目跳过（不重复添加），用于「引擎已在运行时再次调用 `recover_incomplete`」的幂等场景。进程重启后旧 GID 必然全部失效，因此不会命中。
- 云盘（`source_kind = cloud`）未完成任务：若已登录，先 `client.init_hosts()`，用持久化的 `cloud_item`（缺失时用 `remote_path` 调 `client.resolve`）与 `cloud_domain` 调 `download_url_for` 换新直链；失败则回退持久化的 `url`。`url` 为空且无法刷新 → 归档为可见的 Error 任务（`ERR_TASK_START_FAILED`），保留原元数据以便用户重试。
- 重新 `add_with_meta` 成功：`metas` 记录新 GID（`add_with_meta` 内部插入），若新 GID ≠ 旧 GID 移除旧键。失败：以旧 GID 合成可见的 Error 归档任务并保留 `metas`，用户可点重试。
- 归档历史保存在 `Aria2Manager.archived`，`collect_and_compare` 把不在 aria2 列表中的归档条目合回任务视图（去重按 GID），并按 `created_at` 倒序；`remove_gid`、`replace_retry` 会同步从 `archived` 移除。归档历史随每次快照一起落盘，重启后由持久队列重建。
- 正常轮询中：任务集合变化或 `force_emit` 时派发 `download://updated`；状态或数量变化 → `Persist(Now)`，仅进度/速度变化 → `Persist(Throttled)`（`collect_and_compare` 内比较新旧任务状态）。
- `restart`（手动重启/自动恢复）：先 `persist_downloads(Now)` 固化当前视图（含暂停意图、进度、归档历史），停止旧进程、清空 `tasks`/`archived`，再走 `start_locked` 基于存储恢复；未接入 store 时退回旧的内存 `collect_resumables_with_paused` 兜底（`restart_fallback`）。
- 退出保护：`shutdown_clean` 先 `persist_downloads(Now)`；若本次启动 aria2 从未成功就绪（内存视图为空且未完成首次恢复，`queue_hydrated = false`），`persist_downloads` 拒绝写入空快照，避免启动瞬间退出/引擎启动失败后退出把磁盘上待恢复的下载队列清空。
- `apply_download_settings` 与 `restart` 都会更新 `last_settings`，供自动重启沿用最新限速/并发设置；恢复的 `addUri` 沿用原任务的 `dir`/`out`，全局并发/限速由 aria2 启动参数与全局选项保持。
- 若 shell/多进程同时运行同一数据目录，当前实现仍是单进程窗口（见 §9）。

## 8. F16（跨进程队列共享）扩展点

存储层已按可复用 API 设计：

```rust
let (store, report) = QueueStore::open_with_options(path, QueueStoreOptions {
    min_progress_interval_ms, lock_timeout_ms, max_history });
store.snapshot() -> QueueState;          // 内存最新完整状态（含 revision）
store.revision() -> u64;
store.replace_uploads(Vec<PersistedUpload>, PersistUrgency) -> Result<bool, String>;   // 写一个分区
store.replace_downloads(Vec<PersistedDownload>, PersistUrgency) -> Result<bool, String>;
store.update_all(|state: &mut QueueState| { … }, PersistUrgency) -> Result<bool, String>; // 通用合并钩子
store.flush_pending() -> Result<bool, String>;          // 刷未落盘脏区
store.refresh_from_disk() -> Result<Option<QueueState>, String>; // 感知其他进程更新的 revision（无脏区时）
store.spawn_flush_task();                                // 后台兜底刷盘
```

- **跨进程锁**：`acquire_lock`（`share_mode(0)` / 锁文件）已实现，持锁期间完成「重读 → 按分区合并 → 原子写」；锁只在写盘期间持有，不长期占用。
- **最新状态检测**：每次写前重读磁盘并按 `revision` 判断是否为更新版本；`refresh_from_disk` 供读侧感知外部更新。外部 `revision` 更新且本实例无脏区时，下一次写盘会以磁盘为基线。
- **合并基础**：合并粒度是分区（`uploads` / `downloads`），同一分区内是整表快照替换（单写者）。F16 若新增共享分区，建议：在 `QueueState` 增加带 `#[serde(default)]` 的字段（v1 保持向后兼容，旧字段照常加载）、在 `DirtySections` 增加对应标志与 `replace_*` 方法，或在 `update_all` 中基于 `refresh_from_disk` 的最新状态做条目级合并后再写。若两个进程需要同时写同一分区，应先做条目级合并（如按 `id`/`gid` 取并集与时间戳新者），而不是让后写者整表覆盖。
- `UploadManager::attach_queue_store` / `restore_from_queue_store`、`Aria2Manager::attach_queue_store` / `persist_downloads` / `recover_incomplete` 是运行时的接入面；F16 若把队列搬入独立进程，可复用 `QueueStore` 与 `features::queue_recovery` 的纯函数，只替换 `attach_queue_store` 之后的 IPC/事件桥接。

## 9. 已知限制与未验证项

- 仅验证了单应用进程内的写入串行与多实例顺序合并（集成测试），**未做两个 GUI 进程同时写同一数据目录的真机压力验证**；Windows `share_mode(0)` 锁的跨进程互斥与超时路径由代码实现与锁竞争单测覆盖，非真机双开验证。
- 真实 aria2 进程重启恢复已用集成测试覆盖（本地慢速 HTTP 服务 + 两个/三个 `Aria2Manager` 实例依次启动同一 `QueueStore`）；**未在打包后的 Tauri GUI 中做真实「退出→重开」端到端**，云盘直链刷新（依赖真实 139 云盘登录态）未真机验证，测试中 `cloud` 源走「未登录回退持久化 URL」路径。
- 上传恢复为状态机/交互级验证（mock 传输/手动注入持久任务），未用真实 139 上传接口跨进程重启验证（远端 upload session 失效的前提正是据此按「清零重传」设计）。
- 历史裁剪在每次构建快照时执行（`prune_uploads` / `prune_downloads`），被裁掉的条目不会出现在磁盘；若用户把 `max_history` 设得极小，旧终态历史会丢失（可按需通过 `QueueStoreOptions` 调整）。
- 下载 `url` 以明文（含可能的签名参数）存于用户应用数据目录的 `transfer_queue.json`，属于恢复必需；日志与错误文本始终脱敏。

## 10. 测试

- 单元测试（`src-tauri/src/features/**` 内的 `#[cfg(test)]`）：`redact_*`、`prune_*`、`upload_recovery_matrix`、`valid_persisted_upload_requires_id_and_paths`、`download_recovery_matrix`、`only_cloud_downloads_need_signed_url_refresh`。
- 集成测试：`src-tauri/tests/queue_persistence_test.rs`（19 个用例）覆盖往返、6 类损坏/截断/缺版本、未知版本备份不覆盖、坏条目/重复条目跳过、读失败与恢复、写失败（只读目标）旧文件保留并可重试、并发写不丢更新、进度节流合并、双实例分区合并、拒写更高版本、脱敏（文件与日志）、历史上限、上传状态矩阵、`UploadManager` 入队/暂停/取消/重试/清空/恢复、恢复归一化与坏记录过滤、下载恢复映射、下载元数据持久化/脱敏/裁剪、退出前未恢复不丢队列、真实 aria2 重启续传/保持暂停/完成历史不复活/移除后不复活。
