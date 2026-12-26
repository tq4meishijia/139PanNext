// “我的分享”前端状态：列表分页、创建对话框、取消确认、复制与取消结果。
// 所有云端操作均经 src/api/shareManage.ts 调后端 IPC；不在此记录链接/提取码日志。
import { computed, reactive } from 'vue';
import { copyText } from '../api/client';
import { shareManageApi } from '../api/shareManage';
import type {
  CreatedShare,
  ShareCopyField,
  ShareExpires,
  ShareLink,
  SharePasswordMode,
  ShareTab,
} from '../types/shareManage';
import { parseIpcError } from '../utils/error';
import {
  SHARE_MAX_ITEMS,
  SHARE_MAX_REVOKE,
  SHARE_PAGE_SIZE,
  composeShareCopyText,
  shareDisplayName,
} from '../utils/shareManage';
import { useUiStore } from './ui';

export interface ShareTarget {
  id: string;
  name: string;
  isDir: boolean;
}

export interface ShareTabState {
  items: ShareLink[];
  /** 已加载到的页码（0 表示尚未加载）。 */
  page: number;
  total: number;
  hasMore: boolean;
  loaded: boolean;
  loading: boolean;
  loadingMore: boolean;
  error: string;
  errorScope: '' | 'refresh' | 'more';
}

export interface CreateShareState {
  open: boolean;
  items: ShareTarget[];
  expires: ShareExpires;
  password: SharePasswordMode;
  submitting: boolean;
  error: string;
  result: CreatedShare | null;
  copied: '' | ShareCopyField;
}

export interface RevokeDialogState {
  open: boolean;
  targets: { linkId: string; name: string }[];
  submitting: boolean;
  error: string;
}

export interface RevokeReportFailure {
  linkId: string;
  name: string;
  error: string;
}

export interface RevokeReport {
  total: number;
  succeeded: number;
  /** 失败条数（可能大于 failures.length：仅当服务端未给出逐项明细时）。 */
  failed: number;
  failures: RevokeReportFailure[];
}

export interface ShareCopiedState {
  linkId: string;
  field: ShareCopyField;
}

export const SHARE_EXPIRES_OPTIONS: { value: ShareExpires; label: string; hint: string }[] = [
  { value: '7d', label: '7 天', hint: '自创建起 7 天内可访问' },
  { value: '1d', label: '1 天', hint: '自创建起 1 天内可访问' },
  { value: 'permanent', label: '永久有效', hint: '不设置到期时间，直到主动取消' },
];

export const SHARE_PASSWORD_OPTIONS: { value: SharePasswordMode; label: string; hint: string }[] = [
  { value: 'auto', label: '自动生成提取码', hint: '由服务端生成提取码，创建成功后展示并可复制' },
  { value: 'none', label: '无需提取码', hint: '任何拿到链接的人都可以访问，请谨慎使用' },
];

const VALID_EXPIRES: ShareExpires[] = ['7d', '1d', 'permanent'];
const VALID_PASSWORDS: SharePasswordMode[] = ['auto', 'none'];

function emptyTab(): ShareTabState {
  return {
    items: [],
    page: 0,
    total: 0,
    hasMore: false,
    loaded: false,
    loading: false,
    loadingMore: false,
    error: '',
    errorScope: '',
  };
}

function initialCreate(): CreateShareState {
  return {
    open: false,
    items: [],
    expires: '7d',
    password: 'auto',
    submitting: false,
    error: '',
    result: null,
    copied: '',
  };
}

function initialRevoke(): RevokeDialogState {
  return { open: false, targets: [], submitting: false, error: '' };
}

const state = reactive({
  activeTab: 1 as ShareTab,
  tabs: { 1: emptyTab(), 2: emptyTab() } as Record<ShareTab, ShareTabState>,
  selectedIds: [] as string[],
  create: initialCreate(),
  revoke: initialRevoke(),
  report: null as RevokeReport | null,
  copied: null as ShareCopiedState | null,
});

/** 每次列表请求的序号：刷新可作废进行中的“加载更多”响应，避免旧数据覆盖新列表。 */
const seqByTab: Record<ShareTab, number> = { 1: 0, 2: 0 };

const selectedLinks = computed(() =>
  state.tabs[1].items.filter((it) => state.selectedIds.includes(it.linkId)),
);
const selectedCount = computed(() => selectedLinks.value.length);
const allSelected = computed(
  () => state.tabs[1].items.length > 0 && selectedLinks.value.length === state.tabs[1].items.length,
);

