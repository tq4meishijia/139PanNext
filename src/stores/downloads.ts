import { computed, reactive } from 'vue';
import type {
  AddDownloadsResult,
  DownloadEngineStatus,
  DownloadTask,
  FileItem,
} from '../types/api';
import { downloadsApi } from '../api/downloads';
import { listenSafe } from '../api/client';
import { parseIpcError } from '../utils/error';
import { useUiStore } from './ui';
import type { UnlistenFn } from '@tauri-apps/api/event';

export type DownloadFilter = 'all' | 'active' | 'complete' | 'error';

let downloadsEventVersion = 0;

interface DownloadState {
  tasks: DownloadTask[];
  loading: boolean;
  engineStatus: DownloadEngineStatus | null;
  connectionLost: boolean;
  engineErrorDetail: string;
  restarting: boolean;
  filter: DownloadFilter;
  searchQuery: string;
}

const state = reactive<DownloadState>({
  tasks: [],
  loading: false,
  engineStatus: null,
  connectionLost: false,
  engineErrorDetail: '',
  restarting: false,
  filter: 'all',
  searchQuery: '',
});

let started = false;
const unlisteners: UnlistenFn[] = [];

function applyEngineStatus(st: DownloadEngineStatus): void {
  const prevBad = state.connectionLost || (state.engineStatus && state.engineStatus.state !== 'running');
  state.engineStatus = st;
  if (st.state === 'running') {
    const wasBad = prevBad;
    state.connectionLost = false;
    state.engineErrorDetail = '';
    if (wasBad) useUiStore().pushToast({ type: 'success', message: '下载引擎已恢复连接' });
  } else if (st.state === 'disconnected' || st.state === 'error' || st.state === 'stopped') {
    state.connectionLost = true;
  }
}

function markAria2Error(e: unknown): boolean {
  const p = parseIpcError(e);
  if (p.code === 'ERR_ARIA2_CONNECT') {
    state.connectionLost = true;
    state.engineErrorDetail = p.message;
    state.engineStatus = {
      state: 'disconnected',
      message: p.message,
      updatedAtMs: Date.now(),
    };
    return true;
  }
  return false;
}

