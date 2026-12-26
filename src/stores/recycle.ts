/**
 * F01 回收站（personal_new 域）状态与动作。
 *
 * - 列表分页：load(true) 首页 / 刷新，load(false) 加载更多（cursor 续页）。
 * - 还原 / 永久删除 / 清空均由 Rust 命令提交服务端任务并等待终态后才返回；
 *   动作结束后无条件重新拉取首页，以服务端列表为准（超时/部分失败也不会假成功）。
 * - 永久删除与清空必须显式二次确认（confirmDelete / confirmClear）；
 *   确认对话框打开、动作进行中都不会重复提交。
 * - 不触碰任何本地文件（D10），仅调用云端接口。
 */
import { computed, reactive } from 'vue';
import { recycleApi } from '../api/recycle';
import type { RecycleItem, RecycleTaskResult } from '../types/api';
import { parseIpcError, type ParsedIpcError } from '../utils/error';
import { useUiStore } from './ui';

export type RecycleAction = '' | 'restore' | 'delete' | 'clear';

export interface RecycleNotice {
  type: 'progress' | 'success' | 'warning' | 'error';
  message: string;
  /** 部分失败 / 全部失败时的服务端明细（path=文件 ID 或名称，reason=服务端原因）。 */
  details?: { path: string; reason: string }[];
}

export interface RecycleState {
  items: RecycleItem[];
  nextCursor: string;
  hasLoaded: boolean;
  /** 首页加载 / 刷新中。 */
  loading: boolean;
  /** 加载更多中。 */
  loadingMore: boolean;
  /** 首页加载失败（有旧列表时保留旧列表并在顶部提示）。 */
  error: ParsedIpcError | null;
  /** 加载更多失败（仅在“加载更多”区域提示，可重试）。 */
  moreError: string;
  selectedIds: string[];
  action: RecycleAction;
  notice: RecycleNotice | null;
  /** 永久删除二次确认对话框。 */
  confirmDelete: boolean;
  /** 清空回收站二次确认对话框。 */
  confirmClear: boolean;
}

const state = reactive<RecycleState>({
  items: [],
  nextCursor: '',
  hasLoaded: false,
  loading: false,
  loadingMore: false,
  error: null,
  moreError: '',
  selectedIds: [],
  action: '',
  notice: null,
  confirmDelete: false,
  confirmClear: false,
});

/** 防止过期响应（如加载更多返回前已刷新）覆盖新列表。 */
let loadSeq = 0;

const ACTION_LABEL: Record<Exclude<RecycleAction, ''>, string> = {
  restore: '还原',
  delete: '永久删除',
  clear: '清空回收站',
};

function selectionFromItems(): string[] {
  const byId = new Map(state.items.map((it) => [it.id, it]));
  const seen = new Set<string>();
  const out: string[] = [];
  for (const id of state.selectedIds) {
    if (byId.has(id) && !seen.has(id)) {
      seen.add(id);
      out.push(id);
    }
  }
  return out;
}

