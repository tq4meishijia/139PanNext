import { computed, reactive } from 'vue';
import type {
  BatchOpResult,
  FileItem,
  ListDirRequest,
  Quota,
  StorageDomain,
} from '../types/api';
import { cloudApi } from '../api/cloud';
import { downloadsApi } from '../api/downloads';
import { transfersApi } from '../api/transfers';
import { parseIpcError, type ParsedIpcError } from '../utils/error';
import { currentCrumb, sliceCrumbsTo, type Crumb } from '../utils/breadcrumb';
import {
  filterItems,
  isInvalidMoveTarget,
  joinRemotePath,
  parentRemotePath,
  rangeSelection,
  sortItems,
  summarizeBatch,
  toggleSelection,
  type SortDir,
  type SortKey,
} from '../utils/fileOps';
import { parseShareInput, caIdFromNode } from '../utils/share';
import { useUiStore } from './ui';
import { useAuthStore } from './auth';
import { useSettingsStore } from './settings';

export const DOMAIN_LABELS: Record<StorageDomain, string> = {
  personal_new: '个人云新版',
  personal: '个人云旧版',
  family: '家庭云',
  group: '共享群',
  share: '分享链接',
};

interface ShareState {
  input: string;
  passwordInput: string;
  linkId: string;
  password: string;
  needPassword: boolean;
  loading: boolean;
  error: string;
  hint: string;
  submitted: boolean;
  crumbs: Crumb[];
  items: FileItem[];
}

interface FilesState {
  domain: StorageDomain;
  cloudId: string;
  crumbs: Crumb[];
  history: { domain: StorageDomain; cloudId: string; crumbs: Crumb[] }[];
  historyIndex: number;
  items: FileItem[];
  loading: boolean;
  error: ParsedIpcError | null;
  hasLoaded: boolean;
  quota: Quota | null;
  selectedIds: string[];
  anchorId: string | null;
  sortKey: SortKey;
  sortDir: SortDir;
  searchQuery: string;
  renamingId: string | null;
  mkdirOpen: boolean;
  moveCopyMode: 'move' | 'copy' | null;
  deleteItems: FileItem[];
  deleteOpen: boolean;
  downloadConfirmItems: FileItem[];
  downloadConfirmOpen: boolean;
  directLink: { open: boolean; fileName: string; url: string; error: string };
  treeCache: Record<string, FileItem[]>;
  treeExpanded: string[];
  treeLoading: string[];
  treeErrors: string[];
  share: ShareState;
}

function makeRootCrumbs(domain: StorageDomain): Crumb[] {
  return [{ name: domain === 'share' ? '分享根目录' : '根目录', path: '/' }];
}

const state = reactive<FilesState>({
  domain: 'personal_new',
  cloudId: '',
  crumbs: makeRootCrumbs('personal_new'),
  history: [],
  historyIndex: -1,
  items: [],
  loading: false,
  error: null,
  hasLoaded: false,
  quota: null,
  selectedIds: [],
  anchorId: null,
  sortKey: 'name',
  sortDir: 'asc',
  searchQuery: '',
  renamingId: null,
  mkdirOpen: false,
  moveCopyMode: null,
  deleteItems: [],
  deleteOpen: false,
  downloadConfirmItems: [],
  downloadConfirmOpen: false,
  directLink: { open: false, fileName: '', url: '', error: '' },
  treeCache: {},
  treeExpanded: ['root'],
  treeLoading: [],
  treeErrors: [],
  share: {
    input: '',
    passwordInput: '',
    linkId: '',
    password: '',
    needPassword: false,
    loading: false,
    error: '',
    hint: '',
    submitted: false,
    crumbs: [{ name: '分享根目录', nodeId: 'root' }],
    items: [],
  },
});

let seq = 0;
let shareSeq = 0;

/**
 * F20 多标签：一个标签页的文件工作区快照（不含进行中的请求/loading/弹窗等瞬态）。
 * 目录、面包屑、域、账号域内配额、列表、筛选/排序/选择、分享上下文与目录树缓存。
 */
