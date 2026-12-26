import { reactive } from 'vue';
import type { UnlistenFn } from '@tauri-apps/api/event';
import type {
  AppStatus,
  DownloadEngineState,
  DownloadEngineStatus,
  DownloadTask,
  TransferTask,
} from '../../types/api';
import { buildFloatSummary, type FloatSummary } from './floatSummary';

/** 悬浮窗 IPC 依赖（真实环境用 api/client 的 invokeCmd/listenSafe；测试注入 mock）。 */
export interface FloatDeps {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn>;
}

/** 后端 FloatControlResult（camelCase，与 src-tauri/src/features/float_window.rs 对齐）。 */
export interface FloatControlResult {
  uploadsChanged: number;
  downloadsControlSent: boolean;
  errors: string[];
}

/** 后端 FloatWindowState。 */
export interface FloatWindowState {
  enabled: boolean;
  visible: boolean;
  lastError: string | null;
}

/** 主窗口收到的 float://open-main 载荷。 */
export interface FloatOpenMainPayload {
  section?: string | null;
}

export type FloatAction = 'pause' | 'resume';
export type FloatOpenSection = 'main' | 'settings';
export type FloatMainSection = 'main' | 'settings' | 'files' | 'downloads' | 'uploads' | 'shares';

/** 悬浮窗轻量同步周期（事件为主，轮询只兜底登录态/引擎状态等没有对应事件的变化）。 */
export const FLOAT_POLL_MS = 4000;

export interface FloatUiState {
  /** 首次加载中（尚无任何成功快照） */
  loading: boolean;
  /** 至少成功拉取过一次快照 */
  loaded: boolean;
  error: string | null;
  busy: FloatAction | null;
  opening: FloatOpenSection | 'close' | null;
  summary: FloatSummary;
}

export interface FloatMainUiState {
  enabled: boolean;
  visible: boolean;
  lastError: string | null;
  busy: boolean;
  loaded: boolean;
}

/**
 * 把后端/运行时错误转成适合界面展示的短句：
 * 去掉 `ERR_XXX:` 机器前缀，保留中文说明；空值兜底。
 */
export function humanizeError(e: unknown): string {
  let raw = '';
  if (typeof e === 'string') raw = e;
  else if (e instanceof Error) raw = e.message;
  else if (e && typeof e === 'object' && 'message' in e) raw = String((e as { message?: unknown }).message ?? '');
  else if (e !== null && e !== undefined) raw = String(e);
  const text = raw.replace(/^ERR_[A-Z0-9_]+[:：]\s*/, '').trim();
  return text || raw.trim() || '操作失败，请稍后重试';
}

function normalizeSection(section: string | null | undefined): FloatOpenSection {
  return section === 'settings' ? 'settings' : 'main';
}

/**
 * 悬浮窗控制器：封装状态拉取、事件订阅、暂停/继续全部、打开主窗口/设置、关闭自身与拖动。
 * - init 先注册监听再拉取快照，事件到达时触发 refresh（合并并发，保证事件后一定再拉一次）。
 * - 重复 init 不会重复注册监听；dispose 会取消监听并停止轮询。
 * - 所有写操作有 busy/opening 防重入锁；失败写入 state.error，由界面展示。
 * 与 Vue 组件解耦，便于 Vitest 用 mock invoke/listen 直接验证。
 */
