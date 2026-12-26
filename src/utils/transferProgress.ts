import type { DownloadTask, TransferTask } from '../types/api';

/**
 * 状态栏展示用的传输进度汇总，语义与 Rust `features::taskbar_progress` 保持一致：
 * - 活动：上传 queued/running + 下载 active/waiting
 * - 暂停：上传 paused + 下载 paused
 * - 活动任务按总字节/已完成字节合并上下行计算「总进度」；无活动任务时单独显示暂停进度
 * - 终态任务（完成/失败/取消/移除）不计入
 * - 分母字节为 0 时百分比未知（不伪造 0%）
 */
export interface TransferProgressSummary {
  activeUploads: number;
  activeDownloads: number;
  pausedCount: number;
  activeCount: number;
  /** 活动任务的合并百分比；无活动任务时回退为暂停任务的百分比；无法计算时为 null。 */
  percent: number | null;
  /** 状态栏文案；空闲时 null（不显示）。 */
  label: string | null;
}

const UPLOAD_ACTIVE = new Set<TransferTask['status']>(['queued', 'running']);
const DOWNLOAD_ACTIVE = new Set<DownloadTask['status']>(['active', 'waiting']);

function clampPercent(done: number, total: number): number | null {
  if (!Number.isFinite(total) || total <= 0) return null;
  const d = Number.isFinite(done) ? Math.max(0, done) : 0;
  return Math.min(100, Math.max(0, Math.floor((d / total) * 100)));
}

function safeBytes(value: number): number {
  return Number.isFinite(value) && value > 0 ? value : 0;
}

/** 下载已完成字节：优先 completedBytes，缺失时回退到 progress × totalBytes，且不超过 total。 */
function downloadDone(t: DownloadTask): number {
  const total = safeBytes(t.totalBytes);
  if (total === 0) return 0;
  let done: number;
  if (Number.isFinite(t.completedBytes) && t.completedBytes > 0) {
    done = t.completedBytes;
  } else {
    const p = Number.isFinite(t.progress) ? Math.min(1, Math.max(0, t.progress)) : 0;
    done = total * p;
  }
  return Math.min(Math.max(0, done), total);
}

export function summarizeTransferProgress(
  uploads: readonly TransferTask[],
  downloads: readonly DownloadTask[],
): TransferProgressSummary {
  let activeUploads = 0;
  let activeDownloads = 0;
  let pausedCount = 0;
  let activeTotal = 0;
  let activeDone = 0;
  let pausedTotal = 0;
  let pausedDone = 0;

  for (const t of uploads) {
    const active = UPLOAD_ACTIVE.has(t.status);
    const paused = t.status === 'paused';
    if (!active && !paused) continue;
    const total = safeBytes(t.totalBytes);
    const done = total > 0 ? Math.min(safeBytes(t.transferredBytes), total) : 0;
    if (active) {
      activeUploads += 1;
      activeTotal += total;
      activeDone += done;
    } else {
      pausedCount += 1;
      pausedTotal += total;
      pausedDone += done;
    }
  }

  for (const t of downloads) {
    const active = DOWNLOAD_ACTIVE.has(t.status);
    const paused = t.status === 'paused';
    if (!active && !paused) continue;
    const total = safeBytes(t.totalBytes);
    const done = downloadDone(t);
    if (active) {
      activeDownloads += 1;
      activeTotal += total;
      activeDone += done;
    } else {
      pausedCount += 1;
      pausedTotal += total;
      pausedDone += done;
    }
  }

  const activeCount = activeUploads + activeDownloads;
  if (activeCount === 0 && pausedCount === 0) {
    return { activeUploads, activeDownloads, pausedCount, activeCount, percent: null, label: null };
  }

  const parts: string[] = [];
  if (activeUploads > 0) parts.push(`上传 ${activeUploads}`);
  if (activeDownloads > 0) parts.push(`下载 ${activeDownloads}`);
  if (pausedCount > 0) parts.push(`已暂停 ${pausedCount}`);

  let percent: number | null;
  if (activeCount > 0) {
    percent = clampPercent(activeDone, activeTotal);
    parts.push(percent === null ? '计算进度中' : `总进度 ${percent}%`);
  } else {
    percent = clampPercent(pausedDone, pausedTotal);
    parts.push(percent === null ? '已暂停' : `暂停进度 ${percent}%`);
  }

  return {
    activeUploads,
    activeDownloads,
    pausedCount,
    activeCount,
    percent,
    label: `传输：${parts.join(' · ')}`,
  };
}
