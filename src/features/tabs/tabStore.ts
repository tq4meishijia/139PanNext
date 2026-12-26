import { reactive, watch, type WatchStopHandle } from 'vue';
import type { AppStatus } from '../../types/api';
import { useAuthStore } from '../../stores/auth';
import {
  DOMAIN_LABELS,
  captureFilesWorkspace,
  invalidateFilesRequests,
  restoreFilesWorkspace,
  useFilesStore,
  type FilesWorkspaceSnapshot,
} from '../../stores/files';
import { useUiStore, type SectionKey, type ViewMode } from '../../stores/ui';

/**
 * F20 多标签工作区（每个 Tauri 窗口拥有独立的 JS 运行时，因此每个窗口各自持有一组标签）。
 *
 * 存储层（files / ui）仍是全局单例，标签页通过“快照”实现隔离：
 * - 切换前采集当前活动标签的完整工作区（目录/面包屑/域/选择/筛选/排序/分享上下文/滚动位置等）；
 * - 切换时先作废在途请求（invalidateFilesRequests），再恢复目标标签快照并重新向云端同步；
 * - 旧标签的响应因序号失效被丢弃，不会写入新标签的列表/loading/错误。
 *
 * 明确不持久化：刷新页面或重启应用后回到单个标签（不把目录/选择写盘）。
 * 关闭标签只丢弃该标签的快照，绝不取消 downloads / transfers 等应用级传输。
 */

export interface TabWorkspaceState {
  section: SectionKey;
  viewMode: ViewMode;
  files: FilesWorkspaceSnapshot;
  scroll: Record<string, number>;
}

export interface TabItem {
  id: string;
  title: string;
  workspace: TabWorkspaceState;
}

export interface TabsState {
  tabs: TabItem[];
  activeId: string;
  nextId: number;
  ready: boolean;
}

const state = reactive<TabsState>({
  tabs: [],
  activeId: '',
  nextId: 1,
  ready: false,
});

let accountStop: WatchStopHandle | null = null;
let titleStop: WatchStopHandle | null = null;

/** 全新标签的空白工作区：根目录、空列表、无选择（随后会按当前账号重新同步）。 */
export function defaultFilesSnapshot(): FilesWorkspaceSnapshot {
  return {
    domain: 'personal_new',
    cloudId: '',
    crumbs: [{ name: '根目录', path: '/' }],
    history: [],
    historyIndex: -1,
    items: [],
    hasLoaded: false,
    quota: null,
    error: null,
    selectedIds: [],
    anchorId: null,
    sortKey: 'name',
    sortDir: 'asc',
    searchQuery: '',
    treeCache: {},
    treeExpanded: ['root'],
    share: {
      input: '',
      passwordInput: '',
      linkId: '',
      password: '',
      needPassword: false,
      error: '',
      hint: '',
      submitted: false,
      crumbs: [{ name: '分享根目录', nodeId: 'root' }],
      items: [],
    },
  };
}

/** 全局登录账号标识：账号切换（含登录/退出/换号）时用于清空所有标签的旧账号数据。 */
export function accountKeyOf(status: AppStatus | null): string {
  if (!status || !status.loggedIn) return 'anon';
  const acct = (status.account || '').trim() || (status.accountMasked || '').trim();
  return acct ? `acct:${acct}` : 'acct:unknown';
}

function titleFromParts(section: SectionKey, domain: FilesWorkspaceSnapshot['domain'], crumbs: FilesWorkspaceSnapshot['crumbs']): string {
  if (section === 'downloads') return '下载管理';
  if (section === 'uploads') return '上传任务';
  if (section === 'shares' || domain === 'share') return '分享链接';
  const domainLabel = DOMAIN_LABELS[domain] || '文件';
  const c = crumbs[crumbs.length - 1];
  if (!c || !c.path || c.path === '/' || crumbs.length <= 1) return domainLabel;
  return c.name?.trim() || domainLabel;
}

export function titleForWorkspace(ws: TabWorkspaceState): string {
  return titleFromParts(ws.section, ws.files.domain, ws.files.crumbs);
}

/** 读取当前 DOM 中带 [data-tab-scroll] 的滚动容器位置（如文件列表 scrollTop）。 */
export function readScrollState(): Record<string, number> {
  if (typeof document === 'undefined') return {};
  const out: Record<string, number> = {};
  document.querySelectorAll<HTMLElement>('[data-tab-scroll]').forEach((el) => {
    const key = el.dataset.tabScroll;
    if (key) out[key] = el.scrollTop;
  });
  return out;
}