async function load(reset: boolean): Promise<void> {
  if (reset) {
    // 同一种首页加载不重入；加载更多进行中时允许刷新（旧响应会因 seq 过期被丢弃）。
    if (state.loading) return;
  } else if (state.loading || state.loadingMore || !state.nextCursor) {
    return;
  }
  const seq = ++loadSeq;
  const cursor = state.nextCursor;
  if (reset) {
    state.loading = true;
    state.loadingMore = false;
    state.error = null;
    state.moreError = '';
  } else {
    state.loadingMore = true;
    state.moreError = '';
  }
  try {
    const res = reset ? await recycleApi.list({}) : await recycleApi.list({ cursor });
    if (seq !== loadSeq) return;
    const rawItems = Array.isArray(res?.items) ? res.items : [];
    const incoming = rawItems.filter((it): it is RecycleItem => Boolean(it && typeof it.id === 'string' && it.id));
    if (reset) {
      state.items = incoming;
      // 已选择项若已不在列表（被还原/删除/清空或服务端状态变化）则取消选择。
      const present = new Set(state.items.map((it) => it.id));
      state.selectedIds = state.selectedIds.filter((id) => present.has(id));
    } else {
      const seen = new Set(state.items.map((it) => it.id));
      for (const it of incoming) {
        if (seen.has(it.id)) continue;
        seen.add(it.id);
        state.items.push(it);
      }
    }
    state.nextCursor = typeof res?.nextCursor === 'string' ? res.nextCursor : '';
    state.hasLoaded = true;
    state.error = null;
  } catch (e) {
    if (seq !== loadSeq) return;
    if (reset) {
      // 保留已加载的旧列表，顶部提示刷新失败；首次加载失败则页面进入错误态。
      state.error = parseIpcError(e);
    } else {
      state.moreError = parseIpcError(e).message;
    }
  } finally {
    if (seq === loadSeq) {
      state.loading = false;
      state.loadingMore = false;
    }
  }
}

async function runAction(
  kind: Exclude<RecycleAction, ''>,
  submittedIds: string[],
  call: () => Promise<RecycleTaskResult>,
): Promise<boolean> {
  // 防重复提交：任何动作进行中都直接忽略。
  if (state.action) return false;
  const label = ACTION_LABEL[kind];
  const submitted = submittedIds.length;
  const ui = useUiStore();

  state.action = kind;
  state.notice = {
    type: 'progress',
    message:
      kind === 'clear'
        ? '正在清空回收站，等待服务端任务完成…'
        : `正在${label} ${submitted} 项，等待服务端任务完成…`,
  };

  let completed = false;
  try {
    const res = await call();
    const rawFailures = Array.isArray(res?.failures) ? res.failures : [];
    const failures = rawFailures.filter((f) => f && typeof f === 'object');
    const details = failures.map((f) => ({
      path: typeof f.path === 'string' && f.path ? f.path : '（服务端未返回项目标识）',
      reason: typeof f.error === 'string' && f.error ? f.error : '服务端未给出失败原因',
    }));

    if (kind === 'clear') {
      if (details.length === 0) {
        const msg = '回收站已清空';
        state.notice = { type: 'success', message: msg };
        ui.pushToast({ type: 'success', message: msg });
        // 只做“整批确认成功”的本地收敛；随后仍以服务端刷新结果为准。
        state.items = [];
        state.nextCursor = '';
      } else {
        const msg = `清空回收站未完全成功：${details.length} 项未能删除`;
        state.notice = { type: 'warning', message: `${msg}，请核对下方明细与刷新后的列表。`, details };
        ui.pushToast({ type: 'warning', message: msg, details });
      }
    } else {
      const failedCount = Math.min(details.length, submitted);
      const succeededCount = Math.max(0, submitted - failedCount);
      if (details.length === 0) {
        const msg = kind === 'restore' ? `已还原 ${submitted} 项` : `已永久删除 ${submitted} 项`;
        state.notice = { type: 'success', message: msg };
        ui.pushToast({ type: 'success', message: msg });
        // 整批确认成功：先从本地列表移除，避免刷新期间仍显示已完成项目；随后刷新对账。
        const gone = new Set(submittedIds);
        state.items = state.items.filter((it) => !gone.has(it.id));
      } else if (succeededCount > 0) {
        const msg = `已${label} ${succeededCount} 项，${failedCount} 项失败`;
        state.notice = { type: 'warning', message: `${msg}。失败明细见下方或通知。`, details };
        ui.pushToast({ type: 'warning', message: msg, details });
      } else {
        const msg = `${label}失败：${failedCount} 项均未成功`;
        state.notice = { type: 'error', message: msg, details };
        ui.pushToast({ type: 'error', message: msg, details });
      }
    }
    state.selectedIds = [];
    completed = true;
  } catch (e) {
    const err = parseIpcError(e);
    const msg = `${label}失败：${err.message}`;
    state.notice = { type: 'error', message: msg };
    ui.pushToast({ type: 'error', message: msg });
    completed = false;
  } finally {
    state.action = '';
    state.confirmDelete = false;
    state.confirmClear = false;
    // 无论成功、部分失败、失败还是超时，都重新拉取列表：服务端任务可能已部分生效。
    await load(true);
  }
  return completed;
}