export function createFloatController(deps: FloatDeps, options: { pollMs?: number } = {}) {
  const pollMs = options.pollMs ?? FLOAT_POLL_MS;

  let uploads: TransferTask[] = [];
  let downloads: DownloadTask[] = [];
  let loggedIn = true;
  let engineState: DownloadEngineState | null = null;

  const state = reactive<FloatUiState>({
    loading: true,
    loaded: false,
    error: null,
    busy: null,
    opening: null,
    summary: buildFloatSummary([], [], true, null),
  });

  let started = false;
  let disposed = false;
  let generation = 0;
  let initPromise: Promise<void> | null = null;
  let listeners: UnlistenFn[] = [];
  let pollTimer: ReturnType<typeof setInterval> | null = null;
  let refreshing: Promise<void> | null = null;
  let refreshQueued = false;
  /** 区分「刷新失败」与「操作失败」：成功刷新只清除刷新类错误，不吞掉操作反馈。 */
  let errorSource: 'refresh' | 'action' | null = null;

  function setError(message: string, source: 'refresh' | 'action'): void {
    state.error = message;
    errorSource = source;
  }

  function clearError(): void {
    state.error = null;
    errorSource = null;
  }

  function recompute(): void {
    state.summary = buildFloatSummary(uploads, downloads, loggedIn, engineState);
  }

  function applyEngineStatus(payload: unknown): boolean {
    if (!payload || typeof payload !== 'object') return false;
    const next = (payload as { state?: unknown }).state;
    if (typeof next !== 'string') return false;
    if (next === engineState) return false;
    engineState = next as DownloadEngineState;
    return true;
  }

  async function doRefresh(gen: number): Promise<boolean> {
    const results = await Promise.allSettled([
      deps.invoke<TransferTask[]>('list_transfers'),
      deps.invoke<DownloadTask[]>('list_downloads'),
      deps.invoke<AppStatus>('get_status'),
      // 引擎状态属于增强信息：失败不视为整体刷新失败（例如引擎尚未初始化）。
      deps.invoke<DownloadEngineStatus>('get_download_engine_status'),
    ]);
    if (disposed || gen !== generation) return false;
    const [up, dl, status, engine] = results;
    const failures: string[] = [];

    if (up.status === 'fulfilled' && Array.isArray(up.value)) uploads = up.value;
    else if (up.status === 'rejected') failures.push(humanizeError(up.reason));

    if (dl.status === 'fulfilled' && Array.isArray(dl.value)) downloads = dl.value;
    else if (dl.status === 'rejected') failures.push(humanizeError(dl.reason));

    if (status.status === 'fulfilled' && status.value && typeof status.value.loggedIn === 'boolean') {
      loggedIn = status.value.loggedIn;
    } else if (status.status === 'rejected') {
      failures.push(humanizeError(status.reason));
    }

    if (engine.status === 'fulfilled' && engine.value && typeof engine.value.state === 'string') {
      engineState = engine.value.state;
    }

    recompute();

    if (failures.length) {
      setError(failures[0], 'refresh');
      return false;
    }
    if (errorSource === 'refresh') clearError();
    return true;
  }

  async function refresh(): Promise<void> {
    if (disposed || !started) return;
    if (refreshing) {
      // 正在刷新时事件到达：标记后由当前刷新循环再拉一次，保证拿到事件后的最新状态。
      refreshQueued = true;
      return refreshing;
    }
    const gen = generation;
    const run = (async () => {
      try {
        let ok = await doRefresh(gen);
        while (refreshQueued && !disposed && gen === generation) {
          refreshQueued = false;
          ok = await doRefresh(gen);
        }
        if (ok && !disposed && gen === generation) {
          state.loaded = true;
        }
      } catch (e) {
        // 依赖同步抛错等极端情况：转成可见错误，绝不让事件处理器产生未处理 rejection。
        if (!disposed && gen === generation) setError(humanizeError(e), 'refresh');
      } finally {
        if (gen === generation) {
          refreshing = null;
          refreshQueued = false;
        }
      }
    })();
    refreshing = run;
    return run;
  }

  function cleanupListeners(): void {
    const current = listeners;
    listeners = [];
    for (const un of current) {
      try {
        un();
      } catch {
        // 取消监听失败不应影响窗口关闭
      }
    }
  }

  function stopPolling(): void {
    if (pollTimer !== null) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
  }

  function startPolling(): void {
    if (pollMs <= 0 || pollTimer !== null || disposed) return;
    pollTimer = setInterval(() => {
      void refresh();
    }, pollMs);
  }

  async function init(): Promise<void> {
    if (started) return initPromise ?? Promise.resolve();
    started = true;
    disposed = false;
    generation += 1;
    const gen = generation;
    state.loading = true;

    const run = (async () => {
      const handlers: Array<[string, (payload: unknown) => void]> = [
        ['transfer://updated', () => void refresh()],
        ['download://updated', () => void refresh()],
        [
          'download://status',
          (payload) => {
            if (applyEngineStatus(payload) && !disposed) recompute();
            void refresh();
          },
        ],
        ['login://status', () => void refresh()],
        [
          'float://state',
          (payload) => {
            // 悬浮窗偏好被打开/恢复时刷新一次；关闭事件不必处理（窗口即将销毁）。
            const st = payload as Partial<FloatWindowState> | null;
            if (st && st.enabled === true) void refresh();
          },
        ],
      ];

      for (const [event, handler] of handlers) {
        if (disposed || gen !== generation) break;
        try {
          const un = await deps.listen(event, handler);
          if (disposed || gen !== generation) {
            // 监听注册完成前已被销毁：立即释放，避免泄漏。
            try {
              un();
            } catch {
              // ignore
            }
          } else {
            listeners.push(un);
          }
        } catch (e) {
          setError(`事件监听失败：${humanizeError(e)}`, 'action');
        }
      }
      if (disposed || gen !== generation) return;

      try {
        await refresh();
      } finally {
        if (gen === generation) {
          state.loading = false;
          startPolling();
        }
      }
    })();
    initPromise = run;
    return run;
  }

  /** 手动重试加载（错误态按钮）。 */
  async function retry(): Promise<void> {
    if (disposed) return;
    state.loading = true;
    if (errorSource === 'refresh' || errorSource === 'action') clearError();
    try {
      await refresh();
    } finally {
      state.loading = false;
      startPolling();
    }
  }

  async function runControl(kind: FloatAction): Promise<boolean> {
    if (state.busy || state.opening) return false;
    const allowed = kind === 'pause' ? state.summary.canPauseAll : state.summary.canResumeAll;
    if (!allowed) return false;
    state.busy = kind;
    clearError();
    try {
      const res = await deps.invoke<FloatControlResult>(
        kind === 'pause' ? 'float_pause_all' : 'float_resume_all',
      );
      if (res && Array.isArray(res.errors) && res.errors.length) {
        setError(res.errors.map(humanizeError).join('；'), 'action');
      }
      await refresh();
      return state.error === null;
    } catch (e) {
      setError(humanizeError(e), 'action');
      return false;
    } finally {
      state.busy = null;
    }
  }

  async function pauseAll(): Promise<boolean> {
    return runControl('pause');
  }

  async function resumeAll(): Promise<boolean> {
    return runControl('resume');
  }

  async function openMain(section: FloatOpenSection = 'main'): Promise<boolean> {
    // 暂停/继续操作进行中不接受新的窗口动作，避免同一时刻下发互相冲突的窗口指令。
    if (state.busy || state.opening) return false;
    const target = normalizeSection(section);
    state.opening = target;
    clearError();
    try {
      await deps.invoke<void>('float_open_main', { section: target });
      return true;
    } catch (e) {
      setError(humanizeError(e), 'action');
      return false;
    } finally {
      state.opening = null;
    }
  }

  /** 悬浮窗内的关闭按钮：走与主界面开关相同的 float_set_enabled(false)，由后端销毁悬浮窗。 */
  async function closeWidget(): Promise<boolean> {
    if (state.busy || state.opening) return false;
    state.opening = 'close';
    clearError();
    try {
      await deps.invoke<FloatWindowState>('float_set_enabled', { enabled: false });
      return true;
    } catch (e) {
      setError(humanizeError(e), 'action');
      return false;
    } finally {
      state.opening = null;
    }
  }

  /** 拖动悬浮窗：经后端命令（仅 float 窗口可调用），不依赖被裁剪的 window 级 capability。 */
  async function startDrag(): Promise<boolean> {
    try {
      await deps.invoke<void>('float_start_drag');
      return true;
    } catch (e) {
      if (!disposed) setError(humanizeError(e), 'action');
      return false;
    }
  }

  function dismissError(): void {
    clearError();
  }

  function dispose(): void {
    disposed = true;
    started = false;
    generation += 1;
    initPromise = null;
    stopPolling();
    cleanupListeners();
    refreshing = null;
    refreshQueued = false;
    state.busy = null;
    state.opening = null;
  }

  return {
    state,
    init,
    dispose,
    refresh,
    retry,
    pauseAll,
    resumeAll,
    openMain,
    closeWidget,
    startDrag,
    dismissError,
  };
}