/** 在列表重新渲染后恢复滚动位置（两帧 rAF，确保表格行已出现）。 */
export function applyScrollState(map: Record<string, number>): void {
  if (typeof document === 'undefined') return;
  const run = () => {
    document.querySelectorAll<HTMLElement>('[data-tab-scroll]').forEach((el) => {
      const key = el.dataset.tabScroll;
      if (key && typeof map[key] === 'number') el.scrollTop = map[key];
    });
  };
  if (typeof requestAnimationFrame === 'function') {
    requestAnimationFrame(() => requestAnimationFrame(run));
  } else {
    run();
  }
}

function captureLive(): TabWorkspaceState {
  const ui = useUiStore();
  return {
    section: ui.state.activeSection,
    viewMode: ui.state.viewMode,
    files: captureFilesWorkspace(),
    scroll: readScrollState(),
  };
}

function restoreLive(ws: TabWorkspaceState): void {
  const ui = useUiStore();
  restoreFilesWorkspace(ws.files);
  ui.setSection(ws.section);
  ui.setViewMode(ws.viewMode);
}

/** 把活动标签在真实 store 中的最新状态写回其快照（切换前/新建前调用）。 */
function syncActiveTab(): void {
  const active = state.tabs.find((t) => t.id === state.activeId);
  if (!active) return;
  active.workspace = captureLive();
  active.title = titleForWorkspace(active.workspace);
}

async function resyncActive(): Promise<void> {
  const files = useFilesStore();
  const ui = useUiStore();
  // 文件/分享视图需要重新向云端同步；下载/上传视图是全局队列，直接复用其状态，不重复拉取。
  if (ui.state.activeSection === 'files' || ui.state.activeSection === 'shares') {
    await files.refresh();
  }
}

/**
 * 重新同步成功后恢复该标签的选择：只保留仍存在于新列表中的 id（被删除/移动的项目自动剔除）。
 * runListDir 成功时会清空选择，因此必须在刷新之后重新应用一次。
 */
function restoreSelection(ws: TabWorkspaceState): void {
  const files = useFilesStore();
  if (ws.section !== 'files' && ws.section !== 'shares') return;
  const snap = ws.files;
  const pool = ws.section === 'shares' || snap.domain === 'share' ? files.state.share.items : files.state.items;
  const ids = new Set(pool.map((it) => it.id));
  const kept = snap.selectedIds.filter((id) => ids.has(id));
  if (kept.length) {
    files.state.selectedIds = kept;
    files.state.anchorId = snap.anchorId && ids.has(snap.anchorId) ? snap.anchorId : kept[kept.length - 1];
  }
}

/**
 * 全局账号变化（登录/退出/换号）时：作废在途请求、重置活动工作区、丢弃其它标签页，
 * 确保旧账号的目录/条目/选择绝不会出现在新账号的标签里。不触碰全局传输队列。
 */
export function resetOnAccountChange(): void {
  const files = useFilesStore();
  const ui = useUiStore();
  invalidateFilesRequests();
  files.resetAfterLogout();
  ui.setSection('files');
  const keepId = state.tabs.some((t) => t.id === state.activeId) ? state.activeId : state.tabs[0]?.id || `tab-${state.nextId++}`;
  const ws: TabWorkspaceState = {
    section: 'files',
    viewMode: ui.state.viewMode,
    files: captureFilesWorkspace(),
    scroll: {},
  };
  const tab: TabItem = { id: keepId, title: titleForWorkspace(ws), workspace: ws };
  state.tabs = [tab];
  state.activeId = tab.id;
}

/** 初始化当前窗口的标签栏（App 启动时调用一次）：把当前工作区作为第一个标签。 */
export function initTabs(): void {
  if (state.ready) return;
  const ui = useUiStore();
  const ws: TabWorkspaceState = {
    section: ui.state.activeSection,
    viewMode: ui.state.viewMode,
    files: captureFilesWorkspace(),
    scroll: {},
  };
  const first: TabItem = { id: `tab-${state.nextId++}`, title: titleForWorkspace(ws), workspace: ws };
  state.tabs = [first];
  state.activeId = first.id;
  state.ready = true;

  const auth = useAuthStore();
  if (!accountStop) {
    accountStop = watch(
      () => accountKeyOf(auth.state.status),
      (next, prev) => {
        if (!state.ready || prev === undefined || next === prev) return;
        resetOnAccountChange();
      },
    );
  }
  if (!titleStop) {
    titleStop = watch(
      () => {
        const f = useFilesStore();
        const u = useUiStore();
        return [u.state.activeSection, f.state.domain, f.state.crumbs, f.state.share.linkId] as const;
      },
      () => {
        if (!state.ready) return;
        const active = state.tabs.find((t) => t.id === state.activeId);
        if (!active) return;
        active.title = titleFromParts(ui.state.activeSection, useFilesStore().state.domain, useFilesStore().state.crumbs);
      },
      { deep: true },
    );
  }
}