export interface FilesWorkspaceSnapshot {
  domain: StorageDomain;
  cloudId: string;
  crumbs: Crumb[];
  history: { domain: StorageDomain; cloudId: string; crumbs: Crumb[] }[];
  historyIndex: number;
  items: FileItem[];
  hasLoaded: boolean;
  quota: Quota | null;
  error: ParsedIpcError | null;
  selectedIds: string[];
  anchorId: string | null;
  sortKey: SortKey;
  sortDir: SortDir;
  searchQuery: string;
  treeCache: Record<string, FileItem[]>;
  treeExpanded: string[];
  share: {
    input: string;
    passwordInput: string;
    linkId: string;
    password: string;
    needPassword: boolean;
    error: string;
    hint: string;
    submitted: boolean;
    crumbs: Crumb[];
    items: FileItem[];
  };
}

/** 采集当前活动标签页的工作区（深拷贝，避免后续响应/选择改动污染快照）。 */
export function captureFilesWorkspace(): FilesWorkspaceSnapshot {
  const raw: FilesWorkspaceSnapshot = {
    domain: state.domain,
    cloudId: state.cloudId,
    crumbs: state.crumbs,
    history: state.history,
    historyIndex: state.historyIndex,
    items: state.items,
    hasLoaded: state.hasLoaded,
    quota: state.quota,
    error: state.error,
    selectedIds: state.selectedIds,
    anchorId: state.anchorId,
    sortKey: state.sortKey,
    sortDir: state.sortDir,
    searchQuery: state.searchQuery,
    treeCache: state.treeCache,
    treeExpanded: state.treeExpanded,
    share: {
      input: state.share.input,
      passwordInput: state.share.passwordInput,
      linkId: state.share.linkId,
      password: state.share.password,
      needPassword: state.share.needPassword,
      error: state.share.error,
      hint: state.share.hint,
      submitted: state.share.submitted,
      crumbs: state.share.crumbs,
      items: state.share.items,
    },
  };
  return JSON.parse(JSON.stringify(raw)) as FilesWorkspaceSnapshot;
}

/**
 * 切换标签前作废旧请求：递增列表/分享序号，旧响应即使晚到也会在同一处被丢弃，
 * 不会写入新标签的目录/列表/loading；同时复位 loading 标志。
 */
export function invalidateFilesRequests(): void {
  seq += 1;
  shareSeq += 1;
  state.loading = false;
  state.share.loading = false;
}

/** 把快照恢复为活动标签页的工作区；所有弹窗/重命名/loading 等瞬态一律复位。 */
export function restoreFilesWorkspace(snap: FilesWorkspaceSnapshot): void {
  const s = JSON.parse(JSON.stringify(snap)) as FilesWorkspaceSnapshot;
  state.domain = s.domain;
  state.cloudId = s.cloudId;
  state.crumbs = s.crumbs;
  state.history = s.history;
  state.historyIndex = s.historyIndex;
  state.items = s.items;
  state.hasLoaded = s.hasLoaded;
  state.quota = s.quota;
  state.error = s.error;
  state.selectedIds = s.selectedIds;
  state.anchorId = s.anchorId;
  state.sortKey = s.sortKey;
  state.sortDir = s.sortDir;
  state.searchQuery = s.searchQuery;
  state.treeCache = s.treeCache;
  state.treeExpanded = s.treeExpanded;
  state.treeLoading = [];
  state.treeErrors = [];
  state.share = { ...s.share, loading: false };
  // 瞬态 UI 状态不跨标签保留。
  state.loading = false;
  state.renamingId = null;
  state.mkdirOpen = false;
  state.moveCopyMode = null;
  state.deleteItems = [];
  state.deleteOpen = false;
  state.downloadConfirmItems = [];
  state.downloadConfirmOpen = false;
  state.directLink = { open: false, fileName: '', url: '', error: '' };
}