/** 把 float://open-main 的 section 归一化为主窗口能处理的区域名。 */
export function normalizeMainSection(raw: unknown): FloatMainSection {
  const value = typeof raw === 'string' ? raw.trim().toLowerCase() : '';
  switch (value) {
    case 'settings':
    case 'files':
    case 'downloads':
    case 'uploads':
    case 'shares':
      return value;
    default:
      return 'main';
  }
}

export interface FloatMainDeps {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn>;
  /** 在主窗口中执行打开动作：settings 打开设置对话框；files/downloads/uploads/shares 切换页面。 */
  openSection(section: FloatMainSection): void;
}

function applyWindowState(state: FloatMainUiState, next: unknown): void {
  if (!next || typeof next !== 'object') return;
  const st = next as Partial<FloatWindowState>;
  if (typeof st.enabled === 'boolean') state.enabled = st.enabled;
  if (typeof st.visible === 'boolean') state.visible = st.visible;
  // 只有载荷显式携带 lastError 字段时才更新，避免不完整载荷把已有错误提示清空。
  if ('lastError' in st) {
    state.lastError = typeof st.lastError === 'string' && st.lastError ? st.lastError : null;
  }
}

/**
 * 主窗口侧的悬浮窗控制：同步开关状态（float_get_state + float://state 事件）与开关动作，
 * 并响应悬浮窗发来的 float://open-main 指令。与组件解耦，便于单测。
 */
