import { computed, reactive } from 'vue';
import type { UnlistenFn } from '@tauri-apps/api/event';
import type {
  UpdateActivity,
  UpdateFailure,
  UpdateProgress,
  UpdateSnapshot,
} from '../types/api';
import { updaterApi } from '../api/updater';
import { listenSafe } from '../api/client';
import { downloadsApi } from '../api/downloads';
import { transfersApi } from '../api/transfers';
import { parseIpcError } from '../utils/error';

export const UPDATE_STATUS_EVENT = 'update://status';
export const UPDATE_PROGRESS_EVENT = 'update://progress';

function initialSnapshot(): UpdateSnapshot {
  return {
    currentVersion: '',
    configured: true,
    phase: 'idle',
    update: null,
    progress: null,
    error: null,
    canCancel: false,
  };
}

interface UpdaterState {
  dialogOpen: boolean;
  snapshot: UpdateSnapshot;
  statusLoading: boolean;
  statusError: UpdateFailure | null;
  notice: UpdateFailure | null;
  checkPending: boolean;
  downloadPending: boolean;
  installPending: boolean;
  pausingTasks: boolean;
  activityLoading: boolean;
  restartPending: boolean;
  confirmOpen: boolean;
  confirmPurpose: 'install' | 'restart';
  activity: UpdateActivity | null;
}

const state = reactive<UpdaterState>({
  dialogOpen: false,
  snapshot: initialSnapshot(),
  statusLoading: false,
  statusError: null,
  notice: null,
  checkPending: false,
  downloadPending: false,
  installPending: false,
  pausingTasks: false,
  activityLoading: false,
  restartPending: false,
  confirmOpen: false,
  confirmPurpose: 'install',
  activity: null,
});

let initialized = false;
let initPromise: Promise<void> | null = null;
const unlisteners: UnlistenFn[] = [];

function applySnapshot(snapshot: UpdateSnapshot): void {
  state.snapshot = snapshot;
  state.statusError = null;
}

/** Progress events are real byte counts; only accepted while actually downloading. */
function applyProgress(progress: UpdateProgress): void {
  if (state.snapshot.phase !== 'downloading') return;
  state.snapshot = { ...state.snapshot, progress };
}

function toFailure(e: unknown, stage: string): UpdateFailure {
  const p = parseIpcError(e);
  return { code: p.code, message: p.message.trim(), stage };
}

function isGuardWithoutStateChange(code: string): boolean {
  return (
    code === 'ERR_UPDATE_BUSY' ||
    code === 'ERR_UPDATE_BUSY_READY' ||
    code === 'ERR_UPDATE_PENDING_RESTART'
  );
}

const phase = computed(() => state.snapshot.phase);
const error = computed<UpdateFailure | null>(() => {
  const failure = state.snapshot.error;
  if (
    failure &&
    (state.snapshot.phase === 'failed' || state.snapshot.phase === 'notConfigured')
  ) {
    return failure;
  }
  return state.notice;
});
const modalLocked = computed(
  () =>
    state.snapshot.phase === 'downloading' ||
    state.snapshot.phase === 'installing' ||
    state.downloadPending ||
    state.installPending ||
    state.restartPending ||
    state.pausingTasks ||
    state.activityLoading,
);

/** Bind update events once. No timer, no polling and no automatic check. */
async function init(): Promise<void> {
  if (initialized) return;
  if (initPromise) return initPromise;
  initPromise = (async () => {
    const stops = await Promise.all([
      listenSafe<UpdateSnapshot>(UPDATE_STATUS_EVENT, applySnapshot),
      listenSafe<UpdateProgress>(UPDATE_PROGRESS_EVENT, applyProgress),
    ]);
    unlisteners.push(...stops);
    initialized = true;
  })();
  try {
    await initPromise;
  } catch (e) {
    initPromise = null;
    throw e;
  }
}

async function refreshStatus(): Promise<void> {
  state.statusLoading = true;
  try {
    applySnapshot(await updaterApi.getStatus());
  } catch (e) {
    state.statusError = toFailure(e, 'status');
  } finally {
    state.statusLoading = false;
  }
}

async function openDialog(): Promise<void> {
  state.dialogOpen = true;
  state.notice = null;
  state.confirmOpen = false;
  state.confirmPurpose = 'install';
  state.activity = null;
  await refreshStatus();
}

function closeDialog(): void {
  if (modalLocked.value) return;
  state.dialogOpen = false;
  state.confirmOpen = false;
  state.confirmPurpose = 'install';
  state.activity = null;
  state.notice = null;
}

/** BaseModal's close request: cancel the confirmation first, not the dialog. */
function handleModalClose(): void {
  if (state.confirmOpen) {
    cancelConfirm();
    return;
  }
  closeDialog();
}