export function useFilesStore() {
  const ui = useUiStore();
  const auth = useAuthStore();
  const settings = useSettingsStore();

  const isShareView = computed(
    () => ui.state.activeSection === 'shares' || (ui.state.activeSection === 'files' && state.domain === 'share'),
  );
  const canWrite = computed(() => auth.loggedIn.value && state.domain === 'personal_new' && !isShareView.value);
  const currentPath = computed(() => currentCrumb(state.crumbs).path || '/');
  const visibleItems = computed(() =>
    sortItems(filterItems(state.items, state.searchQuery), { key: state.sortKey, dir: state.sortDir }),
  );
  const displayItems = computed(() => (isShareView.value ? state.share.items : visibleItems.value));
  const selectedItems = computed(() =>
    state.items.filter((it) => state.selectedIds.includes(it.id)),
  );
  const shareSelectedItems = computed(() => state.items);

  function recordHistory() {
    state.history = state.history.slice(0, state.historyIndex + 1);
    state.history.push({ domain: state.domain, cloudId: state.cloudId, crumbs: JSON.parse(JSON.stringify(state.crumbs)) });
    if (state.history.length > 50) state.history.shift();
    state.historyIndex = state.history.length - 1;
  }

  async function runListDir(req: ListDirRequest): Promise<void> {
    const mySeq = ++seq;
    state.loading = true;
    state.error = null;
    try {
      const res = await cloudApi.listDir(req);
      if (mySeq !== seq) return;
      state.items = res.items || [];
      state.hasLoaded = true;
      if (res.quota) {
        state.quota = res.quota;
        auth.setQuota(res.quota);
      }
      state.selectedIds = [];
      state.anchorId = null;
      state.renamingId = null;
      if (!state.treeCache.root) void loadTreeChildren('root', '/', undefined, false);
    } catch (e) {
      if (mySeq !== seq) return;
      const parsed = parseIpcError(e);
      state.error = parsed;
      if (!state.hasLoaded) state.items = [];
      if (parsed.code === 'ERR_AUTH_EXPIRED') auth.state.status && (auth.state.status.loggedIn = false);
    } finally {
      if (mySeq === seq) state.loading = false;
    }
  }

  async function refresh(): Promise<void> {
    if (isShareView.value) {
      if (state.share.linkId) await reloadShareNode();
      return;
    }
    if (!auth.loggedIn.value) {
      state.items = [];
      state.hasLoaded = false;
      return;
    }
    const c = currentCrumb(state.crumbs);
    await runListDir({
      path: c.path || null,
      folderId: c.folderId || null,
      domain: state.domain,
      cloudId: state.cloudId || null,
    });
  }

  async function navigateTo(index: number): Promise<void> {
    if (index < 0 || index >= state.crumbs.length) return;
    state.crumbs = sliceCrumbsTo(state.crumbs, index);
    recordHistory();
    await refresh();
  }

  async function goBack(): Promise<void> {
    if (state.historyIndex <= 0) return;
    seq += 1;
    shareSeq += 1;
    closeWriteDialogs();
    state.historyIndex -= 1;
    const snap = state.history[state.historyIndex];
    if (!snap) return;
    state.domain = snap.domain;
    state.cloudId = snap.cloudId;
    state.crumbs = JSON.parse(JSON.stringify(snap.crumbs));
    await refresh();
  }

  async function goForward(): Promise<void> {
    if (state.historyIndex >= state.history.length - 1) return;
    seq += 1;
    shareSeq += 1;
    closeWriteDialogs();
    state.historyIndex += 1;
    const snap = state.history[state.historyIndex];
    if (!snap) return;
    state.domain = snap.domain;
    state.cloudId = snap.cloudId;
    state.crumbs = JSON.parse(JSON.stringify(snap.crumbs));
    await refresh();
  }

  async function goUp(): Promise<void> {
    if (state.crumbs.length > 1) await navigateTo(state.crumbs.length - 2);
  }

  async function setDomain(domain: StorageDomain, cloudId?: string): Promise<void> {
    const prevDomain = state.domain;
    seq += 1; // 递增请求代次，令旧域在途列表响应失效
    shareSeq += 1;
    closeWriteDialogs();
    state.domain = domain;
    state.cloudId = cloudId !== undefined ? cloudId : domain === prevDomain ? state.cloudId : '';
    state.crumbs = makeRootCrumbs(domain);
    state.error = null;
    state.hasLoaded = false;
    state.items = [];
    state.treeCache = {};
    state.treeExpanded = ['root'];
    state.selectedIds = [];
    recordHistory();
    if (domain === 'share') {
      ui.setSection('shares');
      return;
    }
    ui.setSection('files');
    if (auth.loggedIn.value) await refresh();
  }

  async function setCloudId(value: string): Promise<void> {
    state.cloudId = value.trim();
    if (state.domain === 'family' || state.domain === 'group') {
      state.crumbs = makeRootCrumbs(state.domain);
      state.hasLoaded = false;
      await refresh();
    }
  }

  async function openItem(item: FileItem): Promise<void> {
    if (isShareView.value) {
      if (item.isDir) await openShareDir(item);
      return;
    }
    if (item.isDir) {
      const nextPath = item.path && item.path.startsWith('/') && item.path.endsWith(item.name)
        ? item.path
        : joinRemotePath(currentPath.value, item.name);
      state.crumbs = [...state.crumbs, { name: item.name, path: nextPath, folderId: item.id }];
      recordHistory();
      await refresh();
    } else {
      await downloadFiles([item]);
    }
  }

  async function openBreadcrumb(index: number): Promise<void> {
    if (isShareView.value) {
      await navigateShareCrumb(index);
      return;
    }
    await navigateTo(index);
  }

  async function loadTreeChildren(key: string, path?: string, folderId?: string, force = false): Promise<void> {
    if (!auth.loggedIn.value || state.domain === 'share') return;
    if (!force && state.treeCache[key]) return;
    if (!state.treeLoading.includes(key)) state.treeLoading.push(key);
    state.treeErrors = state.treeErrors.filter((k) => k !== key);
    const reqDomain = state.domain;
    const reqCloudId = state.cloudId;
    const reqSeq = seq;
    try {
      const res = await cloudApi.listDir({
        path: path || null,
        folderId: folderId || null,
        domain: reqDomain,
        cloudId: reqCloudId || null,
      });
      if (reqSeq !== seq || reqDomain !== state.domain || reqCloudId !== state.cloudId) return;
      state.treeCache[key] = res.items.filter((it) => it.isDir);
      const rootFolderId = res.folderId;
      if (key === 'root' && rootFolderId && state.crumbs[0]) {
        state.crumbs[0] = { ...state.crumbs[0], folderId: state.crumbs[0].folderId || rootFolderId };
      }
    } catch {
      if (reqSeq !== seq || reqDomain !== state.domain) return;
      state.treeErrors.push(key);
    } finally {
      state.treeLoading = state.treeLoading.filter((k) => k !== key);
    }
  }

  function closeWriteDialogs(): void {
    state.renamingId = null;
    state.mkdirOpen = false;
    state.moveCopyMode = null;
    state.deleteItems = [];
    state.deleteOpen = false;
    state.downloadConfirmItems = [];
    state.downloadConfirmOpen = false;
    state.directLink = { open: false, fileName: '', url: '', error: '' };
    state.selectedIds = [];
    state.anchorId = null;
  }

  async function toggleTreeNode(key: string, path?: string, folderId?: string): Promise<void> {
    if (state.treeExpanded.includes(key)) {
      state.treeExpanded = state.treeExpanded.filter((k) => k !== key);
      return;
    }
    state.treeExpanded = [...state.treeExpanded, key];
    await loadTreeChildren(key, path, folderId);
  }

  async function selectTreePath(path: string, name: string): Promise<void> {
    if (path === '/' || !path) {
      state.crumbs = makeRootCrumbs(state.domain);
    } else {
      // Locate path prefix crumbs from root through treeCache where possible, else rebuild chain by segments
      const segs = path.split('/').filter(Boolean);
      const crumbs: Crumb[] = makeRootCrumbs(state.domain);
      let acc = '';
      let parentKey = 'root';
      for (const seg of segs) {
        acc += '/' + seg;
        const children = state.treeCache[parentKey] || [];
        const hit = children.find((c) => c.name === seg);
        crumbs.push({ name: seg, path: acc, folderId: hit?.id });
        parentKey = hit ? treeNodeKey(hit, acc) : acc;
      }
      if (segs.length === 1) crumbs[1] = { name, path, folderId: crumbs[1].folderId };
      state.crumbs = crumbs;
    }
    ui.setSection('files');
    recordHistory();
    await refresh();
  }

  function treeNodeKey(item: FileItem, fullPath: string): string {
    return item.id || fullPath;
  }

  function setSort(key: SortKey): void {
    if (state.sortKey === key) state.sortDir = state.sortDir === 'asc' ? 'desc' : 'asc';
    else {
      state.sortKey = key;
      state.sortDir = key === 'size' ? 'desc' : 'asc';
    }
  }

  function selectClick(id: string, opts: { ctrl?: boolean; shift?: boolean }): void {
    if (opts.shift) {
      state.selectedIds = rangeSelection(
        visibleItems.value.map((i) => i.id),
        state.anchorId,
        id,
        opts.ctrl ? state.selectedIds : [],
      );
    } else if (opts.ctrl) {
      state.selectedIds = toggleSelection(state.selectedIds, id, !state.selectedIds.includes(id));
      state.anchorId = id;
    } else {
      state.selectedIds = [id];
      state.anchorId = id;
    }
  }

  function toggleCheckbox(id: string, checked: boolean): void {
    state.selectedIds = toggleSelection(state.selectedIds, id, checked);
    if (checked && !state.anchorId) state.anchorId = id;
  }

  function setSelectAll(checked: boolean): void {
    state.selectedIds = checked ? visibleItems.value.map((i) => i.id) : [];
  }

  function clearSelection(): void {
    state.selectedIds = [];
    state.anchorId = null;
  }

  function openMkdir(): void {
    if (!canWrite.value) {
      ui.pushToast({ type: 'info', message: '当前存储域仅支持浏览与下载' });
      return;
    }
    state.mkdirOpen = true;
  }

  async function mkdir(name: string): Promise<boolean> {
    try {
      await cloudApi.createFolder(currentPath.value, name.trim());
      ui.pushToast({ type: 'success', message: `已创建文件夹「${name.trim()}」` });
      state.mkdirOpen = false;
      delete state.treeCache.root;
      await refresh();
      return true;
    } catch (e) {
      ui.pushToast({ type: 'error', message: `新建文件夹失败：${parseIpcError(e).message}` });
      return false;
    }
  }

  async function rename(item: FileItem, newName: string): Promise<boolean> {
    if (!canWrite.value) {
      ui.pushToast({ type: 'info', message: '当前存储域仅支持浏览与下载' });
      state.renamingId = null;
      return false;
    }
    try {
      const fullPath = joinRemotePath(currentPath.value, item.name);
      await cloudApi.renameItem(fullPath, newName.trim());
      ui.pushToast({ type: 'success', message: `已重命名为「${newName.trim()}」` });
      state.renamingId = null;
      await refresh();
      return true;
    } catch (e) {
      state.renamingId = null;
      ui.pushToast({ type: 'error', message: `重命名失败：${parseIpcError(e).message}` });
      await refresh();
      return false;
    }
  }

  async function moveCopy(srcItems: FileItem[], dstDir: string, copy: boolean): Promise<boolean> {
    if (!canWrite.value) {
      ui.pushToast({ type: 'warning', message: '当前存储域仅支持浏览与下载，无法移动或复制文件' });
      return false;
    }
    const pre = isInvalidMoveTarget(srcItems, currentPath.value, dstDir.trim(), copy);
    if (pre) {
      ui.pushToast({ type: 'warning', message: pre });
      return false;
    }
    const srcPaths = srcItems.map((it) => joinRemotePath(currentPath.value, it.name));
    try {
      const res: BatchOpResult = await cloudApi.moveItems(srcPaths, dstDir.trim(), copy);
      state.moveCopyMode = null;
      const summary = summarizeBatch(res, copy ? '已复制' : '已移动');
      if (summary.allOk) summary.title = copy ? `已复制 ${res.succeeded} 项` : `已移动 ${res.succeeded} 项`;
      ui.pushBatchResult(summary);
      await refresh();
      return res.failed.length === 0;
    } catch (e) {
      ui.pushToast({ type: 'error', message: `${copy ? '复制' : '移动'}失败：${parseIpcError(e).message}` });
      await refresh();
      return false;
    }
  }

  async function removeSelected(): Promise<boolean> {
    if (!canWrite.value) {
      ui.pushToast({ type: 'warning', message: '当前存储域仅支持浏览与下载，无法移入回收站' });
      return false;
    }
    const targets = state.deleteItems.length ? state.deleteItems : selectedItems.value;
    try {
      const res = await cloudApi.removeItems(targets.map((it) => joinRemotePath(currentPath.value, it.name)));
      state.deleteOpen = false;
      if (res.failed.length === 0) {
        ui.pushToast({ type: 'success', message: `已将 ${res.succeeded} 项移入回收站` });
      } else {
        const summary = summarizeBatch(res, '移入回收站');
        summary.title = `移入回收站：成功 ${res.succeeded} 项，失败 ${res.failed.length} 项`;
        ui.pushBatchResult(summary);
      }
      state.selectedIds = res.failed.length ? state.selectedIds : [];
      await refresh();
      return res.failed.length === 0;
    } catch (e) {
      ui.pushToast({ type: 'error', message: `移入回收站失败：${parseIpcError(e).message}` });
      await refresh();
      return false;
    }
  }

  async function downloadFiles(items: FileItem[], customDir?: string | null, navigateAfter = false): Promise<void> {
    const files = items.filter((it) => !it.isDir);
    if (!files.length) {
      ui.pushToast({ type: 'info', message: '文件夹不支持直接下载，请进入文件夹后选择文件' });
      return;
    }
    if (isShareView.value) {
      await downloadShareItems(files);
      return;
    }
    try {
      const res = await downloadsApi.addCloudDownloads(files, customDir || null);
      if (res.failed.length === 0) {
        ui.pushToast({
          type: 'success',
          message: files.length === 1 ? `已加入下载：${files[0].name}` : `已加入下载管理（${res.gids.length || files.length} 个任务）`,
          actionLabel: '去查看',
          actionKey: 'open-downloads',
        });
      } else {
        ui.pushBatchResult(summarizeBatch({ total: files.length, succeeded: res.gids.length, failed: res.failed }, '下载添加'));
      }
      if (navigateAfter) ui.setSection('downloads');
    } catch (e) {
      ui.pushToast({ type: 'error', message: `下载失败：${parseIpcError(e).message}`, actionLabel: '查看下载页', actionKey: 'open-downloads' });
    }
  }

  async function showDirectLink(item: FileItem): Promise<void> {
    state.directLink = { open: true, fileName: item.name, url: '', error: '' };
    try {
      let url: string;
      if (isShareView.value) {
        url = await cloudApi.shareDownloadUrl(state.share.linkId, state.share.password, caIdFromNode(item.id));
      } else {
        url = await cloudApi.getDownloadUrl(item, state.domain);
      }
      state.directLink.url = url;
    } catch (e) {
      state.directLink.error = parseIpcError(e).message;
      ui.pushToast({ type: 'error', message: `获取直链失败：${state.directLink.error}` });
    }
  }

  async function enqueueUploadPaths(localPaths: string[]): Promise<void> {
    if (!canWrite.value || !localPaths.length) {
      ui.pushToast({ type: 'info', message: auth.loggedIn.value ? '当前存储域仅支持浏览与下载' : '请先登录个人云新版后再上传' });
      return;
    }
    try {
      const res = await transfersApi.enqueueUpload(localPaths, currentPath.value);
      ui.pushToast({ type: 'success', message: `已添加 ${res.taskIds.length} 个上传任务` });
    } catch (e) {
      ui.pushToast({ type: 'error', message: `上传入队失败：${parseIpcError(e).message}` });
    }
  }

  async function openShare(inputOverride?: string, pwdOverride?: string): Promise<void> {
    const raw = inputOverride !== undefined ? inputOverride : state.share.input;
    state.share.input = raw;
    const trimmed = raw.trim();
    if (!trimmed) {
      state.share.items = [];
      state.share.submitted = false;
      state.share.error = '';
      state.share.hint = '请先粘贴分享链接或输入 link_id';
      return;
    }
    state.share.hint = '';
    const parsed = parseShareInput(trimmed);
    if (!parsed.links.length) {
      state.share.items = [];
      state.share.error = '无法识别的分享链接格式，请检查 link_id 或链接地址';
      state.share.submitted = true;
      return;
    }
    const first = parsed.links[0];
    const password = (pwdOverride !== undefined ? pwdOverride : state.share.passwordInput.trim()) || first.password;
    state.share.linkId = first.linkId;
    state.share.password = password;
    state.share.passwordInput = password;
    state.share.needPassword = Boolean(password);
    state.share.crumbs = [{ name: '分享根目录', nodeId: 'root' }];
    state.share.items = [];
    state.share.error = '';
    state.share.loading = true;
    const reqSeq = ++shareSeq;
    if (parsed.links.length > 1) {
      ui.pushToast({ type: 'info', message: `已解析 ${parsed.links.length} 个分享链接，当前打开第 1 个` });
    }
    try {
      const items = await cloudApi.shareList(first.linkId, password, 'root');
      if (reqSeq !== shareSeq) return;
      state.share.items = items;
      state.share.submitted = true;
    } catch (e) {
      if (reqSeq !== shareSeq) return;
      state.share.items = [];
      state.share.submitted = true;
      const parsedErr = parseIpcError(e);
      const msg = parsedErr.message;
      if (/提取码|密码|password|pwd/i.test(msg)) {
        state.share.needPassword = true;
        state.share.error = `提取码不正确或缺失：${msg}`;
      } else {
        state.share.error = msg;
      }
    } finally {
      if (reqSeq === shareSeq) state.share.loading = false;
    }
  }

  async function reloadShareNode(): Promise<void> {
    const target = currentCrumb(state.share.crumbs);
    state.share.loading = true;
    state.share.error = '';
    const reqSeq = ++shareSeq;
    try {
      const items = await cloudApi.shareList(
        state.share.linkId,
        state.share.password,
        target.nodeId || 'root',
      );
      if (reqSeq !== shareSeq) return;
      state.share.items = items;
    } catch (e) {
      if (reqSeq !== shareSeq) return;
      state.share.items = [];
      state.share.error = parseIpcError(e).message;
    } finally {
      if (reqSeq === shareSeq) state.share.loading = false;
    }
  }

  async function openShareDir(item: FileItem): Promise<void> {
    if (!item.isDir) return;
    state.share.crumbs = [
      ...state.share.crumbs,
      { name: item.name, nodeId: caIdFromNode(item.id) },
    ];
    await reloadShareNode();
  }

  async function navigateShareCrumb(index: number): Promise<void> {
    if (index < 0 || index >= state.share.crumbs.length) return;
    state.share.crumbs = sliceCrumbsTo(state.share.crumbs, index);
    await reloadShareNode();
  }

  async function downloadShareItems(items: FileItem[]): Promise<void> {
    const files = items.filter((it) => !it.isDir);
    if (!files.length) return;
    if (!auth.loggedIn.value) {
      ui.pushToast({ type: 'info', message: '分享下载需要登录账号' });
      return;
    }
    const dir = settings.state.settings.defaultDownloadDir || null;
    const linkId = state.share.linkId;
    const password = state.share.password;
    try {
      const urls: string[] = [];
      const failures: { path: string; reason: string }[] = [];
      for (const f of files) {
        try {
          urls.push(await cloudApi.shareDownloadUrl(linkId, password, caIdFromNode(f.id)));
        } catch (e) {
          failures.push({ path: f.name, reason: parseIpcError(e).message });
        }
      }
      if (!urls.length) {
        ui.pushBatchResult({ allOk: false, title: `分享下载失败：${failures.length} 项均取链失败`, details: failures });
        return;
      }
      const res = await downloadsApi.addUrlDownloads(urls, dir);
      const allFailed = [
        ...failures,
        ...res.failed.map((f) => ({ path: f.path, reason: parseIpcError(f.error).message })),
      ];
      if (allFailed.length) {
        ui.pushBatchResult({
          allOk: false,
          title: `已添加 ${res.gids.length} 个下载任务，${allFailed.length} 项失败`,
          details: allFailed,
        });
      } else {
        ui.pushToast({
          type: 'success',
          message: `已添加 ${res.gids.length || urls.length} 个下载任务到 aria2`,
          actionLabel: '去查看',
          actionKey: 'open-downloads',
        });
      }
    } catch (e) {
      ui.pushToast({ type: 'error', message: `分享下载失败：${parseIpcError(e).message}` });
    }
  }

  async function downloadShareSelected(items: FileItem[]): Promise<void> {
    const files = items.filter((it) => !it.isDir);
    if (!files.length) {
      ui.pushToast({ type: 'info', message: '文件夹不支持直接下载，请进入文件夹后选择文件' });
      return;
    }
    state.downloadConfirmOpen = false;
    await downloadShareItems(files);
  }

  function resetAfterLogout(): void {
    seq += 1;
    shareSeq += 1;
    closeWriteDialogs();
    state.items = [];
    state.hasLoaded = false;
    state.quota = null;
    state.crumbs = makeRootCrumbs('personal_new');
    state.domain = 'personal_new';
    state.history = [];
    state.historyIndex = -1;
    state.treeCache = {};
    state.treeExpanded = ['root'];
    state.treeLoading = [];
    state.treeErrors = [];
    state.searchQuery = '';
    state.sortKey = 'name';
    state.sortDir = 'asc';
    state.share = {
      ...state.share,
      linkId: '',
      password: '',
      items: [],
      submitted: false,
      error: '',
    };
  }

  return {
    state,
    isShareView,
    canWrite,
    currentPath,
    visibleItems,
    displayItems,
    selectedItems,
    shareSelectedItems,
    parentRemotePath: (p: string) => parentRemotePath(p),
    domainLabel: computed(() => DOMAIN_LABELS[state.domain]),
    refresh,
    setDomain,
    setCloudId,
    openItem,
    openBreadcrumb,
    goBack,
    goForward,
    goUp,
    navigateTo,
    toggleTreeNode,
    selectTreePath,
    loadTreeChildren,
    treeNodeKey,
    setSort,
    selectClick,
    toggleCheckbox,
    setSelectAll,
    clearSelection,
    openMkdir,
    mkdir,
    rename,
    moveCopy,
    removeSelected,
    downloadFiles,
    showDirectLink,
    enqueueUploadPaths,
    openShare,
    openShareDir,
    navigateShareCrumb,
    downloadShareItems,
    downloadShareSelected,
    resetAfterLogout,
  };
}
