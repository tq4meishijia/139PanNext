use std::sync::Arc;

use serde_json::{json, Value};

use super::{Aria2Manager, Aria2RpcClient};
use crate::features::queue_store::PersistUrgency;
use crate::types::{DownloadEngineState, DownloadStatus, DownloadSourceKind, DownloadTask, DownloadUpdatedPayload};
use crate::protocol::json_ext::{v_str, v_u64};

const TASK_KEYS: [&str; 9] = [
    "gid", "status", "totalLength", "completedLength", "downloadSpeed",
    "errorCode", "errorMessage", "dir", "files",
];

impl Aria2Manager {
    pub async fn refresh_now(&self) {
        if let Ok(rpc) = self.rpc().await {
            let _ = self.collect_and_compare(&rpc, false).await;
        }
    }

    pub async fn refresh_and_emit(&self) {
        if let Ok(rpc) = self.rpc().await {
            let _ = self.collect_and_compare(&rpc, true).await;
        }
    }

    pub(crate) async fn poll_tick(self: &Arc<Self>, rpc: &Arc<Aria2RpcClient>) {
        // 旧引擎世代遗留的轮询任务（重启/重新拉起后尚未退出）不得对新引擎的 Running 状态触发自动重启。
        if !self.is_current_rpc(rpc).await {
            return;
        }
        // F02：队列恢复进行中跳过本轮轮询，避免中间态与恢复后的统一刷新/落盘交错。
        if self.recovering.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        match self.collect_and_compare(rpc, false).await {
            Ok(_) => {
                self.auto_restart_failures.store(0, std::sync::atomic::Ordering::SeqCst);
            }
            Err(e) => {
                let current = self.get_status();
                if current.state == DownloadEngineState::Running && e.contains("无法连接 aria2") {
                    // collect_and_compare 期间若有新引擎世代接管（重启/重新拉起），旧轮询不得改动新引擎状态。
                    if !self.set_status_if_current(rpc, DownloadEngineState::Disconnected, "aria2 引擎连接中断，正在尝试自动恢复...").await {
                        return;
                    }
                    let attempts = self.auto_restart_failures.load(std::sync::atomic::Ordering::SeqCst);
                    if attempts < 2 {
                        self.auto_restart_failures.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        tokio::time::sleep(std::time::Duration::from_millis(500 * (1 << attempts))).await;
                        // 等待期间若已有新引擎世代接管，放弃本次自动重启，避免清掉新引擎的 rpc 句柄。
                        if !self.is_current_rpc(rpc).await {
                            return;
                        }
                        let settings = self.last_settings.lock().clone();
                        if self.restart(&settings).await.is_ok() {
                            self.auto_restart_failures.store(0, std::sync::atomic::Ordering::SeqCst);
                            return;
                        } else {
                            let _ = self.set_status_if_current(rpc, DownloadEngineState::Error, "aria2 自动重启失败，请点击“重启引擎”").await;
                        }
                    } else {
                        let _ = self.set_status_if_current(rpc, DownloadEngineState::Error, "aria2 引擎多次自动重启失败，请点击“重启引擎”").await;
                    }
                }
            }
        }
    }

    async fn collect_and_compare(&self, rpc: &Arc<Aria2RpcClient>, force_emit: bool) -> Result<(), String> {
        let keys: Vec<Value> = TASK_KEYS.iter().map(|s| json!(s)).collect();
        let calls = vec![
            ("tellActive", vec![json!(keys)]),
            ("tellWaiting", vec![json!(0), json!(300), json!(keys)]),
            ("tellStopped", vec![json!(0), json!(100), json!(keys)]),
            ("getGlobalStat", vec![]),
        ];
        let res = rpc.multicall(&calls).await?;
        if res.len() < 4 {
            return Err("aria2 multicall 返回结果数量不足".into());
        }
        let global_speed = res.get(3).and_then(|v| v.get("downloadSpeed")).map(|v| v_u64(Some(v))).unwrap_or(0);
        self.global_speed_bps.store(global_speed, std::sync::atomic::Ordering::SeqCst);

        let empty_arr = Vec::new();
        let active = res[0].as_array().unwrap_or(&empty_arr);
        let waiting = res[1].as_array().unwrap_or(&empty_arr);
        let stopped = res[2].as_array().unwrap_or(&empty_arr);
        let metas = self.metas.lock().clone();
        let old_tasks = self.tasks.lock().clone();
        let mut tasks = build_tasks(active, waiting, stopped, &metas, &old_tasks);
        // F02：把已归档（Complete/Error 且已不在 aria2 列表）的历史任务合回视图，避免被覆盖丢失。
        {
            let archived = self.archived.lock().clone();
            for a in archived {
                if !tasks.iter().any(|t| t.gid == a.gid) {
                    tasks.push(a);
                }
            }
        }
        tasks.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.gid.cmp(&a.gid)));
        let changed = tasks != old_tasks;
        let status_changed = tasks.len() != old_tasks.len()
            || tasks
                .iter()
                .any(|t| old_tasks.iter().find(|o| o.gid == t.gid).map(|o| o.status != t.status).unwrap_or(true));
        *self.tasks.lock() = tasks.clone();
        // 恢复期间不派发中间态事件、不落盘；恢复完成后由 recover_after_ready 统一 refresh_and_emit。
        let recovering = self.recovering.load(std::sync::atomic::Ordering::SeqCst);
        if !recovering && (changed || force_emit) {
            if let Some(app) = self.app_ref() {
                use tauri::Emitter;
                let _ = app.emit("download://updated", DownloadUpdatedPayload { tasks });
            }
        }
        if !recovering && (changed || force_emit) {
            self.persist_downloads(if status_changed { PersistUrgency::Now } else { PersistUrgency::Throttled });
        }
        Ok(())
    }
}

