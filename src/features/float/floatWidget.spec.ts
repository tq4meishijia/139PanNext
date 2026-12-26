import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { DownloadEngineState, DownloadTask, TransferTask } from '../../types/api';
import {
  FLOAT_POLL_MS,
  createFloatController,
  createFloatMainController,
  humanizeError,
  normalizeMainSection,
  type FloatDeps,
  type FloatMainSection,
  type FloatOpenMainPayload,
  type FloatWindowState,
} from './floatController';
import {
  buildFloatSummary,
  formatCountLabel,
  summarizeDownloads,
  summarizeUploads,
} from './floatSummary';
import { resolveAppMode } from './mode';

// ============================================================
// 测试夹具
// ============================================================

function upload(over: Partial<TransferTask> = {}): TransferTask {
  return {
    id: 'u1',
    kind: 'upload',
    name: 'a.bin',
    localPath: 'C:/tmp/a.bin',
    remotePath: '/a.bin',
    totalBytes: 1000,
    transferredBytes: 0,
    status: 'running',
    error: null,
    speedBps: 0,
    createdAt: 1,
    updatedAt: 1,
    ...over,
  };
}

function download(over: Partial<DownloadTask> = {}): DownloadTask {
  return {
    gid: 'g1',
    name: 'b.bin',
    status: 'active',
    progress: 0,
    totalBytes: 1000,
    completedBytes: 0,
    speedBps: 0,
    errorCode: null,
    errorMessage: null,
    dir: 'C:/tmp',
    out: 'b.bin',
    sourceKind: 'url',
    remotePath: null,
    createdAt: 1,
    ...over,
  };
}

async function flush(times = 16): Promise<void> {
  for (let i = 0; i < times; i += 1) {
    await Promise.resolve();
  }
}

function deferred<T>() {
  let resolveFn!: (value: T) => void;
  let rejectFn!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolveFn = res;
    rejectFn = rej;
  });
  return { promise, resolve: resolveFn, reject: rejectFn };
}

const DEFAULT_FLOAT_STATE: FloatWindowState = { enabled: false, visible: false, lastError: null };

interface BackendOptions {
  uploads?: TransferTask[];
  downloads?: DownloadTask[];
  loggedIn?: boolean;
  engine?: DownloadEngineState | null;
  floatState?: FloatWindowState;
  failUploads?: string | null;
  failDownloads?: string | null;
  failStatus?: string | null;
  failEngine?: boolean;
}

type Handler = (args?: Record<string, unknown>) => unknown;

/**
 * 模拟 Tauri 后端：记录 invoke 调用与 event 监听；测试可改 data.* 制造状态变化/故障，
 * 或直接覆盖 handlers[cmd] 注入延迟/错误/自定义返回。
 */
function createBackend(opts: BackendOptions = {}) {
  const data = {
    uploads: opts.uploads ?? ([] as TransferTask[]),
    downloads: opts.downloads ?? ([] as DownloadTask[]),
    loggedIn: opts.loggedIn ?? true,
    engine: (opts.engine === undefined ? 'running' : opts.engine) as DownloadEngineState | null,
    failUploads: (opts.failUploads ?? null) as string | null,
    failDownloads: (opts.failDownloads ?? null) as string | null,
    failStatus: (opts.failStatus ?? null) as string | null,
    failEngine: opts.failEngine ?? false,
    floatState: { ...(opts.floatState ?? DEFAULT_FLOAT_STATE) },
  };

  const calls: Array<{ cmd: string; args?: Record<string, unknown> }> = [];
  const listeners = new Map<string, Set<(payload: unknown) => void>>();
  const unlistened: string[] = [];

  const handlers: Record<string, Handler | undefined> = {
    list_transfers: () => {
      if (data.failUploads) throw new Error(data.failUploads);
      return data.uploads;
    },
    list_downloads: () => {
      if (data.failDownloads) throw new Error(data.failDownloads);
      return data.downloads;
    },
    get_status: () => {
      if (data.failStatus) throw new Error(data.failStatus);
      return { loggedIn: data.loggedIn };
    },
    get_download_engine_status: () => {
      if (data.failEngine) throw new Error('ERR_DOWNLOAD_ENGINE:引擎尚未启动');
      if (data.engine === null) throw new Error('ERR_DOWNLOAD_ENGINE:引擎尚未启动');
      return { state: data.engine, message: '', updatedAtMs: 0 };
    },
    float_pause_all: () => ({ uploadsChanged: 1, downloadsControlSent: true, errors: [] }),
    float_resume_all: () => ({ uploadsChanged: 1, downloadsControlSent: true, errors: [] }),
    float_open_main: () => undefined,
    float_start_drag: () => undefined,
    float_get_state: () => ({ ...data.floatState }),
    float_set_enabled: (args) => {
      const enabled = args?.enabled === true;
      data.floatState = { enabled, visible: enabled, lastError: null };
      return { ...data.floatState };
    },
  };

  const invokeMock = vi.fn(async (cmd: string, args?: Record<string, unknown>): Promise<unknown> => {
    calls.push({ cmd, args });
    const handler = handlers[cmd];
    if (!handler) throw new Error(`unexpected command: ${cmd}`);
    return handler(args);
  });

  const listenMock = vi.fn(
    async (event: string, handler: (payload: unknown) => void): Promise<() => void> => {
      let set = listeners.get(event);
      if (!set) {
        set = new Set();
        listeners.set(event, set);
      }
      set.add(handler);
      return () => {
        if (set && set.delete(handler)) unlistened.push(event);
      };
    },
  );

  const deps: FloatDeps = {
    invoke: invokeMock as unknown as FloatDeps['invoke'],
    listen: listenMock as unknown as FloatDeps['listen'],
  };

  function emit(event: string, payload?: unknown): void {
    for (const handler of [...(listeners.get(event) ?? [])]) handler(payload);
  }

  function callsOf(cmd: string) {
    return calls.filter((c) => c.cmd === cmd);
  }

  function listenerCount(event: string): number {
    return listeners.get(event)?.size ?? 0;
  }

  return { data, calls, deps, handlers, invokeMock, listenMock, emit, callsOf, listenerCount, unlistened };
}

afterEach(() => {
  vi.useRealTimers();
});

// ============================================================
// 1. 运行模式解析（main.ts 挂载依据）
// ============================================================