function restoreSelected(): Promise<boolean> {
  if (state.action) return Promise.resolve(false);
  const ids = selectionFromItems();
  if (!ids.length) return Promise.resolve(false);
  return runAction('restore', ids, () => recycleApi.restore(ids));
}

function requestDeleteForever(): void {
  if (state.action || state.loading) return;
  if (!selectionFromItems().length) return;
  state.confirmDelete = true;
}

function cancelDeleteForever(): void {
  if (state.action) return;
  state.confirmDelete = false;
}

function confirmDeleteForever(): Promise<boolean> {
  if (state.action || !state.confirmDelete) return Promise.resolve(false);
  const ids = selectionFromItems();
  if (!ids.length) {
    state.confirmDelete = false;
    return Promise.resolve(false);
  }
  return runAction('delete', ids, () => recycleApi.deleteForever(ids));
}

function requestClear(): void {
  if (state.action || state.loading) return;
  if (!state.items.length) return;
  state.confirmClear = true;
}

function cancelClear(): void {
  if (state.action) return;
  state.confirmClear = false;
}

function confirmClear(): Promise<boolean> {
  if (state.action || !state.confirmClear) return Promise.resolve(false);
  return runAction('clear', [], () => recycleApi.clear());
}

function dismissNotice(): void {
  if (state.action) return;
  state.notice = null;
}

function toggleSelect(id: string): void {
  if (state.action) return;
  if (!state.items.some((it) => it.id === id)) return;
  const idx = state.selectedIds.indexOf(id);
  if (idx >= 0) state.selectedIds.splice(idx, 1);
  else state.selectedIds.push(id);
}

function selectAll(): void {
  if (state.action) return;
  if (allSelected.value) state.selectedIds = [];
  else state.selectedIds = state.items.map((it) => it.id);
}

function clearSelection(): void {
  if (state.action) return;
  state.selectedIds = [];
}

/** 清空视图状态并作废在途响应（切换/退出登录时调用，避免残留上一个账号的回收站内容）。 */
function reset(): void {
  loadSeq += 1;
  state.items = [];
  state.nextCursor = '';
  state.hasLoaded = false;
  state.loading = false;
  state.loadingMore = false;
  state.error = null;
  state.moreError = '';
  state.selectedIds = [];
  state.action = '';
  state.notice = null;
  state.confirmDelete = false;
  state.confirmClear = false;
}

const selectedItems = computed(() => {
  const picked = new Set(state.selectedIds);
  return state.items.filter((it) => picked.has(it.id));
});
const selectedCount = computed(() => selectedItems.value.length);
const allSelected = computed(
  () => state.items.length > 0 && state.items.every((it) => state.selectedIds.includes(it.id)),
);
const busy = computed(() => state.action !== '');
const hasMore = computed(() => Boolean(state.nextCursor));

export function useRecycleStore() {
  return {
    state,
    selectedItems,
    selectedCount,
    allSelected,
    busy,
    hasMore,
    load: (reset = true) => load(reset),
    refresh: () => load(true),
    loadMore: () => load(false),
    reset,
    restoreSelected,
    requestDeleteForever,
    cancelDeleteForever,
    confirmDeleteForever,
    requestClear,
    cancelClear,
    confirmClear,
    dismissNotice,
    toggleSelect,
    selectAll,
    clearSelection,
  };
}

/** 仅供测试：重置模块级状态。 */
export function __resetRecycleStoreForTests(): void {
  reset();
}