async function loadTab(tab: ShareTab, append = false): Promise<void> {
  const t = state.tabs[tab];
  if (!t) return;
  if (append) {
    if (t.loading || t.loadingMore || !t.hasMore) return;
    t.loadingMore = true;
  } else {
    if (t.loading) return;
    t.loading = true;
    t.loadingMore = false;
  }
  t.error = '';
  t.errorScope = '';
  const mySeq = ++seqByTab[tab];
  const page = append ? t.page + 1 : 1;
  try {
    const res = await shareManageApi.list(tab, page, SHARE_PAGE_SIZE);
    if (seqByTab[tab] !== mySeq) return;
    const incoming = Array.isArray(res?.items) ? res.items : [];
    if (append) {
      const seen = new Set(t.items.map((it) => it.linkId));
      t.items = t.items.concat(incoming.filter((it) => !seen.has(it.linkId)));
    } else {
      t.items = incoming;
      state.copied = null;
      if (tab === 1) {
        const ids = new Set(incoming.map((it) => it.linkId));
        state.selectedIds = state.selectedIds.filter((id) => ids.has(id));
      }
    }
    const loadedCount = t.items.length;
    const serverTotal = typeof res?.total === 'number' && Number.isFinite(res.total) ? res.total : loadedCount;
    t.total = Math.max(serverTotal, loadedCount);
    t.page = typeof res?.page === 'number' && res.page > 0 ? res.page : page;
    t.hasMore = Boolean(res?.hasMore);
    t.loaded = true;
  } catch (e) {
    if (seqByTab[tab] !== mySeq) return;
    t.error = parseIpcError(e).message;
    t.errorScope = append ? 'more' : 'refresh';
    if (!append && !t.items.length) t.loaded = false;
  } finally {
    // 只清理本次请求的加载标志；若已被新请求取代，由新请求负责清理。
    if (seqByTab[tab] === mySeq) {
      t.loading = false;
      t.loadingMore = false;
    }
  }
}

/** 进入“我的分享”视图时调用：加载当前 tab 的最新一页（保留旧列表直到新结果返回）。 */
async function openView(): Promise<void> {
  await loadTab(state.activeTab, false);
}

/** 刷新当前（或指定）tab 的第一页。 */
async function refresh(tab: ShareTab = state.activeTab): Promise<void> {
  await loadTab(tab, false);
}

/** 加载当前（或指定）tab 的下一页并追加。 */
async function loadMore(tab: ShareTab = state.activeTab): Promise<void> {
  await loadTab(tab, true);
}

/** 切换“我发出的 / 我收到的”；未加载过的 tab 首次进入时自动加载。 */
function selectTab(tab: ShareTab): void {
  if (tab !== 1 && tab !== 2) return;
  if (state.activeTab !== tab) {
    state.selectedIds = [];
    state.copied = null;
  }
  state.activeTab = tab;
  const t = state.tabs[tab];
  if (!t.loaded && !t.loading) void loadTab(tab, false);
}

function toggleSelect(linkId: string): void {
  if (state.activeTab !== 1) return;
  const idx = state.selectedIds.indexOf(linkId);
  if (idx >= 0) state.selectedIds.splice(idx, 1);
  else state.selectedIds.push(linkId);
}

function selectAllLoaded(): void {
  if (state.activeTab !== 1) return;
  state.selectedIds = state.tabs[1].items.map((it) => it.linkId);
}

function toggleSelectAll(): void {
  if (state.activeTab !== 1) return;
  if (allSelected.value) state.selectedIds = [];
  else selectAllLoaded();
}

function clearSelection(): void {
  state.selectedIds = [];
}

/**
 * 打开“创建分享”对话框（不发请求）。
 * 过滤空 / 重复 ID；0 项或超过 50 项时提示并拒绝打开。
 */
function openCreate(inputs: { id: string; name?: string; isDir?: boolean }[]): boolean {
  const ui = useUiStore();
  const items: ShareTarget[] = [];
  const seen = new Set<string>();
  for (const it of inputs || []) {
    const id = typeof it?.id === 'string' ? it.id.trim() : '';
    if (!id || seen.has(id)) continue;
    seen.add(id);
    items.push({ id, name: (it.name || '').trim() || id, isDir: Boolean(it.isDir) });
  }
  if (!items.length) {
    ui.pushToast({ type: 'warning', message: '请先选择要分享的文件或文件夹' });
    return false;
  }
  if (items.length > SHARE_MAX_ITEMS) {
    ui.pushToast({ type: 'warning', message: `一次最多分享 ${SHARE_MAX_ITEMS} 项，请减少选择后重试` });
    return false;
  }
  state.create = { ...initialCreate(), open: true, items };
  return true;
}