describe('resolveAppMode：按 ?mode=float 或 /float 路径切换悬浮窗', () => {
  it('查询参数 mode=float 进入悬浮窗（忽略大小写、空白与其它参数）', () => {
    expect(resolveAppMode('?mode=float')).toBe('float');
    expect(resolveAppMode('?mode=FLOAT&theme=dark')).toBe('float');
    expect(resolveAppMode('?foo=1&mode=%20float%20')).toBe('float');
    expect(resolveAppMode('mode=float', '/index.html')).toBe('float');
  });

  it('路径 /float、/float/、/float.html 及其子路径进入悬浮窗', () => {
    expect(resolveAppMode('', '/float')).toBe('float');
    expect(resolveAppMode('', '/float/')).toBe('float');
    expect(resolveAppMode('', '/float.html')).toBe('float');
    expect(resolveAppMode('', '/preview/float')).toBe('float');
    expect(resolveAppMode('', '/float\\')).toBe('float');
  });

  it('默认与其它取值一律进入主工作台，不误伤主窗口', () => {
    expect(resolveAppMode('')).toBe('main');
    expect(resolveAppMode('', '/')).toBe('main');
    expect(resolveAppMode('', '/index.html')).toBe('main');
    expect(resolveAppMode('?mode=main')).toBe('main');
    expect(resolveAppMode('?mode=floating')).toBe('main');
    expect(resolveAppMode('?mode=floaty', '/floaty')).toBe('main');
    expect(resolveAppMode('', '/float.html.bak')).toBe('main');
    expect(resolveAppMode('?mode=float', '/floaty')).toBe('float');
  });
});

// ============================================================
// 2. 摘要格式化（空 / 活动 / 暂停 / 未知总量 / 引擎异常）
// ============================================================

describe('formatCountLabel / summarizeUploads：上传摘要', () => {
  it('数量文案覆盖空闲、仅活动、仅暂停与混合', () => {
    expect(formatCountLabel(0, 0)).toBe('空闲');
    expect(formatCountLabel(2, 0)).toBe('2 个进行中');
    expect(formatCountLabel(0, 3)).toBe('3 个已暂停');
    expect(formatCountLabel(2, 1)).toBe('2 个进行中 · 1 个已暂停');
  });

  it('无任务或仅有终态任务时为空闲：无速度、无百分比、无 indeterminate', () => {
    const empty = summarizeUploads([]);
    expect(empty).toMatchObject({
      activeCount: 0,
      pausedCount: 0,
      speedBps: 0,
      percent: null,
      indeterminate: false,
      countLabel: '空闲',
      percentLabel: '—',
      speedLabel: '—',
      tone: 'idle',
    });
    const done = summarizeUploads([
      upload({ status: 'completed', transferredBytes: 1000, totalBytes: 1000, speedBps: 999 }),
      upload({ id: 'u2', status: 'failed', transferredBytes: 10, totalBytes: 1000, speedBps: 999 }),
      upload({ id: 'u3', status: 'canceled', transferredBytes: 10, totalBytes: 1000, speedBps: 999 }),
    ]);
    expect(done.tone).toBe('idle');
    expect(done.activeCount).toBe(0);
    expect(done.pausedCount).toBe(0);
    expect(done.percent).toBeNull();
    expect(done.speedLabel).toBe('—');
  });

  it('running 速度求和、queued 计入活动、paused 计入可继续，终态不计入进度', () => {
    const s = summarizeUploads([
      upload({ id: 'u1', status: 'running', transferredBytes: 500, totalBytes: 1000, speedBps: 2048 }),
      upload({ id: 'u2', status: 'queued', transferredBytes: 0, totalBytes: 1000 }),
      upload({ id: 'u3', status: 'running', transferredBytes: 0, totalBytes: 1000, speedBps: 1024 }),
      upload({ id: 'u4', status: 'paused', transferredBytes: 100, totalBytes: 1000 }),
      upload({ id: 'u5', status: 'completed', transferredBytes: 9999, totalBytes: 9999, speedBps: 9999 }),
    ]);
    expect(s.activeCount).toBe(3);
    expect(s.pausedCount).toBe(1);
    expect(s.speedBps).toBe(3072);
    // (500+100) / (1000+1000+1000+1000) = 15%
    expect(s.percent).toBe(15);
    expect(s.percentLabel).toBe('15%');
    expect(s.speedLabel).toBe('3.0 KB/s');
    expect(s.countLabel).toBe('3 个进行中 · 1 个已暂停');
    expect(s.tone).toBe('active');
    expect(s.indeterminate).toBe(false);
  });

  it('有活动任务时进度封顶 99%，全部暂停时才允许显示 100% / 空闲 tone', () => {
    const almost = summarizeUploads([upload({ status: 'running', transferredBytes: 999.9, totalBytes: 1000 })]);
    expect(almost.percent).toBe(99);
    expect(almost.percentLabel).toBe('99%');
    const pausedDone = summarizeUploads([upload({ status: 'paused', transferredBytes: 1000, totalBytes: 1000 })]);
    expect(pausedDone.percent).toBe(100);
    expect(pausedDone.tone).toBe('paused');
    expect(pausedDone.speedLabel).toBe('—');
    expect(pausedDone.countLabel).toBe('1 个已暂停');
  });

  it('总量未知时有活动任务 → indeterminate 流动条与 “—”；异常数值不产生 NaN', () => {
    const s = summarizeUploads([
      upload({ id: 'u1', status: 'running', transferredBytes: 0, totalBytes: 0, speedBps: Number.NaN }),
      upload({ id: 'u2', status: 'queued', transferredBytes: Number.POSITIVE_INFINITY, totalBytes: -5 }),
    ]);
    expect(s.indeterminate).toBe(true);
    expect(s.percent).toBeNull();
    expect(s.percentLabel).toBe('—');
    expect(s.speedBps).toBe(0);
    expect(s.speedLabel).toBe('—');
    expect(Number.isNaN(s.percent as number)).toBe(false);
  });

  it('空值输入安全返回空闲摘要', () => {
    expect(summarizeUploads(null).tone).toBe('idle');
    expect(summarizeUploads(undefined).tone).toBe('idle');
  });
});