/** 新建标签页（插入到当前标签右侧）并切换过去；新标签从根目录重新同步。 */
export async function createTab(): Promise<string> {
  if (!state.ready) initTabs();
  syncActiveTab();
  const ui = useUiStore();
  const id = `tab-${state.nextId++}`;
  const ws: TabWorkspaceState = {
    section: 'files',
    viewMode: ui.state.viewMode,
    files: defaultFilesSnapshot(),
    scroll: {},
  };
  const tab: TabItem = { id, title: titleForWorkspace(ws), workspace: ws };
  const activeIdx = state.tabs.findIndex((t) => t.id === state.activeId);
  state.tabs.splice(activeIdx >= 0 ? activeIdx + 1 : state.tabs.length, 0, tab);
  invalidateFilesRequests();
  state.activeId = id;
  restoreLive(ws);
  await resyncActive();
  return id;
}

/**
 * 切换到指定标签：作废旧请求 → 恢复快照（目录/域/视图/选择/筛选）→ 重新同步。
 * 快速连续切换时，每次切换都会递增请求序号，因此更早标签的慢响应不会覆盖当前标签。
 */
export async function activateTab(id: string): Promise<boolean> {
  if (!state.ready) return false;
  if (id === state.activeId) return true;
  const target = state.tabs.find((t) => t.id === id);
  if (!target) return false;
  syncActiveTab();
  invalidateFilesRequests();
  state.activeId = id;
  restoreLive(target.workspace);
  await resyncActive();
  restoreSelection(target.workspace);
  applyScrollState(target.workspace.scroll);
  return true;
}

/**
 * 关闭标签：唯一标签不可关闭；关闭非活动标签不影响当前视图；
 * 关闭活动标签后切到右侧邻居（无则左侧）并重新同步。只丢弃快照，不取消全局传输/下载。
 */
export async function closeTab(id: string): Promise<boolean> {
  const idx = state.tabs.findIndex((t) => t.id === id);
  if (idx < 0) return false;
  if (state.tabs.length <= 1) return false;
  const wasActive = state.activeId === id;
  state.tabs.splice(idx, 1);
  if (!wasActive) return true;
  const next = state.tabs[idx] ?? state.tabs[idx - 1];
  invalidateFilesRequests();
  state.activeId = next.id;
  restoreLive(next.workspace);
  await resyncActive();
  restoreSelection(next.workspace);
  applyScrollState(next.workspace.scroll);
  return true;
}

/** 重排标签（仅调整顺序，不改变活动标签，不触发数据重载）。 */
export function moveTab(id: string, toIndex: number): boolean {
  const from = state.tabs.findIndex((t) => t.id === id);
  if (from < 0) return false;
  const to = Math.max(0, Math.min(state.tabs.length - 1, toIndex));
  if (to === from) return false;
  const [tab] = state.tabs.splice(from, 1);
  state.tabs.splice(to, 0, tab);
  return true;
}

/** 循环切换标签（Ctrl+Tab / Ctrl+Shift+Tab）。 */
export async function cycleTab(delta: number): Promise<boolean> {
  if (!state.ready || state.tabs.length < 2) return false;
  const idx = state.tabs.findIndex((t) => t.id === state.activeId);
  if (idx < 0) return false;
  const n = state.tabs.length;
  const next = state.tabs[(idx + delta + n) % n];
  return activateTab(next.id);
}

/** 按序号激活（Ctrl+1..9）。 */
export async function activateTabIndex(index: number): Promise<boolean> {
  const tab = state.tabs[index];
  if (!tab || tab.id === state.activeId) return false;
  return activateTab(tab.id);
}

/** 仅供测试：复位模块内状态与监听器。 */
export function __resetTabsForTests(): void {
  accountStop?.();
  titleStop?.();
  accountStop = null;
  titleStop = null;
  state.tabs = [];
  state.activeId = '';
  state.nextId = 1;
  state.ready = false;
}

export function useTabsStore() {
  return {
    state,
    initTabs,
    createTab,
    activateTab,
    closeTab,
    moveTab,
    cycleTab,
    activateTabIndex,
    resetOnAccountChange,
  };
}