async function check(): Promise<void> {
  if (state.checkPending) return;
  const previous = state.snapshot;
  if (
    previous.phase === 'checking' ||
    previous.phase === 'downloading' ||
    previous.phase === 'installing' ||
    previous.phase === 'readyToInstall' ||
    previous.phase === 'installedPendingRestart'
  ) {
    return;
  }
  if (!previous.configured) return;

  state.checkPending = true;
  state.notice = null;
  // Reflect the guarded backend transition immediately; replace with the
  // authoritative snapshot as soon as the command/status event arrives.
  state.snapshot = {
    ...previous,
    phase: 'checking',
    update: null,
    progress: null,
    error: null,
  };
  try {
    applySnapshot(await updaterApi.check());
  } catch (e) {
    const failure = toFailure(e, 'check');
    if (isGuardWithoutStateChange(failure.code)) {
      state.snapshot = previous;
      state.notice = failure;
    } else if (
      failure.code === 'ERR_UPDATE_NOT_CONFIGURED' ||
      failure.code === 'ERR_UPDATE_CONFIG_INVALID'
    ) {
      state.snapshot = {
        ...previous,
        configured: false,
        phase: 'notConfigured',
        update: null,
        progress: null,
        error: failure,
      };
    } else if (state.snapshot.phase !== 'failed') {
      // Covers transport/invoke failures before any event arrived; the
      // sanitized backend error is kept when an event already set Failed.
      state.snapshot = {
        ...state.snapshot,
        phase: 'failed',
        update: null,
        progress: null,
        error: failure,
      };
    }
  } finally {
    state.checkPending = false;
  }
}

async function download(): Promise<void> {
  if (state.downloadPending) return;
  const previous = state.snapshot;
  const canDownload =
    previous.phase === 'available' ||
    (previous.phase === 'failed' && previous.error?.stage === 'download');
  if (!canDownload) return;

  state.downloadPending = true;
  state.notice = null;
  state.snapshot = {
    ...previous,
    phase: 'downloading',
    progress: { downloadedBytes: 0, totalBytes: null, percent: null },
    error: null,
  };
  try {
    applySnapshot(await updaterApi.download());
  } catch (e) {
    const failure = toFailure(e, 'download');
    if (state.snapshot.phase === 'downloading') {
      // The backend reported a real failure (network, manifest, signature or
      // installer payload) and never returned verified bytes.
      state.snapshot = { ...state.snapshot, phase: 'failed', progress: null, error: failure };
    } else if (state.snapshot.phase !== 'failed') {
      // Guard rejection before any backend state change (e.g. busy/not ready).
      state.snapshot = previous;
      state.notice = failure;
    }
  } finally {
    state.downloadPending = false;
  }
}

/** Fetch authoritative active transfer counts, then show confirmation. */
async function beginInstall(): Promise<void> {
  if (state.installPending || state.pausingTasks || state.activityLoading) return;
  const current = state.snapshot;
  const canInstall =
    current.phase === 'readyToInstall' ||
    (current.phase === 'failed' && current.error?.stage === 'install');
  if (!canInstall) return;
  state.notice = null;
  state.activityLoading = true;
  try {
    state.activity = await updaterApi.getActivity();
    state.confirmPurpose = 'install';
    state.confirmOpen = true;
  } catch (e) {
    state.notice = toFailure(e, 'install');
  } finally {
    state.activityLoading = false;
  }
}

function cancelConfirm(): void {
  if (state.installPending || state.restartPending || state.pausingTasks || state.activityLoading) return;
  state.confirmOpen = false;
  state.confirmPurpose = 'install';
  state.activity = null;
  state.notice = null;
}

/**
 * Ask the existing queue APIs to pause each active task, then re-read the
 * backend's authoritative counts. Installation only proceeds if zero remain;
 * no transfer state is fabricated or mutated here directly.
 */
async function pauseAndContinue(): Promise<void> {
  if (state.installPending || state.restartPending || state.pausingTasks || state.activityLoading) return;
  const activity = state.activity;
  if (!activity) return;
  const purpose = state.confirmPurpose;
  state.pausingTasks = true;
  state.notice = null;
  try {
    const operations = [
      ...activity.uploadIds.map((id) => transfersApi.pauseTransfer(id)),
      ...activity.downloadIds.map((gid) => downloadsApi.pauseDownload(gid)),
    ];
    const results = await Promise.allSettled(operations);
    const remaining = await updaterApi.getActivity();
    state.activity = remaining;
    if (remaining.total > 0) {
      const failed = results.filter((r) => r.status === 'rejected').length;
      state.notice = {
        code: 'ERR_UPDATE_ACTIVE_TASKS',
        message:
          failed > 0
            ? `有 ${failed} 个任务未能暂停，仍有 ${remaining.uploads} 个上传、${remaining.downloads} 个下载处于活动状态，尚未开始${purpose === 'restart' ? '重启' : '安装'}。`
            : `仍有 ${remaining.uploads} 个上传、${remaining.downloads} 个下载处于活动状态，尚未开始${purpose === 'restart' ? '重启' : '安装'}。`,
        stage: purpose,
      };
      return;
    }
  } catch (e) {
    state.notice = toFailure(e, purpose);
    return;
  } finally {
    state.pausingTasks = false;
  }
  if (purpose === 'restart') await performRestart(false);
  else await performInstall(false);
}