describe('summarizeDownloads：下载摘要', () => {
  it('active/waiting 为活动、paused 为可继续；complete/error/removed 忽略', () => {
    const s = summarizeDownloads([
      download({ gid: 'g1', status: 'active', completedBytes: 100, totalBytes: 1000, speedBps: 1048576 }),
      download({ gid: 'g2', status: 'waiting', completedBytes: 0, totalBytes: 3000, speedBps: 999999 }),
      download({ gid: 'g3', status: 'paused', completedBytes: 0, totalBytes: 1000 }),
      download({ gid: 'g4', status: 'complete', completedBytes: 5000, totalBytes: 5000, speedBps: 500 }),
      download({ gid: 'g5', status: 'error', completedBytes: 10, totalBytes: 1000 }),
      download({ gid: 'g6', status: 'removed', completedBytes: 10, totalBytes: 1000 }),
    ]);
    expect(s.activeCount).toBe(2);
    expect(s.pausedCount).toBe(1);
    expect(s.speedBps).toBe(1048576);
    expect(s.speedLabel).toBe('1.0 MB/s');
    // 字节加权：100 / 5000 = 2%；进度均值回退不参与（total>0）
    expect(s.percent).toBe(2);
    expect(s.percentLabel).toBe('2%');
    expect(s.countLabel).toBe('2 个进行中 · 1 个已暂停');
    expect(s.tone).toBe('active');
    expect(s.indeterminate).toBe(false);
  });

  it('总量未知时回退到 progress 均值，并受 99% 封顶约束', () => {
    const s = summarizeDownloads([
      download({ gid: 'g1', status: 'active', progress: 0.6, completedBytes: 0, totalBytes: 0 }),
      download({ gid: 'g2', status: 'waiting', progress: 0.2, completedBytes: 0, totalBytes: 0 }),
      download({ gid: 'g3', status: 'active', progress: 1.5, completedBytes: 0, totalBytes: 0 }),
    ]);
    // clamp: 0.6 + 0.2 + 1.0 = 1.8 / 3 = 0.6 → 60%
    expect(s.percent).toBe(60);
    expect(s.indeterminate).toBe(false);
    const allDone = summarizeDownloads([
      download({ gid: 'g1', status: 'active', progress: 1, completedBytes: 0, totalBytes: 0 }),
    ]);
    expect(allDone.percent).toBe(99);
  });

  it('没有任何进度信息时为 indeterminate；仅 paused 时 tone=paused 且速度为 “—”', () => {
    const waiting = summarizeDownloads([download({ status: 'waiting', progress: 0, completedBytes: 0, totalBytes: 0 })]);
    expect(waiting.indeterminate).toBe(true);
    expect(waiting.percent).toBeNull();
    expect(waiting.percentLabel).toBe('—');
    expect(waiting.speedLabel).toBe('—');
    const paused = summarizeDownloads([
      download({ status: 'paused', progress: 0.5, completedBytes: 50, totalBytes: 100, speedBps: 123 }),
    ]);
    expect(paused.tone).toBe('paused');
    expect(paused.percent).toBe(50);
    expect(paused.speedBps).toBe(0);
    expect(paused.speedLabel).toBe('—');
    expect(paused.activeCount).toBe(0);
    expect(paused.pausedCount).toBe(1);
  });
});

describe('buildFloatSummary：汇总、操作可用性与引擎告警', () => {
  const mixedUploads = [
    upload({ id: 'u1', status: 'running', transferredBytes: 100, totalBytes: 1000 }),
    upload({ id: 'u2', status: 'paused', transferredBytes: 0, totalBytes: 1000 }),
  ];
  const mixedDownloads = [download({ gid: 'g1', status: 'active', completedBytes: 300, totalBytes: 1000, progress: 0.3 })];

  it('统计活动/暂停总数并给出暂停、继续可用性', () => {
    const s = buildFloatSummary(mixedUploads, mixedDownloads, true, 'running');
    expect(s.loggedIn).toBe(true);
    expect(s.isEmpty).toBe(false);
    expect(s.totalActive).toBe(2);
    expect(s.totalPaused).toBe(1);
    expect(s.canPauseAll).toBe(true);
    expect(s.canResumeAll).toBe(true);
    // 上传：(100 + 0) / (1000 + 1000) = 5%（暂停任务的总量仍计入分母）
    expect(s.uploads.percentLabel).toBe('5%');
    expect(s.downloads.percentLabel).toBe('30%');
    expect(s.engineWarning).toBeNull();
  });

  it('全部暂停：不可暂停、可继续；全部活动：不可继续、可暂停', () => {
    const pausedOnly = buildFloatSummary([upload({ status: 'paused', totalBytes: 100 })], [], true, 'running');
    expect(pausedOnly.canPauseAll).toBe(false);
    expect(pausedOnly.canResumeAll).toBe(true);
    expect(pausedOnly.isEmpty).toBe(false);
    const activeOnly = buildFloatSummary([], [download({ status: 'active' })], true, 'running');
    expect(activeOnly.canPauseAll).toBe(true);
    expect(activeOnly.canResumeAll).toBe(false);
  });

  it('无任务时为空：两个操作均不可用', () => {
    const s = buildFloatSummary([], [], true, 'running');
    expect(s.isEmpty).toBe(true);
    expect(s.canPauseAll).toBe(false);
    expect(s.canResumeAll).toBe(false);
    expect(s.uploads.tone).toBe('idle');
    expect(s.downloads.tone).toBe('idle');
  });

  it('登录失效：即使存在任务也不允许操作，loggedIn=false', () => {
    const s = buildFloatSummary(mixedUploads, mixedDownloads, false, 'error');
    expect(s.loggedIn).toBe(false);
    expect(s.canPauseAll).toBe(false);
    expect(s.canResumeAll).toBe(false);
    expect(s.engineWarning).toBeNull();
  });

  it('下载引擎异常只在“已登录 + 有下载工作 + 状态异常”时给出提示', () => {
    for (const st of ['error', 'disconnected', 'stopped'] as DownloadEngineState[]) {
      expect(buildFloatSummary(mixedUploads, mixedDownloads, true, st).engineWarning).toContain('下载引擎未连接');
    }
    for (const st of ['starting', 'running'] as DownloadEngineState[]) {
      expect(buildFloatSummary(mixedUploads, mixedDownloads, true, st).engineWarning).toBeNull();
    }
    expect(buildFloatSummary(mixedUploads, mixedDownloads, true, null).engineWarning).toBeNull();
    // 只有上传任务时下载引擎异常不影响摘要
    expect(buildFloatSummary(mixedUploads, [], true, 'error').engineWarning).toBeNull();
    // 只有已完成下载（不属于“下载工作”）也不告警
    expect(
      buildFloatSummary(mixedUploads, [download({ status: 'complete' })], true, 'error').engineWarning,
    ).toBeNull();
    // 仅暂停的下载仍算下载工作
    expect(
      buildFloatSummary([], [download({ status: 'paused', progress: 0.5 })], true, 'error').engineWarning,
    ).toContain('下载引擎未连接');
  });
});

// ============================================================
// 3. 悬浮窗控制器（mock invoke / listen）
// ============================================================

const EXPECTED_EVENTS = [
  'transfer://updated',
  'download://updated',
  'download://status',
  'login://status',
  'float://state',
];