export function useDownloadStore() {
  const ui = useUiStore();

  const visibleTasks = computed(() => state.tasks.filter((t) => t.status !== 'removed'));

  const counts = computed(() => ({
    all: visibleTasks.value.length,
    active: visibleTasks.value.filter((t) => t.status === 'active' || t.status === 'waiting').length,
    complete: visibleTasks.value.filter((t) => t.status === 'complete').length,
    error: visibleTasks.value.filter((t) => t.status === 'error').length,
  }));

  const activeCount = computed(() =>
    state.tasks.filter((t) => t.status === 'active' || t.status === 'waiting').length,
  );
  const activeSpeedBps = computed(() =>
    state.tasks
      .filter((t) => t.status === 'active')
      .reduce((sum, t) => sum + (t.speedBps || 0), 0),
  );

  const filteredTasks = computed(() => {
    const q = state.searchQuery.trim().toLowerCase();
    return visibleTasks.value.filter((t) => {
      if (state.filter === 'active' && !(t.status === 'active' || t.status === 'waiting')) return false;
      if (state.filter === 'complete' && t.status !== 'complete') return false;
      if (state.filter === 'error' && t.status !== 'error') return false;
      if (q && !`${t.name} ${t.dir} ${t.out}`.toLowerCase().includes(q)) return false;
      return true;
    });
  });

  const showBanner = computed(
    () => state.connectionLost || (state.engineStatus !== null && state.engineStatus.state !== 'running' && state.engineStatus.state !== 'starting'),
  );

  const init = async (): Promise<void> => {
    if (started) return;
    started = true;
    state.loading = true;
    // 先注册事件监听，避免 init 期间到达的 download://updated 被漏掉；
    // 并用单调版本防止较慢的 listDownloads 快照回滚更新的事件状态。
    unlisteners.push(
      await listenSafe<DownloadTask[] | { tasks: DownloadTask[] }>('download://updated', (payload) => {
        const arr = Array.isArray(payload) ? payload : payload.tasks;
        if (Array.isArray(arr)) {
          downloadsEventVersion += 1;
          state.tasks = arr;
          state.connectionLost = false;
        }
      }),
      await listenSafe<DownloadEngineStatus>('download://status', (st) => applyEngineStatus(st)),
    );
    try {
      const tasks = await downloadsApi.listDownloads();
      if (downloadsEventVersion === 0) state.tasks = tasks;
    } catch (e) {
      markAria2Error(e);
    } finally {
      state.loading = false;
    }
    try {
      applyEngineStatus(await downloadsApi.getDownloadEngineStatus());
    } catch (e) {
      if (markAria2Error(e)) {
        // banner shown via connectionLost
      } else {
        state.engineStatus = { state: 'disconnected', message: parseIpcError(e).message, updatedAtMs: Date.now() };
        state.connectionLost = true;
      }
    }
  };

  const dispose = () => {
    while (unlisteners.length) unlisteners.pop()?.();
    started = false;
  };

  const refreshTasks = async () => {
    try {
      const before = downloadsEventVersion;
      const tasks = await downloadsApi.listDownloads();
      if (downloadsEventVersion === before) state.tasks = tasks;
    } catch (e) {
      markAria2Error(e);
    }
  };

  const restartEngine = async (): Promise<boolean> => {
    if (state.restarting) return false;
    state.restarting = true;
    try {
      const st = await downloadsApi.restartAria2Engine();
      applyEngineStatus(st);
      if (st.state === 'running') {
        state.connectionLost = false;
        ui.pushToast({ type: 'success', message: 'aria2 下载引擎已重启并运行' });
      }
      await refreshTasks();
      return st.state === 'running';
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'error', message: `重启下载引擎失败：${parseIpcError(e).message}` });
      return false;
    } finally {
      state.restarting = false;
    }
  };

  const retryConnect = async (): Promise<void> => {
    try {
      const st = await downloadsApi.getDownloadEngineStatus();
      applyEngineStatus(st);
      await refreshTasks();
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'error', message: parseIpcError(e).message });
    }
  };

  const addUrlDownloads = async (urls: string[], dir?: string | null): Promise<AddDownloadsResult> => {
    try {
      const res = await downloadsApi.addUrlDownloads(urls, dir || null);
      await refreshTasks();
      return res;
    } catch (e) {
      markAria2Error(e);
      throw e;
    }
  };

  const addCloudDownloads = async (items: FileItem[], dir?: string | null): Promise<AddDownloadsResult | null> => {
    try {
      const res = await downloadsApi.addCloudDownloads(items, dir || null);
      await refreshTasks();
      if (res.failed.length === 0) {
        ui.pushToast({ type: 'success', message: `已加入下载管理（${res.gids.length || items.length} 个任务）` });
      } else {
        ui.pushBatchResult({
          allOk: false,
          title: `成功添加 ${res.gids.length} 个，失败 ${res.failed.length} 个`,
          details: res.failed.map((f) => ({ path: f.path, reason: parseIpcError(f.error).message })),
        });
      }
      return res;
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'error', message: `添加云盘下载失败：${parseIpcError(e).message}` });
      return null;
    }
  };

  const pause = async (gid: string) => {
    try {
      await downloadsApi.pauseDownload(gid);
      await refreshTasks();
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'warning', message: parseIpcError(e).message });
    }
  };

  const resume = async (gid: string) => {
    try {
      await downloadsApi.resumeDownload(gid);
      await refreshTasks();
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'warning', message: parseIpcError(e).message });
    }
  };

  const retry = async (gid: string) => {
    try {
      await downloadsApi.retryDownload(gid);
      ui.pushToast({ type: 'success', message: '已重新提交下载任务' });
      await refreshTasks();
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'error', message: `重试失败：${parseIpcError(e).message}` });
    }
  };

  const remove = async (gid: string): Promise<boolean> => {
    try {
      await downloadsApi.removeDownload(gid);
      state.tasks = state.tasks.filter((t) => t.gid !== gid);
      ui.pushToast({ type: 'success', message: '已移除下载任务记录（本地文件已保留）' });
      return true;
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'error', message: `移除失败：${parseIpcError(e).message}` });
      return false;
    }
  };

  const pauseAll = async () => {
    try {
      await downloadsApi.pauseAllDownloads();
      await refreshTasks();
      ui.pushToast({ type: 'success', message: '已暂停全部下载任务' });
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'error', message: parseIpcError(e).message });
    }
  };

  const resumeAll = async () => {
    try {
      await downloadsApi.resumeAllDownloads();
      await refreshTasks();
      ui.pushToast({ type: 'success', message: '已恢复全部下载任务' });
    } catch (e) {
      markAria2Error(e);
      ui.pushToast({ type: 'error', message: parseIpcError(e).message });
    }
  };

  const clearCompleted = async () => {
    const done = visibleTasks.value.filter((t) => t.status === 'complete' || t.status === 'removed');
    let removed = 0;
    for (const t of done) {
      try {
        await downloadsApi.removeDownload(t.gid);
        removed += 1;
      } catch {
        // continue remaining
      }
    }
    await refreshTasks();
    ui.pushToast({ type: 'success', message: `已清除 ${removed} 条已完成记录（文件保留在磁盘上）` });
  };

  const badgeStatus = computed(() => {
    const s = state.engineStatus?.state;
    if (state.connectionLost || s === 'disconnected' || s === 'error' || s === 'stopped') return 'error';
    if (s === 'running') return 'running';
    return 'starting';
  });

  return {
    state,
    visibleTasks,
    counts,
    activeCount,
    activeSpeedBps,
    filteredTasks,
    showBanner,
    badgeStatus,
    init,
    dispose,
    refreshTasks,
    restartEngine,
    retryConnect,
    addUrlDownloads,
    addCloudDownloads,
    pause,
    resume,
    retry,
    remove,
    pauseAll,
    resumeAll,
    clearCompleted,
  };
}
