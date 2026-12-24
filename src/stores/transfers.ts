import { computed, reactive } from 'vue';
import type { TransferTask, TransferUpdatedPayload } from '../types/api';
import { transfersApi } from '../api/transfers';
import { listenSafe } from '../api/client';
import { parseIpcError } from '../utils/error';
import { useUiStore } from './ui';
import type { UnlistenFn } from '@tauri-apps/api/event';

export type UploadFilter = 'all' | 'active' | 'completed' | 'failed';

interface TransferState {
  uploadTasks: TransferTask[];
  loading: boolean;
  drawerOpen: boolean;
  filter: UploadFilter;
  searchQuery: string;
}

const state = reactive<TransferState>({
  uploadTasks: [],
  loading: false,
  drawerOpen: false,
  filter: 'all',
  searchQuery: '',
});

let started = false;
const unlisteners: UnlistenFn[] = [];

export function useTransferStore() {
  const ui = useUiStore();

  const activeUploads = computed(
    () => state.uploadTasks.filter((t) => t.status === 'queued' || t.status === 'running').length,
  );
  const uploadSpeedBps = computed(() =>
    state.uploadTasks
      .filter((t) => t.status === 'running')
      .reduce((s, t) => s + (t.speedBps || 0), 0),
  );
  const hasFinished = computed(() =>
    state.uploadTasks.some((t) => ['completed', 'failed', 'canceled'].includes(t.status)),
  );

  const filteredTasks = computed(() => {
    const q = state.searchQuery.trim().toLowerCase();
    return state.uploadTasks.filter((t) => {
      if (state.filter === 'active' && !(t.status === 'queued' || t.status === 'running' || t.status === 'paused')) return false;
      if (state.filter === 'completed' && t.status !== 'completed') return false;
      if (state.filter === 'failed' && t.status !== 'failed' && t.status !== 'canceled') return false;
      if (q && !`${t.name} ${t.remotePath}`.toLowerCase().includes(q)) return false;
      return true;
    });
  });

  const mergeTask = (task: TransferTask) => {
    const idx = state.uploadTasks.findIndex((t) => t.id === task.id);
    if (idx >= 0) state.uploadTasks[idx] = task;
    else state.uploadTasks.unshift(task);
  };

  const loadAll = async () => {
    try {
      state.uploadTasks = await transfersApi.listTransfers();
    } catch {
      // backend may not be ready in preview
    }
  };

  const init = async () => {
    if (started) return;
    started = true;
    state.loading = true;
    await loadAll();
    state.loading = false;
    unlisteners.push(
      await listenSafe<TransferUpdatedPayload>('transfer://updated', (payload) => {
        if (payload && payload.task) mergeTask(payload.task);
      }),
    );
  };

  const dispose = () => {
    while (unlisteners.length) unlisteners.pop()?.();
    started = false;
  };

  const enqueueUpload = async (localPaths: string[], remoteDir: string): Promise<boolean> => {
    try {
      const res = await transfersApi.enqueueUpload(localPaths, remoteDir);
      ui.pushToast({ type: 'success', message: `已添加 ${res.taskIds.length} 个上传任务` });
      return true;
    } catch (e) {
      ui.pushToast({ type: 'error', message: `上传入队失败：${parseIpcError(e).message}` });
      return false;
    }
  };

  const action = async (kind: 'pause' | 'resume' | 'cancel' | 'retry', taskId: string) => {
    try {
      if (kind === 'pause') await transfersApi.pauseTransfer(taskId);
      else if (kind === 'resume') await transfersApi.resumeTransfer(taskId);
      else if (kind === 'cancel') await transfersApi.cancelTransfer(taskId);
      else await transfersApi.retryTransfer(taskId);
    } catch (e) {
      ui.pushToast({ type: 'warning', message: parseIpcError(e).message });
    }
  };

  const clearCompleted = async () => {
    try {
      await transfersApi.clearCompletedTransfers();
      await loadAll();
      ui.pushToast({ type: 'success', message: '已清除已完成的上传记录' });
    } catch (e) {
      ui.pushToast({ type: 'error', message: parseIpcError(e).message });
    }
  };

  const pauseAll = async () => {
    const targets = state.uploadTasks.filter((t) => t.status === 'running' || t.status === 'queued');
    for (const t of targets) await action('pause', t.id);
  };

  const resumeAll = async () => {
    const targets = state.uploadTasks.filter((t) => t.status === 'paused');
    for (const t of targets) await action('resume', t.id);
  };

  const toggleDrawer = () => {
    state.drawerOpen = !state.drawerOpen;
  };

  return {
    state,
    activeUploads,
    uploadSpeedBps,
    hasFinished,
    filteredTasks,
    init,
    dispose,
    loadAll,
    enqueueUpload,
    action,
    clearCompleted,
    pauseAll,
    resumeAll,
    toggleDrawer,
  };
}