describe('createFloatController：初始化、监听与轮询', () => {
  it('初始化先注册 5 类事件监听再拉取快照，并生成摘要', async () => {
    const backend = createBackend({
      uploads: [upload({ status: 'running', transferredBytes: 500, totalBytes: 1000, speedBps: 2048 })],
      downloads: [download({ status: 'active', completedBytes: 100, totalBytes: 1000, speedBps: 1024 })],
      engine: 'running',
    });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();

    expect(backend.listenMock.mock.calls.map((c) => c[0])).toEqual(EXPECTED_EVENTS);
    expect(backend.callsOf('list_transfers')).toHaveLength(1);
    expect(backend.callsOf('list_downloads')).toHaveLength(1);
    expect(backend.callsOf('get_status')).toHaveLength(1);
    expect(backend.callsOf('get_download_engine_status')).toHaveLength(1);

    expect(ctrl.state.loading).toBe(false);
    expect(ctrl.state.loaded).toBe(true);
    expect(ctrl.state.error).toBeNull();
    expect(ctrl.state.busy).toBeNull();
    expect(ctrl.state.summary.loggedIn).toBe(true);
    expect(ctrl.state.summary.isEmpty).toBe(false);
    expect(ctrl.state.summary.uploads.percentLabel).toBe('50%');
    expect(ctrl.state.summary.uploads.speedLabel).toBe('2.0 KB/s');
    expect(ctrl.state.summary.downloads.percentLabel).toBe('10%');
    expect(ctrl.state.summary.downloads.speedLabel).toBe('1.0 KB/s');
    expect(ctrl.state.summary.canPauseAll).toBe(true);
    expect(ctrl.state.summary.canResumeAll).toBe(false);

    ctrl.dispose();
    expect(backend.listenerCount('transfer://updated')).toBe(0);
    expect(backend.unlistened).toHaveLength(EXPECTED_EVENTS.length);
  });

  it('重复 init 不会创建重复监听或重复拉取', async () => {
    const backend = createBackend();
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await Promise.all([ctrl.init(), ctrl.init()]);
    await ctrl.init();

    expect(backend.listenMock).toHaveBeenCalledTimes(5);
    for (const ev of EXPECTED_EVENTS) expect(backend.listenerCount(ev)).toBe(1);
    expect(backend.callsOf('list_transfers')).toHaveLength(1);
    ctrl.dispose();
  });

  it('transfer/download/login 事件到达后重新拉取最新快照（事件后必刷新）', async () => {
    const backend = createBackend();
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(ctrl.state.summary.isEmpty).toBe(true);
    expect(ctrl.state.summary.canPauseAll).toBe(false);

    backend.data.uploads = [upload({ status: 'running', transferredBytes: 250, totalBytes: 1000, speedBps: 512 })];
    backend.emit('transfer://updated', { task: backend.data.uploads[0] });
    await flush();
    expect(backend.callsOf('list_transfers')).toHaveLength(2);
    expect(ctrl.state.summary.isEmpty).toBe(false);
    expect(ctrl.state.summary.uploads.percentLabel).toBe('25%');

    backend.data.downloads = [download({ status: 'active', completedBytes: 500, totalBytes: 1000, speedBps: 2048 })];
    const downloadCallsBefore = backend.callsOf('list_downloads').length;
    backend.emit('download://updated', { tasks: backend.data.downloads });
    await flush();
    expect(backend.callsOf('list_downloads')).toHaveLength(downloadCallsBefore + 1);
    expect(ctrl.state.summary.downloads.percentLabel).toBe('50%');
    expect(ctrl.state.summary.downloads.speedLabel).toBe('2.0 KB/s');

    const statusCallsBefore = backend.callsOf('get_status').length;
    backend.data.loggedIn = false;
    backend.emit('login://status', { loggedIn: false });
    await flush();
    expect(backend.callsOf('get_status')).toHaveLength(statusCallsBefore + 1);
    expect(ctrl.state.summary.loggedIn).toBe(false);
    expect(ctrl.state.summary.canPauseAll).toBe(false);
    ctrl.dispose();
  });

  it('download://status 事件立即更新引擎告警，无需等待下一次拉取', async () => {
    const backend = createBackend({
      downloads: [download({ status: 'active', completedBytes: 100, totalBytes: 1000 })],
      engine: 'running',
    });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(ctrl.state.summary.engineWarning).toBeNull();

    // 模拟后端状态也已变为 error；emit 会同步发起刷新请求，所以先记录调用次数
    backend.data.engine = 'error';
    const downloadCallsBefore = backend.callsOf('list_downloads').length;
    backend.emit('download://status', { state: 'error', message: '连接中断', updatedAtMs: 1 });
    // 同步阶段（尚未 await 拉取完成）摘要已反映告警
    expect(ctrl.state.summary.engineState).toBe('error');
    expect(ctrl.state.summary.engineWarning).toContain('下载引擎未连接');
    // 事件后同样会刷新快照
    await flush();
    expect(backend.callsOf('list_downloads')).toHaveLength(downloadCallsBefore + 1);

    // 重复同一状态不再触发额外重算；恢复 running 后告警消失
    backend.data.engine = 'running';
    backend.emit('download://status', { state: 'running', message: 'ok', updatedAtMs: 2 });
    await flush();
    expect(ctrl.state.summary.engineWarning).toBeNull();

    // 无效 payload 被忽略，不破坏当前状态
    backend.emit('download://status', null);
    backend.emit('download://status', { state: 123 });
    expect(ctrl.state.summary.engineState).toBe('running');
    ctrl.dispose();
  });

  it('float://state 仅在 enabled=true 时刷新；enabled=false 不开销额外拉取', async () => {
    const backend = createBackend();
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    const before = backend.callsOf('list_transfers').length;

    backend.emit('float://state', { enabled: false, visible: false, lastError: null });
    await flush();
    expect(backend.callsOf('list_transfers')).toHaveLength(before);

    backend.emit('float://state', { enabled: true, visible: true, lastError: null });
    await flush();
    expect(backend.callsOf('list_transfers')).toHaveLength(before + 1);
    ctrl.dispose();
  });

  it('刷新进行中到达的事件会合并并在当前刷新结束后再拉一次（不丢事件）', async () => {
    const backend = createBackend({ uploads: [upload({ status: 'running', transferredBytes: 100, totalBytes: 1000 })] });
    const firstTransfers = deferred<TransferTask[]>();
    let transferCalls = 0;
    const original = backend.handlers.list_transfers!;
    backend.handlers.list_transfers = () => {
      transferCalls += 1;
      if (transferCalls === 1) return firstTransfers.promise;
      return original();
    };
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    const initPromise = ctrl.init();
    // 等监听注册完毕且首个刷新已发出，但仍在等待 list_transfers
    await flush();
    expect(backend.callsOf('list_transfers')).toHaveLength(1);

    // 期间连续到达 3 个事件：只排队一次，但必须触发刷新后再次拉取
    backend.data.uploads = [upload({ status: 'running', transferredBytes: 800, totalBytes: 1000, speedBps: 4096 })];
    backend.emit('transfer://updated', {});
    backend.emit('download://updated', {});
    backend.emit('login://status', {});
    await flush();
    expect(backend.callsOf('list_transfers')).toHaveLength(1);

    firstTransfers.resolve([upload({ status: 'running', transferredBytes: 100, totalBytes: 1000 })]);
    await initPromise;
    // 初次 + 排队后的那一次（3 个事件合并）
    expect(backend.callsOf('list_transfers')).toHaveLength(2);
    expect(ctrl.state.loaded).toBe(true);
    expect(ctrl.state.summary.uploads.percentLabel).toBe('80%');
    ctrl.dispose();
  });

  it('轮询兜底：每 FLOAT_POLL_MS 刷新一次，dispose 后停止', async () => {
    vi.useFakeTimers();
    const backend = createBackend();
    const ctrl = createFloatController(backend.deps);
    await ctrl.init();
    expect(backend.callsOf('list_transfers')).toHaveLength(1);

    backend.data.uploads = [upload({ status: 'running', transferredBytes: 400, totalBytes: 1000 })];
    await vi.advanceTimersByTimeAsync(FLOAT_POLL_MS);
    await flush();
    expect(backend.callsOf('list_transfers')).toHaveLength(2);
    expect(ctrl.state.summary.uploads.percentLabel).toBe('40%');

    ctrl.dispose();
    backend.data.uploads = [upload({ status: 'running', transferredBytes: 900, totalBytes: 1000 })];
    await vi.advanceTimersByTimeAsync(FLOAT_POLL_MS * 3);
    await flush();
    expect(backend.callsOf('list_transfers')).toHaveLength(2);
    expect(ctrl.state.summary.uploads.percentLabel).toBe('40%');
    // dispose 幂等
    ctrl.dispose();
    expect(backend.unlistened).toHaveLength(EXPECTED_EVENTS.length);
  });
});