pub fn build_tasks(
    active: &[Value],
    waiting: &[Value],
    stopped: &[Value],
    metas: &std::collections::HashMap<String, super::DownloadMeta>,
    old_tasks: &[DownloadTask],
) -> Vec<DownloadTask> {
    let mut result_list = Vec::with_capacity(active.len() + waiting.len() + stopped.len());
    for item in active.iter().chain(waiting.iter()).chain(stopped.iter()) {
        let gid = v_str(item.get("gid"));
        if gid.is_empty() { continue; }
        let raw_status = v_str(item.get("status"));
        let status = match raw_status.as_str() {
            "active" => DownloadStatus::Active,
            "waiting" => DownloadStatus::Waiting,
            "paused" => DownloadStatus::Paused,
            "complete" => DownloadStatus::Complete,
            "error" => DownloadStatus::Error,
            "removed" => DownloadStatus::Removed,
            _ => DownloadStatus::Waiting,
        };
        let total_bytes = v_u64(item.get("totalLength"));
        let completed_bytes = v_u64(item.get("completedLength"));
        let speed_bps = if status == DownloadStatus::Complete { 0 } else { v_u64(item.get("downloadSpeed")) };
        let progress = if total_bytes > 0 {
            (completed_bytes as f64 / total_bytes as f64).clamp(0.0, 1.0)
        } else if status == DownloadStatus::Complete {
            1.0
        } else {
            0.0
        };
        let dir = v_str(item.get("dir"));
        let file_path = item.get("files").and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .map(|f| v_str(f.get("path")))
            .unwrap_or_default();
        let out_name = if !file_path.is_empty() {
            file_path.rsplit(['\\', '/']).find(|s| !s.is_empty()).unwrap_or("").to_string()
        } else {
            String::new()
        };
        let meta = metas.get(&gid);
        let fallback_out = old_tasks.iter().find(|t| t.gid == gid).map(|t| t.out.clone()).unwrap_or_default();
        let out = if out_name.is_empty() {
            if !fallback_out.is_empty() { fallback_out } else { meta.map(|m| m.out.clone()).unwrap_or_else(|| gid.clone()) }
        } else {
            out_name
        };
        let name = if out.is_empty() { format!("任务 {gid}") } else { out.clone() };
        let err_code_str = v_str(item.get("errorCode"));
        let (error_code, error_message) = if status == DownloadStatus::Error || (!err_code_str.is_empty() && err_code_str != "0") {
            let code = if err_code_str.is_empty() { "0".to_string() } else { err_code_str };
            let mapped = super::errors::map_aria2_error(&code, &v_str(item.get("errorMessage")));
            (Some(code), Some(mapped))
        } else {
            (None, None)
        };
        let (source_kind, remote_path, created_at) = if let Some(m) = meta {
            (m.source_kind, m.remote_path.clone(), m.created_at_ms)
        } else if let Some(prev) = old_tasks.iter().find(|t| t.gid == gid) {
            (prev.source_kind, prev.remote_path.clone(), prev.created_at)
        } else {
            (DownloadSourceKind::Url, None, crate::protocol::now_ms())
        };
        result_list.push(DownloadTask {
            gid, name, status, progress,
            total_bytes, completed_bytes, speed_bps,
            error_code, error_message,
            dir: if dir.is_empty() { meta.map(|m| m.dir.clone()).unwrap_or_default() } else { dir },
            out,
            source_kind, remote_path,
            created_at,
        });
    }
    result_list
}
