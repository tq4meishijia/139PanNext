/**
 * F05 全局搜索状态（跨目录关键词搜索）。
 *
 * 设计要点：
 * - 与 `files.state.searchQuery`（当前目录过滤）分离：本 store 只负责全盘结果面板；
 *   顶栏输入框把词同步给两者，关闭/清空时两边一起归零，原目录的排序/导航/过滤状态不受影响。
 * - 输入防抖 `SEARCH_DEBOUNCE_MS`；Enter / 重试 / 切换类型立即搜索。
 * - 竞态：模块级递增序号 `seq`；任何晚到的旧响应（旧关键词/旧页/旧类型）直接丢弃。
 * - 类型筛选只做客户端当前页过滤（后端 `search_files` 的真实语义），不伪造服务端过滤；
 *   因此 total 仍是服务端全类型计数，页内可能为空但 hasMore 为 true（面板会提示继续加载）。
 */
import { reactive } from 'vue';
import type { SearchFileItem, SearchFilesResult, SearchTypeFilter } from '../types/api';
import { cloudApi } from '../api/cloud';
import { parseIpcError } from '../utils/error';
import {
  normalizeSearchKeyword,
  validateSearchKeyword,
  SEARCH_DEBOUNCE_MS,
  SEARCH_PAGE_SIZE,
} from '../utils/search';

export interface SearchState {
  /** 输入框原文（顶栏 v-model 绑定） */
  query: string;
  /** 当前结果集对应的规范化关键词（空串=未激活） */
  keyword: string;
  /** 结果面板是否可见（关键词非空即 true） */
  active: boolean;
  /** 首次加载/新关键词搜索进行中（含防抖等待） */
  loading: boolean;
  /** 加载更多进行中 */
  loadingMore: boolean;
  items: SearchFileItem[];
  /** 最近一次成功响应的页码（1 基）；0 表示尚无成功响应 */
  page: number;
  pageSize: number;
  /** 服务端全类型计数（totalExact=false 时为已见条目推算值） */
  total: number;
  totalExact: boolean;
  hasMore: boolean;
  typeFilter: SearchTypeFilter;
  /** 错误文案（后端已脱敏，不含手机号） */
  error: string;
  errorCode: string;
  /** 是否已有一次请求完成（成功或失败）; 用于区分「加载中」与「空结果」 */
  searched: boolean;
  /** 最近一次失败是否来自「加载更多」追加（重试时只重试该页，不重建列表） */
  appendFailed: boolean;
  /** 挂起/进行中的请求序号（仅供调试/测试断言，不参与渲染） */
  requestSeq: number;
}

const state = reactive<SearchState>({
  query: '',
  keyword: '',
  active: false,
  loading: false,
  loadingMore: false,
  items: [],
  page: 0,
  pageSize: SEARCH_PAGE_SIZE,
  total: 0,
  totalExact: false,
  hasMore: false,
  typeFilter: 'all',
  error: '',
  errorCode: '',
  searched: false,
  appendFailed: false,
  requestSeq: 0,
});

let debounceTimer: ReturnType<typeof setTimeout> | null = null;
let seq = 0;

function clearTimer(): void {
  if (debounceTimer !== null) {
    clearTimeout(debounceTimer);
    debounceTimer = null;
  }
}

/** 使所有在途请求失效（旧响应到达时会被丢弃）。 */
function invalidate(): void {
  seq += 1;
  state.requestSeq = seq;
}

function resetPaging(): void {
  state.items = [];
  state.page = 0;
  state.pageSize = SEARCH_PAGE_SIZE;
  state.total = 0;
  state.totalExact = false;
  state.hasMore = false;
  state.error = '';
  state.errorCode = '';
  state.searched = false;
  state.appendFailed = false;
  state.loading = false;
  state.loadingMore = false;
}

function isNonNegativeFinite(v: unknown): v is number {
  return typeof v === 'number' && Number.isFinite(v) && v >= 0;
}

function applyResult(res: SearchFilesResult, requestedPage: number, append: boolean): void {
  const incoming = Array.isArray(res?.items) ? res.items.filter((it) => it && typeof it === 'object') : [];
  if (append) {
    const seen = new Set(state.items.map((it) => it.id));
    state.items = [...state.items, ...incoming.filter((it) => !seen.has(it.id))];
  } else {
    state.items = incoming;
  }
  state.page = typeof res?.page === 'number' && res.page >= 1 ? res.page : requestedPage;
  state.total = isNonNegativeFinite(res?.total) ? res.total : state.items.length;
  state.totalExact = Boolean(res?.totalExact);
  state.hasMore = Boolean(res?.hasMore);
  state.searched = true;
}