describe('createFloatController：首次加载失败、降级与重试', () => {
  it('任务列表拉取失败：保留错误态（loaded=false），错误前缀被去除，重试成功后恢复', async () => {
    const backend = createBackend({ failUploads: 'ERR_UPLOAD_LIST:读取上传任务失败（db locked）' });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();

    expect(ctrl.state.loaded).toBe(false);
    expect(ctrl.state.loading).toBe(false);
    expect(ctrl.state.error).toBe('读取上传任务失败（db locked）');

    // 部分成功的数据仍可用于展示
    expect(ctrl.state.summary.loggedIn).toBe(true);

    backend.data.failUploads = null;
    backend.data.uploads = [upload({ status: 'running', transferredBytes: 300, totalBytes: 1000 })];
    await ctrl.retry();
    expect(ctrl.state.loaded).toBe(true);
    expect(ctrl.state.loading).toBe(false);
    expect(ctrl.state.error).toBeNull();
    expect(ctrl.state.summary.uploads.percentLabel).toBe('30%');
    ctrl.dispose();
  });

  it('get_status 失败同样视为刷新失败', async () => {
    const backend = createBackend({ failStatus: 'ERR_STATUS:状态服务不可用' });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(ctrl.state.loaded).toBe(false);
    expect(ctrl.state.error).toBe('状态服务不可用');
    ctrl.dispose();
  });

  it('下载引擎状态查询失败属于增强信息失败：不阻塞加载、不报错', async () => {
    const backend = createBackend({ failEngine: true });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(ctrl.state.loaded).toBe(true);
    expect(ctrl.state.error).toBeNull();
    expect(ctrl.state.summary.engineState).toBeNull();
    expect(ctrl.state.summary.engineWarning).toBeNull();
    ctrl.dispose();
  });

  it('已加载后的刷新失败会显示错误；下一次成功刷新自动清除刷新类错误', async () => {
    const backend = createBackend({ uploads: [upload({ status: 'running', transferredBytes: 100, totalBytes: 1000 })] });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(ctrl.state.error).toBeNull();

    backend.data.failDownloads = 'ERR_DOWNLOAD_LIST:下载任务服务暂不可用';
    await ctrl.refresh();
    // 保留上次快照，同时给出错误提示
    expect(ctrl.state.error).toBe('下载任务服务暂不可用');
    expect(ctrl.state.summary.uploads.percentLabel).toBe('10%');

    backend.data.failDownloads = null;
    await ctrl.refresh();
    expect(ctrl.state.error).toBeNull();
    ctrl.dispose();
  });

  it('监听注册失败不抛出未处理异常：记录可见错误，其余监听与数据拉取照常进行', async () => {
    const backend = createBackend({ uploads: [upload({ status: 'running', transferredBytes: 200, totalBytes: 1000 })] });
    const originalListen = backend.deps.listen;
    let failedOnce = false;
    backend.deps.listen = (async <T,>(event: string, handler: (payload: T) => void) => {
      if (!failedOnce && event === 'download://updated') {
        failedOnce = true;
        throw new Error('ERR_EVENT:listen blocked');
      }
      return originalListen<T>(event, handler);
    }) as FloatDeps['listen'];
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await expect(ctrl.init()).resolves.toBeUndefined();
    expect(ctrl.state.loaded).toBe(true);
    expect(ctrl.state.error).toBe('事件监听失败：listen blocked');
    expect(backend.listenerCount('transfer://updated')).toBe(1);
    expect(backend.listenerCount('download://updated')).toBe(0);
    ctrl.dispose();
    expect(backend.listenerCount('transfer://updated')).toBe(0);
  });

  it('监听注册完成前被 dispose：迟到的 unlisten 立即释放，不再拉取数据', async () => {
    const backend = createBackend();
    const pending = deferred<() => void>();
    const unlisten = vi.fn();
    backend.deps.listen = vi.fn(() => pending.promise) as unknown as FloatDeps['listen'];
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    const initPromise = ctrl.init();
    await flush();
    expect(backend.deps.listen).toHaveBeenCalledTimes(1);

    ctrl.dispose();
    pending.resolve(unlisten);
    await initPromise;
    expect(unlisten).toHaveBeenCalledTimes(1);
    expect(backend.deps.listen).toHaveBeenCalledTimes(1);
    expect(backend.invokeMock).not.toHaveBeenCalled();
    expect(ctrl.state.loaded).toBe(false);
  });

  it('dispose 后调用 refresh 不再发请求；事件回调全部解绑', async () => {
    const backend = createBackend();
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    const before = backend.invokeMock.mock.calls.length;
    ctrl.dispose();
    await ctrl.refresh();
    backend.emit('transfer://updated', {});
    await flush();
    expect(backend.invokeMock.mock.calls.length).toBe(before);
    for (const ev of EXPECTED_EVENTS) expect(backend.listenerCount(ev)).toBe(0);
  });
});