function closeCreate(): void {
  if (state.create.submitting) return;
  state.create = initialCreate();
}

/** 校验并创建分享：真实调用 getOutLink，成功保留结果供展示/复制并刷新“我发出的”。 */
async function createShare(): Promise<boolean> {
  const ui = useUiStore();
  const c = state.create;
  if (!c.open || c.submitting || c.result) return false;
  if (!c.items.length) {
    c.error = '请先选择要分享的文件或文件夹';
    return false;
  }
  if (c.items.length > SHARE_MAX_ITEMS) {
    c.error = `一次最多分享 ${SHARE_MAX_ITEMS} 个文件或文件夹`;
    return false;
  }
  if (!VALID_EXPIRES.includes(c.expires)) {
    c.error = '请选择有效的有效期选项';
    return false;
  }
  if (!VALID_PASSWORDS.includes(c.password)) {
    c.error = '请选择有效的提取码方式';
    return false;
  }
  c.submitting = true;
  c.error = '';
  try {
    const created = await shareManageApi.create({
      itemIds: c.items.map((it) => it.id),
      expires: c.expires,
      password: c.password,
    });
    if (
      !created ||
      typeof created.linkUrl !== 'string' ||
      !created.linkUrl.trim() ||
      typeof created.linkId !== 'string' ||
      !created.linkId.trim()
    ) {
      throw new Error('服务端未返回完整的分享链接，请刷新「我发出的」确认是否已创建');
    }
    c.result = {
      linkId: created.linkId,
      linkUrl: created.linkUrl,
      passwd: typeof created.passwd === 'string' ? created.passwd : '',
      objId: typeof created.objId === 'string' ? created.objId : '',
      autoFillPasswdLink: typeof created.autoFillPasswdLink === 'string' ? created.autoFillPasswdLink : '',
    };
    c.copied = '';
    ui.pushToast({ type: 'success', message: '分享已创建' });
    // 让“我发出的”列表显示新建的分享（即使当前在“我收到的”tab，也会在下次进入时刷新）。
    await loadTab(1, false);
    return true;
  } catch (e) {
    c.error = parseIpcError(e).message;
    return false;
  } finally {
    c.submitting = false;
  }
}

async function copyToClipboard(text: string, successMessage: string): Promise<boolean> {
  const ui = useUiStore();
  if (!text) {
    ui.pushToast({ type: 'warning', message: '没有可复制的内容' });
    return false;
  }
  try {
    await copyText(text);
    ui.pushToast({ type: 'success', message: successMessage });
    return true;
  } catch (e) {
    ui.pushToast({ type: 'error', message: `复制失败：${parseIpcError(e).message}` });
    return false;
  }
}

function copyMessage(field: ShareCopyField, hasCode: boolean): string {
  if (field === 'code') return '提取码已复制到剪贴板';
  if (field === 'url') return '分享链接已复制到剪贴板';
  return hasCode ? '分享链接及提取码已复制到剪贴板' : '分享链接已复制到剪贴板';
}

function missingCopyMessage(field: ShareCopyField, forCreated: boolean): string {
  if (field === 'code') return forCreated ? '此分享无需提取码' : '此分享未提供提取码';
  return '该分享没有可复制的链接';
}

/** 复制创建结果中的链接 / 提取码 / 两者（仅经受控 clipboard 写文本，不写日志）。 */
async function copyCreated(field: ShareCopyField): Promise<boolean> {
  const ui = useUiStore();
  const c = state.create;
  const r = c.result;
  if (!r) return false;
  const text = composeShareCopyText(r.linkUrl, r.passwd, field);
  if (!text) {
    ui.pushToast({ type: 'warning', message: missingCopyMessage(field, true) });
    return false;
  }
  const ok = await copyToClipboard(text, copyMessage(field, Boolean((r.passwd || '').trim())));
  if (ok) c.copied = field;
  return ok;
}

/** 复制列表项的链接 / 提取码 / 两者。列表不展示提取码明文，只在用户点击复制时写入剪贴板。 */
async function copyLink(link: ShareLink, field: ShareCopyField): Promise<boolean> {
  const ui = useUiStore();
  const hasCode = Boolean((link.passwd || '').trim());
  const text = composeShareCopyText(link.url, link.passwd, field);
  if (!text) {
    ui.pushToast({ type: 'warning', message: missingCopyMessage(field, false) });
    return false;
  }
  const ok = await copyToClipboard(text, copyMessage(field, hasCode));
  if (ok) state.copied = { linkId: link.linkId, field };
  return ok;
}