async function runSearch(page: number, append: boolean): Promise<void> {
  const keyword = state.keyword;
  if (!keyword || !state.active) return;
  const mySeq = ++seq;
  state.requestSeq = mySeq;
  const filterAtStart = state.typeFilter;
  if (append) {
    state.loadingMore = true;
  } else {
    state.loading = true;
    state.loadingMore = false;
    state.items = [];
    state.page = 0;
    state.total = 0;
    state.totalExact = false;
    state.hasMore = false;
    state.searched = false;
  }
  state.error = '';
  state.errorCode = '';
  state.appendFailed = false;
  try {
    const res = await cloudApi.searchFiles({
      keyword,
      fileType: filterAtStart,
      page,
      pageSize: state.pageSize,
    });
    if (mySeq !== seq) return; // 旧响应（旧关键词/旧页/旧类型/已关闭）丢弃
    applyResult(res, page, append);
  } catch (e) {
    if (mySeq !== seq) return;
    const parsed = parseIpcError(e);
    state.error = parsed.message || '搜索失败，请稍后重试';
    state.errorCode = parsed.code || '';
    state.searched = true;
    state.appendFailed = append;
    // 追加失败时保留已加载条目（面板显示错误条 + 重试），首次失败则列表为空
  } finally {
    if (mySeq === seq) {
      state.loading = false;
      state.loadingMore = false;
    }
  }
}

function scheduleSearch(keyword: string): void {
  clearTimer();
  debounceTimer = setTimeout(() => {
    debounceTimer = null;
    if (state.active && state.keyword === keyword && state.query.trim() === keyword) {
      void runSearch(1, false);
    }
  }, SEARCH_DEBOUNCE_MS);
}

/** 输入变化：防抖触发全盘搜索；空关键词/纯空白 → 立即回到原目录视图。 */
function setQuery(raw: string): void {
  const value = typeof raw === 'string' ? raw : '';
  state.query = value;
  clearTimer();
  invalidate();
  const keyword = normalizeSearchKeyword(value);
  if (!keyword) {
    // 空关键词：关闭面板，清空结果与错误；原目录的排序/面包屑/历史均未改动
    state.active = false;
    state.keyword = '';
    state.typeFilter = 'all';
    resetPaging();
    return;
  }
  if (keyword !== state.keyword) {
    resetPaging();
    state.keyword = keyword;
  }
  state.active = true;
  const { error } = validateSearchKeyword(keyword);
  if (error) {
    state.error = error;
    state.errorCode = 'ERR_PARAM';
    state.searched = true;
    state.loading = false;
    return;
  }
  state.loading = true;
  scheduleSearch(keyword);
}

/** 立即搜索当前输入（Enter / 按钮 / 重试 / 切换筛选）。不会触发防抖等待。 */
function searchNow(): void {
  clearTimer();
  invalidate();
  const keyword = normalizeSearchKeyword(state.query);
  if (!keyword) {
    state.active = false;
    state.keyword = '';
    state.typeFilter = 'all';
    resetPaging();
    return;
  }
  if (keyword !== state.keyword) resetPaging();
  state.keyword = keyword;
  state.active = true;
  const { error } = validateSearchKeyword(keyword);
  if (error) {
    state.error = error;
    state.errorCode = 'ERR_PARAM';
    state.searched = true;
    state.loading = false;
    return;
  }
  void runSearch(1, false);
}

/** 加载下一页（追加、按 id 去重）。加载中/无更多/无关键词时安全忽略。 */
function loadMore(): void {
  if (!state.active || !state.keyword || state.loading || state.loadingMore || !state.hasMore) return;
  const nextPage = (state.page > 0 ? state.page : 0) + 1;
  void runSearch(nextPage, true);
}

/**
 * 重试：清掉错误后继续当前操作——追加失败时重试同一「下一页」，
 * 首次加载失败/参数错误则从头加载当前关键词（表单错误也会重新校验）。
 */
function retry(): void {
  if (state.appendFailed && state.items.length > 0 && state.hasMore && state.active && state.keyword) {
    state.error = '';
    state.errorCode = '';
    state.appendFailed = false;
    loadMore();
    return;
  }
  clearTimer();
  invalidate();
  if (!normalizeSearchKeyword(state.query)) {
    close();
    return;
  }
  const keyword = normalizeSearchKeyword(state.query);
  state.query = keyword;
  searchNow();
}

/**
 * 切换类型筛选：`fileType` 传给后端 `search_files`，由后端在「每页服务端原始行」上做类型过滤
 * （服务端请求始终 `conditions.type: 0` 不限类型；total/hasMore 仍按全类型计算），
 * 因此筛选变化会重新搜索第 1 页，翻页可能还有匹配项。
 */
function setTypeFilter(filter: SearchTypeFilter): void {
  const next: SearchTypeFilter = filter === 'folder' || filter === 'file' ? filter : 'all';
  if (state.typeFilter === next) return;
  state.typeFilter = next;
  if (!state.keyword) return;
  if (normalizeSearchKeyword(state.query) === state.keyword) {
    clearTimer();
    invalidate();
    void runSearch(1, false);
  }
}

/** 关闭搜索面板并回到原目录视图（清空关键词与结果；不改动目录导航/排序状态）。 */
function close(): void {
  clearTimer();
  invalidate();
  state.query = '';
  state.keyword = '';
  state.active = false;
  state.typeFilter = 'all';
  resetPaging();
}

export function useSearchStore() {
  return {
    state,
    setQuery,
    searchNow,
    loadMore,
    retry,
    setTypeFilter,
    close,
  };
}