describe('createFloatController：一键暂停 / 继续全部', () => {
  it('暂停全部调用 float_pause_all，完成后刷新；全部暂停后继续按钮可用', async () => {
    const backend = createBackend({
      uploads: [upload({ id: 'u1', status: 'running', transferredBytes: 100, totalBytes: 1000 })],
      downloads: [download({ status: 'active', completedBytes: 100, totalBytes: 1000 })],
    });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(ctrl.state.summary.canPauseAll).toBe(true);
    expect(ctrl.state.summary.canResumeAll).toBe(false);
    const transfersBefore = backend.callsOf('list_transfers').length;

    // 后端执行后：上传暂停、下载暂停
    const ok = await ctrl.pauseAll();
    expect(ok).toBe(true);
    expect(backend.callsOf('float_pause_all')).toHaveLength(1);
    expect(backend.callsOf('float_pause_all')[0].args).toBeUndefined();
    // 操作后一定刷新（拿到暂停后的状态）
    expect(backend.callsOf('list_transfers')).toHaveLength(transfersBefore + 1);
    expect(ctrl.state.busy).toBeNull();
    expect(ctrl.state.error).toBeNull();
    ctrl.dispose();
  });

  it('继续全部调用 float_resume_all，并刷新为最新状态（按钮可用性随快照变化）', async () => {
    const backend = createBackend({
      uploads: [upload({ id: 'u1', status: 'paused', transferredBytes: 100, totalBytes: 1000 })],
      downloads: [download({ status: 'paused', completedBytes: 100, totalBytes: 1000, progress: 0.1 })],
    });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(ctrl.state.summary.canPauseAll).toBe(false);
    expect(ctrl.state.summary.canResumeAll).toBe(true);

    // 模拟后端恢复：float_resume_all 将任务状态改为运行中
    backend.handlers.float_resume_all = () => {
      backend.data.uploads = [upload({ id: 'u1', status: 'running', transferredBytes: 100, totalBytes: 1000 })];
      backend.data.downloads = [download({ status: 'active', completedBytes: 100, totalBytes: 1000, progress: 0.1 })];
      return { uploadsChanged: 1, downloadsControlSent: true, errors: [] };
    };
    const ok = await ctrl.resumeAll();
    expect(ok).toBe(true);
    expect(backend.callsOf('float_resume_all')).toHaveLength(1);
    expect(ctrl.state.summary.canPauseAll).toBe(true);
    expect(ctrl.state.summary.canResumeAll).toBe(false);
    expect(ctrl.state.summary.totalActive).toBe(2);
    ctrl.dispose();
  });

  it('前置条件不满足时不发命令：无活动不可暂停、无暂停不可继续、未登录均不可操作', async () => {
    const backend = createBackend({ loggedIn: false, uploads: [upload({ status: 'running' })] });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(await ctrl.pauseAll()).toBe(false);
    expect(await ctrl.resumeAll()).toBe(false);
    expect(backend.callsOf('float_pause_all')).toHaveLength(0);
    expect(backend.callsOf('float_resume_all')).toHaveLength(0);
    expect(ctrl.state.error).toBeNull();

    const backend2 = createBackend({ uploads: [upload({ status: 'running' })] });
    const ctrl2 = createFloatController(backend2.deps, { pollMs: 0 });
    await ctrl2.init();
    expect(await ctrl2.resumeAll()).toBe(false);
    expect(backend2.callsOf('float_resume_all')).toHaveLength(0);
    ctrl2.dispose();
    ctrl.dispose();
  });

  it('操作进行中显示 busy 并防止重入；期间 openMain 也被拒绝', async () => {
    const backend = createBackend({ uploads: [upload({ status: 'running' })] });
    const gate = deferred<{ uploadsChanged: number; downloadsControlSent: boolean; errors: string[] }>();
    backend.handlers.float_pause_all = () => gate.promise;
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();

    const first = ctrl.pauseAll();
    await flush();
    expect(ctrl.state.busy).toBe('pause');
    expect(await ctrl.pauseAll()).toBe(false);
    expect(await ctrl.resumeAll()).toBe(false);
    expect(await ctrl.openMain('settings')).toBe(false);
    expect(await ctrl.closeWidget()).toBe(false);
    expect(backend.callsOf('float_pause_all')).toHaveLength(1);
    expect(backend.callsOf('float_open_main')).toHaveLength(0);
    expect(backend.callsOf('float_set_enabled')).toHaveLength(0);

    gate.resolve({ uploadsChanged: 1, downloadsControlSent: false, errors: [] });
    await expect(first).resolves.toBe(true);
    expect(ctrl.state.busy).toBeNull();
    ctrl.dispose();
  });

  it('命令抛错：返回 false 并展示去前缀后的错误；后续成功刷新不吞掉操作错误', async () => {
    const backend = createBackend({ uploads: [upload({ status: 'running' })] });
    backend.handlers.float_pause_all = () => {
      throw 'ERR_FLOAT_PAUSE:上传任务暂停失败（网络中断）';
    };
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();

    expect(await ctrl.pauseAll()).toBe(false);
    expect(ctrl.state.error).toBe('上传任务暂停失败（网络中断）');
    expect(ctrl.state.busy).toBeNull();

    // 刷新成功也不应清掉操作错误
    await ctrl.refresh();
    expect(ctrl.state.error).toBe('上传任务暂停失败（网络中断）');

    ctrl.dismissError();
    expect(ctrl.state.error).toBeNull();
    ctrl.dispose();
  });

  it('后端返回部分错误（uploads 成功、下载控制失败）：返回 false，合并 errors 展示', async () => {
    const backend = createBackend({ uploads: [upload({ status: 'running' })] });
    backend.handlers.float_pause_all = () => ({
      uploadsChanged: 1,
      downloadsControlSent: false,
      errors: ['ERR_FLOAT_PAUSE:下载任务暂停失败（aria2 未响应）', '第二项错误'],
    });
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(await ctrl.pauseAll()).toBe(false);
    expect(ctrl.state.error).toBe('下载任务暂停失败（aria2 未响应）；第二项错误');
    ctrl.dismissError();
    expect(ctrl.state.error).toBeNull();

    backend.handlers.float_resume_all = () => ({ uploadsChanged: 0, downloadsControlSent: false, errors: [] });
    backend.data.uploads = [upload({ status: 'paused' })];
    await ctrl.refresh();
    expect(await ctrl.resumeAll()).toBe(true);
    expect(ctrl.state.error).toBeNull();
    ctrl.dispose();
  });
});

describe('createFloatController：打开主窗口/设置、关闭自身、拖动', () => {
  it('openMain 发送 float_open_main 与归一化后的 section，并在调用期间标记 opening', async () => {
    const backend = createBackend();
    const gate = deferred<void>();
    backend.handlers.float_open_main = () => gate.promise;
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();

    const p = ctrl.openMain('settings');
    await flush();
    expect(ctrl.state.opening).toBe('settings');
    expect(backend.callsOf('float_open_main')[0].args).toEqual({ section: 'settings' });
    // opening 期间其它入口被禁用/拒绝
    expect(await ctrl.openMain('main')).toBe(false);
    expect(await ctrl.closeWidget()).toBe(false);
    gate.resolve();
    await expect(p).resolves.toBe(true);
    expect(ctrl.state.opening).toBeNull();

    await expect(ctrl.openMain()).resolves.toBe(true);
    expect(backend.callsOf('float_open_main')[1].args).toEqual({ section: 'main' });
    // 非 settings 的取值统一回落 main（悬浮窗只提供“主窗口/设置”两个入口）
    await expect(ctrl.openMain('downloads' as never)).resolves.toBe(true);
    expect(backend.callsOf('float_open_main')[2].args).toEqual({ section: 'main' });
    ctrl.dispose();
  });

  it('openMain 失败：展示错误、清除 opening、返回 false', async () => {
    const backend = createBackend();
    backend.handlers.float_open_main = () => {
      throw new Error('ERR_FLOAT_MAIN:主窗口不可用');
    };
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(await ctrl.openMain('main')).toBe(false);
    expect(ctrl.state.error).toBe('主窗口不可用');
    expect(ctrl.state.opening).toBeNull();
    ctrl.dispose();
  });

  it('关闭悬浮窗走 float_set_enabled(false)，不调用任何主窗口关闭命令', async () => {
    const backend = createBackend();
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    await expect(ctrl.closeWidget()).resolves.toBe(true);
    expect(backend.callsOf('float_set_enabled')).toHaveLength(1);
    expect(backend.callsOf('float_set_enabled')[0].args).toEqual({ enabled: false });
    expect(backend.calls.some((c) => /close|exit|quit|destroy/i.test(c.cmd))).toBe(false);
    expect(ctrl.state.opening).toBeNull();
    ctrl.dispose();
  });

  it('关闭失败：展示错误且恢复可操作', async () => {
    const backend = createBackend();
    backend.handlers.float_set_enabled = () => {
      throw 'ERR_FLOAT_SETTINGS:悬浮窗已关闭，但保存偏好失败（disk full）';
    };
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    expect(await ctrl.closeWidget()).toBe(false);
    expect(ctrl.state.error).toBe('悬浮窗已关闭，但保存偏好失败（disk full）');
    expect(ctrl.state.opening).toBeNull();
    ctrl.dispose();
  });

  it('拖动调用 float_start_drag；失败时给出反馈但不影响其它状态', async () => {
    const backend = createBackend();
    const ctrl = createFloatController(backend.deps, { pollMs: 0 });
    await ctrl.init();
    await expect(ctrl.startDrag()).resolves.toBe(true);
    expect(backend.callsOf('float_start_drag')).toHaveLength(1);

    backend.handlers.float_start_drag = () => {
      throw new Error('ERR_FLOAT_DRAG:拖动失败（not allowed）');
    };
    await expect(ctrl.startDrag()).resolves.toBe(false);
    expect(ctrl.state.error).toBe('拖动失败（not allowed）');
    expect(ctrl.state.loaded).toBe(true);
    expect(ctrl.state.opening).toBeNull();
    expect(ctrl.state.busy).toBeNull();
    ctrl.dispose();
  });
});

