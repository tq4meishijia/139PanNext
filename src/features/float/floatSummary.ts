import type {
  DownloadEngineState,
  DownloadTask,
  TransferTask,
} from '../../types/api';
import { fmtSpeed } from '../../utils/format';

/** 悬浮窗只读摘要：由现有 list_transfers / list_downloads / get_status / 下载引擎状态推导，不新增统计接口。 */
export interface FloatMeterSummary {
  /** 上传：queued|running；下载：active|waiting */
  activeCount: number;
  /** 已暂停（可被「继续全部」恢复）的任务数 */
  pausedCount: number;
  speedBps: number;
  /** 0..100 的整数百分比；没有可计算的总字节时为 null */
  percent: number | null;
  /** 有活动任务但总量未知（显示流动进度条） */
  indeterminate: boolean;
  countLabel: string;
  percentLabel: string;
  speedLabel: string;
  tone: 'active' | 'paused' | 'idle';
}

export interface FloatSummary {
  loggedIn: boolean;
  /** 既无进行中、也无已暂停的任务 */
  isEmpty: boolean;
  canPauseAll: boolean;
  canResumeAll: boolean;
  uploads: FloatMeterSummary;
  downloads: FloatMeterSummary;
  totalActive: number;
  totalPaused: number;
  engineState: DownloadEngineState | null;
  /** 有下载任务但下载引擎未连接时的简短提示；正常为 null */
  engineWarning: string | null;
}

function num(v: unknown): number {
  const n = typeof v === 'number' ? v : Number(v);
  return Number.isFinite(n) && n > 0 ? n : 0;
}

function clamp01(v: unknown): number {
  const n = num(v);
  return n > 1 ? 1 : n;
}

/** 进度百分比：总量未知返回 null；有活动任务时不到 100% 不显示 100%。 */
function toPercent(done: number, total: number, active: boolean): number | null {
  if (!(total > 0)) return null;
  const raw = Math.max(0, Math.min(100, (done / total) * 100));
  const rounded = Math.round(raw);
  if (active) return Math.min(99, rounded);
  return rounded;
}

export function formatCountLabel(active: number, paused: number): string {
  const parts: string[] = [];
  if (active > 0) parts.push(`${active} 个进行中`);
  if (paused > 0) parts.push(`${paused} 个已暂停`);
  return parts.length ? parts.join(' · ') : '空闲';
}

function buildMeter(active: number, paused: number, speedBps: number, percent: number | null): FloatMeterSummary {
  const speedLabel = active > 0 ? fmtSpeed(speedBps) : '—';
  return {
    activeCount: active,
    pausedCount: paused,
    speedBps,
    percent,
    indeterminate: active > 0 && percent === null,
    countLabel: formatCountLabel(active, paused),
    percentLabel: percent === null ? '—' : `${percent}%`,
    speedLabel,
    tone: active > 0 ? 'active' : paused > 0 ? 'paused' : 'idle',
  };
}

/** 上传摘要：仅统计 queued/running（活动）与 paused（可继续）任务，已完成/失败/取消不计入。 */
export function summarizeUploads(tasks: TransferTask[] | null | undefined): FloatMeterSummary {
  let active = 0;
  let paused = 0;
  let speed = 0;
  let done = 0;
  let total = 0;
  for (const t of tasks ?? []) {
    if (!t) continue;
    const isActive = t.status === 'queued' || t.status === 'running';
    if (!isActive && t.status !== 'paused') continue;
    if (isActive) {
      active += 1;
      if (t.status === 'running') speed += num(t.speedBps);
    } else {
      paused += 1;
    }
    done += num(t.transferredBytes);
    total += num(t.totalBytes);
  }
  return buildMeter(active, paused, speed, toPercent(done, total, active > 0));
}

/** 下载摘要：active/waiting 为活动，paused 为可继续；优先用字节加权进度，总量未知时回退到任务进度均值。 */
export function summarizeDownloads(tasks: DownloadTask[] | null | undefined): FloatMeterSummary {
  let active = 0;
  let paused = 0;
  let speed = 0;
  let done = 0;
  let total = 0;
  let progressSum = 0;
  let progressCount = 0;
  for (const t of tasks ?? []) {
    if (!t) continue;
    const isActive = t.status === 'active' || t.status === 'waiting';
    if (!isActive && t.status !== 'paused') continue;
    if (isActive) {
      active += 1;
      if (t.status === 'active') speed += num(t.speedBps);
    } else {
      paused += 1;
    }
    done += num(t.completedBytes);
    total += num(t.totalBytes);
    progressSum += clamp01(t.progress);
    progressCount += 1;
  }
  let percent: number | null = null;
  if (total > 0) {
    percent = toPercent(done, total, active > 0);
  } else if (progressCount > 0 && progressSum > 0) {
    percent = toPercent(progressSum, progressCount, active > 0);
  }
  return buildMeter(active, paused, speed, percent);
}

const ENGINE_BAD_STATES: DownloadEngineState[] = ['error', 'disconnected', 'stopped'];

/** 汇总悬浮窗展示所需的全部信息。纯函数，便于 Vitest 覆盖空/未登录/异常/混合状态。 */
export function buildFloatSummary(
  uploads: TransferTask[] | null | undefined,
  downloads: DownloadTask[] | null | undefined,
  loggedIn: boolean,
  engineState: DownloadEngineState | null | undefined = null,
): FloatSummary {
  const uploadMeter = summarizeUploads(uploads);
  const downloadMeter = summarizeDownloads(downloads);
  const totalActive = uploadMeter.activeCount + downloadMeter.activeCount;
  const totalPaused = uploadMeter.pausedCount + downloadMeter.pausedCount;
  const hasDownloadWork = downloadMeter.activeCount + downloadMeter.pausedCount > 0;
  const engine = engineState ?? null;
  const engineWarning =
    loggedIn && hasDownloadWork && engine !== null && ENGINE_BAD_STATES.includes(engine)
      ? '下载引擎未连接，请打开主窗口查看'
      : null;
  return {
    loggedIn,
    isEmpty: totalActive + totalPaused === 0,
    canPauseAll: loggedIn && totalActive > 0,
    canResumeAll: loggedIn && totalPaused > 0,
    uploads: uploadMeter,
    downloads: downloadMeter,
    totalActive,
    totalPaused,
    engineState: engine,
    engineWarning,
  };
}