export function createFloatMainController(deps: FloatMainDeps) {
  const state = reactive<FloatMainUiState>({
    enabled: false,
    visible: false,
    lastError: null,
    busy: false,
    loaded: false,
  });

  let listeners: UnlistenFn[] = [];
  let started = false;
  let disposed = false;
  let generation = 0;

  async function sync(): Promise<void> {
    const gen = generation;
    try {
      const snapshot = await deps.invoke<FloatWindowState>('float_get_state');
      if (!disposed && gen === generation) applyWindowState(state, snapshot);
    } catch {
      // 状态查询失败保留当前展示；主窗口其它功能不受影响。
    }
  }

  async function init(): Promise<void> {
    if (started) return;
    started = true;
    disposed = false;
    generation += 1;
    const gen = generation;
    const handlers: Array<[string, (payload: unknown) => void]> = [
      ['float://state', (payload) => applyWindowState(state, payload)],
      [
        'float://open-main',
        (payload) => {
          if (disposed || gen !== generation) return;
          const raw = payload && typeof payload === 'object' ? (payload as FloatOpenMainPayload).section : null;
          deps.openSection(normalizeMainSection(raw));
        },
      ],
    ];
    for (const [event, handler] of handlers) {
      if (disposed || gen !== generation) break;
      try {
        const un = await deps.listen(event, handler);
        if (disposed || gen !== generation) {
          try {
            un();
          } catch {
            // ignore
          }
        } else {
          listeners.push(un);
        }
      } catch {
        // 事件监听不可用不影响主窗口
      }
    }
    if (disposed || gen !== generation) return;
    await sync();
    if (gen === generation) state.loaded = true;
  }

  /** 工具栏按钮：切换悬浮窗开启状态，以后端返回的状态为准；失败时同步真实状态并返回 false。 */
  async function toggle(): Promise<boolean> {
    if (state.busy) return false;
    state.busy = true;
    try {
      const snapshot = await deps.invoke<FloatWindowState>('float_set_enabled', { enabled: !state.enabled });
      applyWindowState(state, snapshot);
      return true;
    } catch (e) {
      // 先记下原因，再以后端真实状态为准回滚展示（sync 会覆盖 lastError，需重新写回）。
      const message = humanizeError(e);
      await sync();
      state.lastError = message;
      return false;
    } finally {
      state.busy = false;
    }
  }

  function dispose(): void {
    disposed = true;
    started = false;
    generation += 1;
    const current = listeners;
    listeners = [];
    for (const un of current) {
      try {
        un();
      } catch {
        // ignore
      }
    }
  }

  return { state, init, sync, toggle, dispose };
}