describe('humanizeError', () => {
  it('去掉机器前缀并保留中文说明', () => {
    expect(humanizeError('ERR_FLOAT_PAUSE:上传任务暂停失败')).toBe('上传任务暂停失败');
    expect(humanizeError('ERR_FLOAT_WINDOW:创建悬浮窗失败（WebView2 不可用）')).toBe('创建悬浮窗失败（WebView2 不可用）');
    expect(humanizeError('ERR_FLOAT_DRAG：仅悬浮窗允许拖动')).toBe('仅悬浮窗允许拖动');
    expect(humanizeError('ERR_X:  前后空白  ')).toBe('前后空白');
  });

  it('处理 Error、{message}、普通字符串与空值兜底', () => {
    expect(humanizeError(new Error('ERR_FLOAT_MAIN:主窗口不可用'))).toBe('主窗口不可用');
    expect(humanizeError({ message: 'ERR_FLOAT_SETTINGS:保存失败' })).toBe('保存失败');
    expect(humanizeError('网络异常')).toBe('网络异常');
    expect(humanizeError('')).toBe('操作失败，请稍后重试');
    expect(humanizeError(null)).toBe('操作失败，请稍后重试');
    expect(humanizeError(undefined)).toBe('操作失败，请稍后重试');
    expect(humanizeError(new Error(''))).toBe('操作失败，请稍后重试');
  });
});

// ============================================================
// 4. 主窗口侧控制器（工具栏开关 + 响应悬浮窗通知）
// ============================================================

describe('normalizeMainSection', () => {
  it('只接受主窗口已知区域，其余（含空值/异常值）回落 main', () => {
    expect(normalizeMainSection('settings')).toBe('settings');
    expect(normalizeMainSection('downloads')).toBe('downloads');
    expect(normalizeMainSection('uploads')).toBe('uploads');
    expect(normalizeMainSection('shares')).toBe('shares');
    expect(normalizeMainSection('  Settings ')).toBe('settings');
    expect(normalizeMainSection('FILES')).toBe('files');
    expect(normalizeMainSection('main')).toBe('main');
    expect(normalizeMainSection('unknown')).toBe('main');
    expect(normalizeMainSection('')).toBe('main');
    expect(normalizeMainSection(null)).toBe('main');
    expect(normalizeMainSection(42)).toBe('main');
  });
});

function mainController(backend: ReturnType<typeof createBackend>) {
  const opened: FloatMainSection[] = [];
  const ctrl = createFloatMainController({
    invoke: backend.deps.invoke,
    listen: backend.deps.listen,
    openSection: (section) => opened.push(section),
  });
  return { ctrl, opened };
}