/**
 * Start the real installer. With zero active tasks, plain confirmation is
 * enough; with active tasks the user must explicitly choose continue, which
 * sets confirmActiveTasks. The backend re-reads the queues immediately before
 * launching the installer; this flag authorizes interrupting tasks that are
 * active at that point, including tasks started after the warning was shown.
 */
async function performInstall(confirmActiveTasks: boolean): Promise<void> {
  if (state.confirmPurpose !== 'install' || state.installPending || state.restartPending || state.pausingTasks) return;
  const previous = state.snapshot;
  state.installPending = true;
  state.notice = null;
  try {
    const snapshot = await updaterApi.install(confirmActiveTasks);
    state.confirmOpen = false;
    state.confirmPurpose = 'install';
    state.activity = null;
    applySnapshot(snapshot);
  } catch (e) {
    const failure = toFailure(e, 'install');
    if (failure.code === 'ERR_UPDATE_ACTIVE_TASKS') {
      state.snapshot = previous;
      state.confirmOpen = true;
      state.notice = failure;
      try {
        state.activity = await updaterApi.getActivity();
      } catch (refreshError) {
        state.confirmOpen = false;
        state.activity = null;
        state.notice = toFailure(refreshError, 'install');
      }
    } else if (failure.code === 'ERR_UPDATE_BUSY' || failure.code === 'ERR_UPDATE_PENDING_RESTART') {
      state.snapshot = previous;
      state.notice = failure;
    } else {
      // Backend install failures keep the previous version installed and emit
      // Failed. If no event was received, surface the sanitized error locally.
      if (state.snapshot.phase !== 'failed') {
        state.snapshot = { ...previous, phase: 'failed', progress: null, error: failure };
      }
      state.confirmOpen = false;
      state.confirmPurpose = 'install';
      state.activity = null;
    }
  } finally {
    state.installPending = false;
  }
}

/** Read activities afresh before offering an explicit restart confirmation. */
async function beginRestart(): Promise<void> {
  if (
    state.restartPending ||
    state.installPending ||
    state.pausingTasks ||
    state.activityLoading ||
    state.snapshot.phase !== 'installedPendingRestart'
  ) {
    return;
  }
  state.notice = null;
  state.activityLoading = true;
  try {
    state.activity = await updaterApi.getActivity();
    state.confirmPurpose = 'restart';
    state.confirmOpen = true;
  } catch (e) {
    state.notice = toFailure(e, 'restart');
  } finally {
    state.activityLoading = false;
  }
}

/**
 * Relaunch only after confirmation. The backend re-reads the transfer queues
 * at this point and requires confirmation when any task is active. Continuing
 * authorizes interrupting tasks that are active at that point, including any
 * started after the warning was shown.
 */
async function performRestart(confirmActiveTasks: boolean): Promise<void> {
  if (
    state.confirmPurpose !== 'restart' ||
    state.restartPending ||
    state.installPending ||
    state.pausingTasks ||
    state.snapshot.phase !== 'installedPendingRestart'
  ) {
    return;
  }
  state.restartPending = true;
  state.notice = null;
  try {
    // On success app.restart() terminates this process; it never resolves.
    await updaterApi.restart(confirmActiveTasks);
    state.confirmOpen = false;
    state.confirmPurpose = 'install';
    state.activity = null;
  } catch (e) {
    const failure = toFailure(e, 'restart');
    if (failure.code === 'ERR_UPDATE_ACTIVE_TASKS') {
      state.confirmOpen = true;
      state.notice = failure;
      try {
        state.activity = await updaterApi.getActivity();
      } catch (refreshError) {
        state.confirmOpen = false;
        state.confirmPurpose = 'install';
        state.activity = null;
        state.notice = toFailure(refreshError, 'restart');
      }
    } else {
      state.confirmOpen = false;
      state.confirmPurpose = 'install';
      state.activity = null;
      state.notice = failure;
    }
  } finally {
    state.restartPending = false;
  }
}

async function performConfirm(confirmActiveTasks: boolean): Promise<void> {
  if (state.confirmPurpose === 'restart') await performRestart(confirmActiveTasks);
  else await performInstall(confirmActiveTasks);
}

export function useUpdaterStore() {
  return {
    state,
    phase,
    error,
    modalLocked,
    init,
    refreshStatus,
    openDialog,
    closeDialog,
    handleModalClose,
    check,
    download,
    beginInstall,
    cancelConfirm,
    pauseAndContinue,
    performInstall,
    beginRestart,
    performRestart,
    performConfirm,
  };
}