/** 打开取消分享确认框（单个或批量）。 */
function requestRevoke(targets: { linkId: string; name?: string }[]): boolean {
  const ui = useUiStore();
  const list: { linkId: string; name: string }[] = [];
  const seen = new Set<string>();
  for (const t of targets || []) {
    const id = typeof t?.linkId === 'string' ? t.linkId.trim() : '';
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const name = (t.name || '').trim();
    list.push({ linkId: id, name: name || '未命名分享' });
  }
  if (!list.length) {
    ui.pushToast({ type: 'warning', message: '请先选择要取消的分享' });
    return false;
  }
  if (list.length > SHARE_MAX_REVOKE) {
    ui.pushToast({ type: 'warning', message: `一次最多取消 ${SHARE_MAX_REVOKE} 条分享，请减少选择后重试` });
    return false;
  }
  state.revoke = { open: true, targets: list, submitting: false, error: '' };
  return true;
}

function closeRevoke(): void {
  if (state.revoke.submitting) return;
  state.revoke = initialRevoke();
}

/**
 * 确认取消：调用 revoke_shares（后端逐个 delOutLink）。
 * - 全部成功：toast 成功并刷新列表；
 * - 部分失败 / 全部失败：逐项如实反馈失败原因，刷新列表（以服务端为准）；
 * - 请求本身失败（未登录 / 参数 / 网络）：保留确认框并在框内显示错误。
 */
async function confirmRevoke(): Promise<void> {
  const ui = useUiStore();
  const rv = state.revoke;
  if (!rv.open || rv.submitting) return;
  const targets = rv.targets.slice();
  if (!targets.length) {
    rv.error = '请先选择要取消的分享';
    return;
  }
  rv.submitting = true;
  rv.error = '';
  try {
    const res = await shareManageApi.revoke(targets.map((t) => t.linkId));
    const nameOf = new Map(targets.map((t) => [t.linkId, t.name]));
    const rawFailed = Array.isArray(res?.failed) ? res.failed : [];
    const failures: RevokeReportFailure[] = rawFailed.map((f) => ({
      linkId: f.linkId,
      name: nameOf.get(f.linkId) || '未命名分享',
      error: parseIpcError((f.error || '').trim() || '服务端未说明原因').message,
    }));
    const total = typeof res?.total === 'number' && res.total > 0 ? res.total : targets.length;
    const succeeded =
      typeof res?.succeeded === 'number' ? Math.max(0, Math.min(res.succeeded, total)) : Math.max(0, total - failures.length);
    const failed = Math.max(failures.length, total - succeeded);
    const ok = failed === 0 && res?.allSucceeded !== false;
    state.report = { total, succeeded, failed, failures };
    state.revoke = initialRevoke();
    state.selectedIds = [];
    if (ok) {
      ui.pushToast({ type: 'success', message: `已取消 ${succeeded} 条分享` });
    } else if (succeeded > 0) {
      ui.pushToast({ type: 'warning', message: `已取消 ${succeeded} 条分享，${failed} 条取消失败` });
    } else {
      ui.pushToast({ type: 'error', message: `取消分享失败（${failed} 条）` });
    }
    await loadTab(1, false);
  } catch (e) {
    rv.error = parseIpcError(e).message;
    ui.pushToast({ type: 'error', message: `取消分享失败：${rv.error}` });
  } finally {
    rv.submitting = false;
  }
}

function dismissReport(): void {
  state.report = null;
}

/** 退出登录时清空所有敏感数据与进行中的加载（作废 in-flight 响应）。 */
function resetAll(): void {
  seqByTab[1] += 1;
  seqByTab[2] += 1;
  state.tabs[1] = emptyTab();
  state.tabs[2] = emptyTab();
  state.selectedIds = [];
  state.create = initialCreate();
  state.revoke = initialRevoke();
  state.report = null;
  state.copied = null;
  state.activeTab = 1;
}

export function useShareManageStore() {
  return {
    state,
    selectedLinks,
    selectedCount,
    allSelected,
    openView,
    refresh,
    loadMore,
    selectTab,
    toggleSelect,
    selectAllLoaded,
    toggleSelectAll,
    clearSelection,
    openCreate,
    closeCreate,
    createShare,
    copyCreated,
    copyLink,
    requestRevoke,
    closeRevoke,
    confirmRevoke,
    dismissReport,
    resetAll,
    // 供测试与视图判断名称
    displayName: shareDisplayName,
  };
}