describe('createFloatMainController：状态同步与悬浮窗通知', () => {
  it('初始化注册 2 个监听并同步后端状态；不主动创建窗口', async () => {
    const backend = createBackend({ floatState: { enabled: true, visible: true, lastError: null } });
    const { ctrl } = mainController(backend);
    await ctrl.init();
    expect(backend.listenMock.mock.calls.map((c) => c[0])).toEqual(['float://state', 'float://open-main']);
    expect(backend.callsOf('float_get_state')).toHaveLength(1);
    expect(ctrl.state.enabled).toBe(true);
    expect(ctrl.state.visible).toBe(true);
    expect(ctrl.state.lastError).toBeNull();
    expect(ctrl.state.loaded).toBe(true);
    // 初始化阶段除了查询状态不应有写命令
    expect(backend.callsOf('float_set_enabled')).toHaveLength(0);

    // 重复 init 幂等
    await ctrl.init();
    expect(backend.listenMock).toHaveBeenCalledTimes(2);
    expect(backend.callsOf('float_get_state')).toHaveLength(1);
    ctrl.dispose();
    expect(backend.listenerCount('float://state')).toBe(0);
    expect(backend.listenerCount('float://open-main')).toBe(0);
  });

  it('float://state 事件实时更新开关状态与最后错误', async () => {
    const backend = createBackend();
    const { ctrl } = mainController(backend);
    await ctrl.init();
    expect(ctrl.state.enabled).toBe(false);

    backend.emit('float://state', { enabled: true, visible: true, lastError: null });
    expect(ctrl.state.enabled).toBe(true);
    expect(ctrl.state.visible).toBe(true);
    expect(ctrl.state.lastError).toBeNull();

    backend.emit('float://state', { enabled: false, visible: false, lastError: '磁盘已满' });
    expect(ctrl.state.enabled).toBe(false);
    expect(ctrl.state.visible).toBe(false);
    expect(ctrl.state.lastError).toBe('磁盘已满');

    // 无效载荷不破坏当前状态
    backend.emit('float://state', null);
    backend.emit('float://state', {});
    expect(ctrl.state.enabled).toBe(false);
    expect(ctrl.state.lastError).toBe('磁盘已满');
    ctrl.dispose();
  });

  it('float://open-main 按 section 打开设置或切换页面', async () => {
    const backend = createBackend();
    const { ctrl, opened } = mainController(backend);
    await ctrl.init();

    const cases: Array<[FloatOpenMainPayload | null, FloatMainSection]> = [
      [{ section: 'settings' }, 'settings'],
      [{ section: 'downloads' }, 'downloads'],
      [{ section: 'uploads' }, 'uploads'],
      [{ section: 'files' }, 'files'],
      [{ section: 'shares' }, 'shares'],
      [{ section: null }, 'main'],
      [{}, 'main'],
      [null, 'main'],
    ];
    for (const [payload] of cases) backend.emit('float://open-main', payload);
    expect(opened).toEqual(cases.map((c) => c[1]));
    ctrl.dispose();
  });

  it('toggle 以后端返回状态为准：开启 → 关闭，参数 enabled 取反', async () => {
    const backend = createBackend();
    const { ctrl } = mainController(backend);
    await ctrl.init();

    await expect(ctrl.toggle()).resolves.toBe(true);
    expect(backend.callsOf('float_set_enabled')[0].args).toEqual({ enabled: true });
    expect(ctrl.state.enabled).toBe(true);
    expect(ctrl.state.visible).toBe(true);
    expect(ctrl.state.busy).toBe(false);

    await expect(ctrl.toggle()).resolves.toBe(true);
    expect(backend.callsOf('float_set_enabled')[1].args).toEqual({ enabled: false });
    expect(ctrl.state.enabled).toBe(false);
    expect(ctrl.state.visible).toBe(false);
    ctrl.dispose();
  });

  it('toggle 进行中防重入（不重复下发命令）', async () => {
    const backend = createBackend();
    const gate = deferred<FloatWindowState>();
    backend.handlers.float_set_enabled = () => gate.promise;
    const { ctrl } = mainController(backend);
    await ctrl.init();

    const p = ctrl.toggle();
    await flush();
    expect(ctrl.state.busy).toBe(true);
    expect(await ctrl.toggle()).toBe(false);
    expect(backend.callsOf('float_set_enabled')).toHaveLength(1);
    gate.resolve({ enabled: true, visible: true, lastError: null });
    await expect(p).resolves.toBe(true);
    expect(ctrl.state.busy).toBe(false);
    expect(ctrl.state.enabled).toBe(true);
    ctrl.dispose();
  });

  it('toggle 失败：返回 false，展示原因，以 float_get_state 回滚真实状态', async () => {
    const backend = createBackend();
    backend.handlers.float_set_enabled = () => {
      throw new Error('ERR_FLOAT_WINDOW:创建悬浮窗失败（WebView2 不可用）');
    };
    const { ctrl } = mainController(backend);
    await ctrl.init();
    const stateCallsBefore = backend.callsOf('float_get_state').length;

    await expect(ctrl.toggle()).resolves.toBe(false);
    expect(ctrl.state.enabled).toBe(false);
    expect(ctrl.state.visible).toBe(false);
    expect(ctrl.state.busy).toBe(false);
    // 失败后必须重新同步真实状态
    expect(backend.callsOf('float_get_state').length).toBe(stateCallsBefore + 1);
    // 且失败原因保留（不被 sync 覆盖）
    expect(ctrl.state.lastError).toBe('创建悬浮窗失败（WebView2 不可用）');
    ctrl.dispose();
  });

  it('状态查询失败不影响主流程：保留默认关闭态，后续事件仍可更新', async () => {
    const backend = createBackend();
    backend.handlers.float_get_state = () => {
      throw new Error('ERR_FLOAT_UNAVAILABLE:悬浮窗控制器尚未绑定应用窗口');
    };
    const { ctrl } = mainController(backend);
    await expect(ctrl.init()).resolves.toBeUndefined();
    expect(ctrl.state.enabled).toBe(false);
    expect(ctrl.state.visible).toBe(false);
    backend.emit('float://state', { enabled: true, visible: true, lastError: null });
    expect(ctrl.state.enabled).toBe(true);
    ctrl.dispose();
  });

  it('dispose 后不再响应 float://open-main 与 float://state', async () => {
    const backend = createBackend();
    const { ctrl, opened } = mainController(backend);
    await ctrl.init();
    ctrl.dispose();
    ctrl.dispose();
    backend.emit('float://open-main', { section: 'settings' });
    backend.emit('float://state', { enabled: true, visible: true, lastError: null });
    expect(opened).toEqual([]);
    expect(ctrl.state.enabled).toBe(false);
    expect(backend.listenerCount('float://open-main')).toBe(0);
  });
});

// ============================================================
// 5. 集成接线静态守卫（node 环境无 DOM，不能挂载 .vue；守卫关键接线不被误删）
// ============================================================

function readSrc(rel: string): string {
  return readFileSync(resolve(process.cwd(), rel), 'utf8');
}

describe('F18 集成接线守卫（静态检查）', () => {
  it('main.ts 按 resolveAppMode 选择 FloatApp / App，并为悬浮窗加透明底色标记', () => {
    const src = readSrc('src/main.ts');
    expect(src).toContain('resolveAppMode(window.location.search, window.location.pathname)');
    expect(src).toMatch(/mode === "float" \? FloatApp : App/);
    expect(src).toContain('float-mode');
    expect(src).toContain('createApp(');
    expect(src).toContain('.mount("#app")');
  });

  it('FloatApp.vue 挂载时 init 并初始化主题、卸载时 dispose（监听清理）', () => {
    const src = readSrc('src/features/float/FloatApp.vue');
    const mounted = src.slice(src.indexOf('onMounted('), src.indexOf('</script>'));
    expect(mounted).toMatch(/useUiStore\(\)\.initTheme\(\)/);
    expect(mounted).toMatch(/controller\.init\(\)/);
    expect(src).toMatch(/onBeforeUnmount\(\(\) => \{\s*controller\.dispose\(\);\s*\}\)/);
  });

  it('FloatApp.vue 不直接使用 window 级 Tauri API（拖动/关闭/打开全部走后端命令）', () => {
    const src = readSrc('src/features/float/FloatApp.vue');
    expect(src).not.toContain('@tauri-apps/api/window');
    expect(src).not.toContain('startDragging');
    expect(src).not.toContain('.close()');
    expect(src).toContain('controller.startDrag()');
    expect(src).toContain('controller.closeWidget()');
  });

  it('主窗口接入：TopToolbar 渲染开关、App.vue 初始化并释放单例', () => {
    const toolbar = readSrc('src/components/topbar/TopToolbar.vue');
    expect(toolbar).toContain("import FloatWidgetToggle from '../../features/float/FloatWidgetToggle.vue'");
    expect(toolbar).toContain('<FloatWidgetToggle />');
    const app = readSrc('src/App.vue');
    expect(app).toContain("import { floatWidgetMain } from './features/float/useFloatWidgetMain'");
    expect(app).toContain('void floatWidgetMain.init();');
    expect(app).toContain('floatWidgetMain.dispose();');
  });

  it('capability：float.json 仅覆盖 float 窗口且只授予 core:default 与 core:event:default；默认 capability 不放宽', () => {
    const cap = JSON.parse(readSrc('src-tauri/capabilities/float.json')) as {
      identifier: string;
      windows: string[];
      permissions: string[];
    };
    expect(cap.identifier).toBe('float');
    expect(cap.windows).toEqual(['float']);
    expect(cap.permissions.slice().sort()).toEqual(['core:default', 'core:event:default']);
    const def = readSrc('src-tauri/capabilities/default.json');
    expect(def).not.toContain('"float"');
    expect(def).not.toContain('core:window:allow-start-dragging');
    expect(def).not.toContain('core:window:allow-set-always-on-top');
  });
});
